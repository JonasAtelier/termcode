//! The command-line tools the view runs: a tool started on a thread, its output sent line by
//! line, its progress read as a percentage, the first error found; STM32_Programmer_CLI found,
//! its arguments for each job, and what it prints read (the target, probes, option bytes, the
//! time a job took).

use super::*;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// Files the tool programs (its -d).
const FIRMWARE: [&str; 5] = ["bin", "hex", "elf", "srec", "s19"];

pub(super) fn is_exe(p: &Path) -> bool {
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// STM32_Programmer_CLI: on PATH, where ST's installer puts it, or in STM32CubeIDE.
pub(super) fn detect() -> Option<PathBuf> {
    if cfg!(test) {
        return None; // tests bring their own
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let ide = fs::read_dir("/opt/st").into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("stm32cubeide")).flat_map(|e| {
        fs::read_dir(e.path().join("plugins")).into_iter().flatten().flatten().filter(|p| p.file_name().to_string_lossy().contains("externaltools.cubeprogrammer")).map(|p| p.path().join("tools/bin"))
    });
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .chain([home.join("STMicroelectronics/STM32Cube/STM32CubeProgrammer/bin"), "/opt/st/stm32cubeprogrammer/bin".into(), "/usr/local/STMicroelectronics/STM32Cube/STM32CubeProgrammer/bin".into(),
            // macOS: inside the app the installer puts in /Applications.
            "/Applications/STMicroelectronics/STM32Cube/STM32CubeProgrammer/STM32CubeProgrammer.app/Contents/MacOs/bin".into()])
        .chain(ide)
        .map(|d| d.join(CLI))
        .find(|p| is_exe(p))
}

pub(super) fn ensure_checked(app: &mut App) {
    if !app.prog.checked {
        app.prog.checked = true;
        app.prog.cli = detect();
    }
}

/// A line of the tool's output as text: its colours dropped, no control characters.
pub(super) fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => {
                if it.next() == Some('[') {
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            '\t' => out.push(' '),
            c if !c.is_control() => out.push(c),
            _ => {}
        }
    }
    out.trim_end().to_string()
}

/// A progress bar's percentage: "[=====     ] 50%".
pub(super) fn progress(s: &str) -> Option<u8> {
    let s = s.trim();
    let pct = |t: &str| t.trim().parse::<u8>().ok();
    // STM32_Programmer_CLI: "[=====     ] 50%".
    if let Some((bar, rest)) = s.rsplit_once(']').filter(|(b, _)| b.starts_with('[') && !b.contains('/')) {
        return pct(rest.trim().strip_suffix('%')?).filter(|_| !bar.is_empty());
    }
    // ninja (ESP-IDF, arduino-cli's ESP32 builds): "[123/1024] Building C object …".
    if let Some((n, _)) = s.strip_prefix('[').and_then(|r| r.split_once(']')) {
        let (a, b) = n.split_once('/')?;
        let (a, b): (u64, u64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return (b > 0).then(|| (a * 100 / b).min(100) as u8);
    }
    // esptool: "Writing at 0x00010000... (45 %)".
    if s.starts_with("Writing at") {
        return pct(s.rsplit_once('(')?.1.strip_suffix("%)")?);
    }
    // avrdude: "Writing | ######## | 100% 0.29s".
    if s.starts_with("Writing |") || s.starts_with("Reading |") {
        return pct(s.rsplit_once('|')?.1.trim().split('%').next()?);
    }
    None
}

/// The first line saying what failed: a tool's "Error…", a compiler's ": error:".
pub(super) fn first_error(out: &[String]) -> Option<String> {
    out.iter()
        .find(|l| {
            let t = l.trim_start().to_lowercase();
            t.starts_with("error") || t.contains(": error:") || t.starts_with("failed:") || t.starts_with("a fatal error occurred")
        })
        .cloned()
}

/// The tool with `args`, its output (stdout and stderr, as it prints them) sent line by
/// line, its progress bars as percentages; then whether it succeeded.
pub(super) fn spawn(cli: PathBuf, args: Vec<String>, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let ok = run_cli(&cli, &args, &tx).unwrap_or_else(|e| {
            let _ = tx.send(Msg::Line(format!("Error: {}: {e}", cli.display())));
            false
        });
        let _ = tx.send(Msg::Done(ok));
    });
}

fn run_cli(cli: &Path, args: &[String], tx: &Sender<Msg>) -> std::io::Result<bool> {
    // "Text file busy": the tool (a script) still open for writing somewhere, e.g. in a
    // child another thread forked just then: a moment later it runs.
    let mut tries = 0;
    let (mut r, mut child) = loop {
        let (r, w) = std::io::pipe()?;
        let mut c = Command::new(cli);
        // Its own process group: Ctrl+C in a terminal never stops a flash half way.
        c.args(args).stdin(Stdio::null()).stdout(w.try_clone()?).stderr(w).process_group(0);
        match c.spawn() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            res => break (r, res?),
        }
    }; // the Command, and with it our ends of the pipe, gone: the read ends with the tool
    let emit = |seg: &[u8]| {
        let s = plain(&String::from_utf8_lossy(seg));
        if s.trim().is_empty() || s.trim().chars().all(|c| c == '-') {
            return;
        }
        let _ = tx.send(progress(&s).map_or(Msg::Line(s), Msg::Progress));
    };
    let mut read = || -> std::io::Result<()> {
        let (mut buf, mut part) = ([0u8; 4096], Vec::new());
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                emit(&part);
                return Ok(());
            }
            for &b in &buf[..n] {
                // A line ends at its newline, or at 64 KB (a tool printing binary).
                if b == b'\n' || b == b'\r' {
                    emit(&std::mem::take(&mut part));
                    continue;
                }
                if part.len() >= 64 << 10 {
                    emit(&std::mem::take(&mut part));
                }
                part.push(b);
            }
        }
    };
    let read = read();
    let ok = child.wait()?.success();
    read.map(|()| ok)
}

pub(super) fn hex(n: u32) -> String {
    format!("0x{n:08X}")
}

pub(super) fn size_text(n: usize) -> String {
    match n {
        n if n >= 1 << 20 && n % (1 << 20) == 0 => format!("{} MB", n >> 20),
        n if n >= 1 << 10 && n % (1 << 10) == 0 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

/// "0x08000000", "134217728", "16K", "2M".
pub(super) fn num(s: &str) -> Option<u32> {
    let s = s.trim().replace('_', "");
    let (s, mul) = match s.chars().last() {
        Some('k' | 'K') => (&s[..s.len() - 1], 1 << 10),
        Some('m' | 'M') => (&s[..s.len() - 1], 1 << 20),
        _ => (&s[..], 1),
    };
    let n = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok()?,
        None => s.parse().ok()?,
    };
    n.checked_mul(mul)
}

/// Sectors as the tool's -e takes them: "0-3" a range, "0 1 2" (or commas) a list.
pub(super) fn sector_args(s: &str) -> Option<Vec<String>> {
    let s = s.trim();
    if let Some((a, b)) = s.split_once('-') {
        let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return (a <= b).then(|| vec![format!("[{a}"), format!("{b}]")]);
    }
    let v: Vec<String> = s.split([',', ' ']).filter(|x| !x.is_empty()).map(|x| x.parse::<u32>().ok().map(|n| n.to_string())).collect::<Option<_>>()?;
    (!v.is_empty()).then_some(v)
}

pub(super) fn is_firmware(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| FIRMWARE.contains(&e.to_ascii_lowercase().as_str()))
}

/// A .bin has no address of its own: it is programmed at `bin_addr`.
pub(super) fn is_bin(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("bin"))
}

fn conn_args(s: &Programmer) -> Vec<String> {
    let mut v = vec!["-c".to_string(), format!("port={}", PORTS[s.port]), format!("mode={}", MODES[s.mode].1)];
    if let Some(k) = FREQS[s.freq].1 {
        v.push(format!("freq={k}"));
    }
    if let Some(p) = s.probes.as_ref().filter(|p| p.len() > 1).and_then(|p| p.get(s.probe)) {
        v.push(format!("sn={}", p.sn));
    }
    v
}

/// The tool's arguments for `op`, what the job is called, and the file an upload goes to.
pub(super) fn build(s: &Programmer, op: Op) -> Result<(Vec<String>, String, Option<PathBuf>), String> {
    let mut args = if matches!(op, Op::Probes | Op::Boards) { Vec::new() } else { conn_args(s) };
    let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let mut tmp = None;
    let what = match op {
        Op::Probes => {
            args.extend(a(&["-l", "stlink-only"]));
            "Looking for ST-LINK probes".to_string()
        }
        Op::Connect => "Connecting".into(),
        Op::Reset => {
            args.push("-rst".into());
            "Resetting the target".into()
        }
        Op::ReadMem => {
            let p = std::env::temp_dir().join(format!("termcode-stm32-{}-{}.bin", std::process::id(), s.runs + 1));
            args.extend(["-u".into(), hex(s.addr), hex(s.size), p.display().to_string()]);
            tmp = Some(p);
            format!("Reading {} at {}", size_text(s.size as usize), hex(s.addr))
        }
        Op::Program => {
            let f = s.file.as_ref().ok_or("Choose a file to program first")?;
            if s.full_erase {
                args.extend(a(&["-e", "all"]));
            }
            args.extend(["-d".into(), f.display().to_string()]);
            if is_bin(f) {
                args.push(hex(s.bin_addr));
            }
            if s.verify {
                args.push("-v".into());
            }
            if s.run_after {
                args.push("-rst".into());
            }
            format!("Programming {}", f.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()))
        }
        Op::EraseChip => {
            args.extend(a(&["-e", "all"]));
            "Erasing the full chip".into()
        }
        Op::EraseSectors => {
            let codes = sector_args(&s.sectors).ok_or("Type the sectors to erase first: 0-3, or 0 1 2")?;
            args.push("-e".into());
            args.extend(codes);
            format!("Erasing sectors {}", s.sectors.trim())
        }
        Op::ReadOb => {
            args.extend(a(&["-ob", "displ"]));
            "Reading the option bytes".into()
        }
        _ => return Err("not an STM32 job".into()), // the other tools build their own
    };
    Ok((args, what, tmp))
}

/// `args` as a command line to read (and paste).
pub(super) fn shown_cmd(tool: &str, args: &[String]) -> String {
    let q = |a: &String| if a.contains(char::is_whitespace) { format!("'{a}'") } else { a.clone() };
    std::iter::once(tool.to_string()).chain(args.iter().map(q)).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- reading the output

/// The target as a connection prints it ("Device name : STM32F76x/STM32F77x").
pub(super) fn parse_info(out: &[String]) -> Vec<(String, String)> {
    const KEYS: [&str; 15] = ["Board", "ST-LINK FW", "Voltage", "SWD freq", "JTAG freq", "Connect mode", "Reset mode", "Device ID", "Revision ID", "Device name", "Flash size", "NVM size", "Device type", "Device CPU", "BL Version"];
    let mut v: Vec<(String, String)> = Vec::new();
    for l in out {
        if let Some((k, val)) = l.split_once(':') {
            let k = k.trim();
            if KEYS.contains(&k) && !v.iter().any(|(x, _)| x == k) {
                v.push((k.to_string(), val.trim().to_string()));
            }
        }
    }
    v
}

/// `-l stlink-only`: "ST-Link Probe 0 :", then its SN, FW, board.
pub(super) fn parse_probes(out: &[String]) -> Vec<Probe> {
    let mut v: Vec<Probe> = Vec::new();
    for l in out {
        let l = l.trim();
        if l.starts_with("ST-Link Probe") {
            v.push(Probe::default());
            continue;
        }
        let (Some(p), Some((k, val))) = (v.last_mut(), l.split_once(':')) else { continue };
        let val = val.trim().to_string();
        match k.trim() {
            "ST-LINK SN" => p.sn = val,
            "ST-LINK FW" => p.fw = val,
            "Board Name" => p.board = val,
            _ => {}
        }
    }
    v
}

/// `-ob displ`: groups ("Read Out Protection:") and fields ("RDP : 0xAA (Level 0, …)").
pub(super) fn parse_ob(out: &[String]) -> Vec<OptionBytesRow> {
    let mut v = Vec::new();
    let mut started = false;
    for l in out {
        let t = l.trim();
        if let Some(bank) = t.strip_prefix("OPTION BYTES BANK:") {
            started = true;
            v.push(OptionBytesRow::Group(format!("Bank {}", bank.trim())));
            continue;
        }
        if !started {
            continue;
        }
        if let Some(g) = t.strip_suffix(':') {
            v.push(OptionBytesRow::Group(g.trim().to_string()));
        } else if let Some((k, val)) = t.split_once(" : ").or_else(|| t.split_once(':')) {
            let val = val.trim();
            let (value, meaning) = match val.split_once('(') {
                Some((a, b)) => (a.trim(), b.trim().strip_suffix(')').unwrap_or(b.trim())),
                None => (val, ""),
            };
            v.push(OptionBytesRow::Field(k.trim().to_string(), value.to_string(), meaning.to_string()));
        }
    }
    v
}

/// "Time elapsed during download operation: 00:00:01.250" as "1.3 s".
pub(super) fn elapsed(out: &[String]) -> Option<String> {
    let t = out.iter().rev().find(|l| l.trim_start().starts_with("Time elapsed"))?.rsplit_once(": ")?.1.trim().to_string();
    let mut parts = t.split(':').rev();
    let secs: f64 = parts.next()?.parse().ok()?;
    let mins: u64 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0) + 60 * parts.next().and_then(|h| h.parse::<u64>().ok()).unwrap_or(0);
    Some(if mins == 0 { format!("{secs:.1} s") } else { format!("{mins}:{:02.0}", secs) })
}
