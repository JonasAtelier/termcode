//! STM32 Programmer: what STM32CubeProgrammer does, through its command line tool
//! (STM32_Programmer_CLI). The sidebar lists the features; the chosen one's page is the
//! `stm32:programmer` tab in the editor area (Memory a grid as CubeProgrammer's); the
//! tool's output and the running job's progress show in the panel under the editors,
//! beside the terminals, and so does the target's own output (its UART, through the
//! ST-LINK's virtual COM port: the Serial Console). Option bytes are read only. Without
//! the tool, the view offers to install it (ST's installer, run in the terminal).

mod draw;

pub use draw::{draw_log, draw_page, draw_side, main_off, panel_tabs, set_main_off};
use draw::*;
use crate::git::actions::{Input, Item, Pick};
use crate::panel::{App, Focus, Prompt, PromptAction};
use crate::theme::{icons, P};
use crate::ui::kit::{self, Look};
use crate::ui::{fill, fit, row};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

/// The page's tab.
pub const KEY: &str = "programmer:page";

/// The Programmer: an in-tree driver of the view subsystem (ext/mod.rs).
pub const OPS: crate::ext::Ops = crate::ext::Ops {
    id: "programmer",
    name: "Programmer",
    title: "PROGRAMMER",
    about: "STM32 chips and Arduino boards: connect, program, reset",
    icon: || crate::theme::icons().chip,
    side: draw_side,
    shown,
    owns: |k| k == KEY,
    tab: |app, f, _, r, _, _| {
        draw_page(app, f, r);
        crate::ext::Drawn::Whole
    },
    closed: |app, _| closed(app),
    page: |k| k == KEY,
    // Its log is a tab of the terminal panel.
    terminal: true,
    click: |app, p, _| click(app, p),
    wheel,
    key,
    tab_key: page_key,
    paste: |app, t| app.focus == crate::panel::Focus::Editor && paste(app, t),
    tick,
    ..crate::ext::Ops::NONE
};

mod arduino;
mod idf;
mod serial;

/// The tool the Programmer runs (its switch at the top of the view): each takes the
/// targets it knows, given what it needs (a firmware file, a sketch, a project).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Family {
    Stm32,
    Arduino,
    Idf,
}
const FAMILIES: [(Family, &str); 3] = [(Family::Stm32, "STM32Cube"), (Family::Arduino, "Arduino"), (Family::Idf, "ESP-IDF")];

/// A job's command line: what runs, how it is shown, what the job is called.
pub(super) struct Cmdline {
    program: PathBuf,
    args: Vec<String>,
    what: String,
    tmp: Option<PathBuf>,
    shown: String,
}
const CLI: &str = "STM32_Programmer_CLI";
const DOWNLOAD: &str = "https://www.st.com/en/development-tools/stm32cubeprog.html";
/// The panel keeps this many lines of the tool's output.
const LOG_MAX: usize = 5000;
/// A job keeps this many of its lines to read when it ends.
const JOB_MAX: usize = 50_000;
/// Files the tool programs (its -d).
const FIRMWARE: [&str; 5] = ["bin", "hex", "elf", "srec", "s19"];
/// The most Memory reads at once (its hex dump is an editor's text).
const MAX_READ: u32 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Feature {
    Device,
    Memory,
    Program,
    Erase,
    OptionBytes,
    Serial,
}

/// The sidebar's rows: each feature, its name, what its page does.
pub const FEATURES: [(Feature, &str, &str); 6] = [
    (Feature::Device, "Device", "Connect to the target and read what it is."),
    (Feature::Memory, "Memory", "Read the target's memory: addresses, values, ASCII."),
    (Feature::Program, "Program", "Write a .bin, .hex, .elf, .srec or .s19 file to the flash."),
    (Feature::Erase, "Erase", "Erase the whole flash, or some of its sectors."),
    (Feature::OptionBytes, "Option Bytes", "The target's option bytes, read only."),
    (Feature::Serial, "Serial Console", "The target's UART output (its printf), through the ST-LINK's virtual COM port."),
];
/// Memory's data widths, in bytes.
const WIDTHS: [usize; 3] = [1, 2, 4];
const PORTS: [&str; 2] = ["SWD", "JTAG"];
/// Connection modes: shown, and the tool's name for each.
const MODES: [(&str, &str); 3] = [("Normal", "NORMAL"), ("Under reset", "UR"), ("Hot plug", "HOTPLUG")];
/// SWD/JTAG speeds: shown, and the tool's freq= (kHz; none: its default).
const FREQS: [(&str, Option<u32>); 5] = [("Auto", None), ("4 MHz", Some(4000)), ("1.8 MHz", Some(1800)), ("950 kHz", Some(950)), ("480 kHz", Some(480))];

/// What a run of the tool does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Probes,
    Connect,
    Reset,
    ReadMem,
    Program,
    EraseChip,
    EraseSectors,
    ReadOb,
    /// Arduino: the boards arduino-cli sees; a sketch compiled, uploaded.
    Boards,
    Compile,
    Upload,
    /// ESP-IDF: idf.py build, flash, erase-flash, set-target.
    IdfBuild,
    IdfFlash,
    IdfErase,
    IdfTarget,
}

impl Op {
    fn family(self) -> Family {
        match self {
            Op::Boards | Op::Compile | Op::Upload => Family::Arduino,
            Op::IdfBuild | Op::IdfFlash | Op::IdfErase | Op::IdfTarget => Family::Idf,
            _ => Family::Stm32,
        }
    }

    /// It writes to the board through its serial port (the console lets go of it).
    fn uses_port(self) -> bool {
        matches!(self, Op::Upload | Op::IdfFlash | Op::IdfErase)
    }
}

/// A value typed in the input box.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Addr,
    Size,
    File,
    BinAddr,
    Sectors,
    SaveAs,
    Baud,
    Send,
    /// Arduino: the board's FQBN.
    Fqbn,
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Feature(usize),
    Install,
    Recheck,
    Port(usize),
    Mode(usize),
    ProbeRow(usize),
    Freq(usize),
    Run(Op),
    /// An erase: asked first.
    Confirm(Op),
    Ask(Field),
    Browse,
    Verify,
    FullErase,
    RunAfter,
    Disconnect,
    Width(usize),
    Tty,
    SerialToggle,
    SerialClear,
    PanelTerm,
    PanelLog,
    PanelSerial,
    Family(usize),
    ArdFeature(usize),
    Board(usize),
    ArdInstall,
    ArdRecheck,
    ArdVerify,
    BrowseSketch,
    IdfFeature(usize),
    IdfInstall,
    IdfRecheck,
    IdfTargetPick,
    BrowseProject,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub sn: String,
    pub fw: String,
    pub board: String,
}

/// An option bytes row: a group's title, or a name, its value and what it means.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionBytesRow {
    Group(String),
    Field(String, String, String),
}

struct Job {
    op: Op,
    what: String,
    since: Instant,
    pct: Option<u8>,
    out: Vec<String>,
    /// Memory's upload goes to this file first.
    tmp: Option<PathBuf>,
}

enum Msg {
    Line(String),
    Progress(u8),
    Done(bool),
    /// The serial port's, tagged with its connection.
    Serial(u64, crate::programmer::serial::Event),
}

pub struct Programmer {
    pub family: Family,
    pub ard: arduino::Arduino,
    pub idf: idf::Idf,
    /// The console let go of its port for an upload: it opens it again after.
    reopen: bool,
    /// What the file browser looks for.
    want: Want,
    pub cli: Option<PathBuf>,
    checked: bool,
    /// Install was pressed: the tool is looked for every few seconds.
    installing: Option<Instant>,
    pub feature: usize,
    pub port: usize,
    pub mode: usize,
    pub freq: usize,
    /// None until listed.
    pub probes: Option<Vec<Probe>>,
    pub probe: usize,
    /// Connect worked (the tool connects for each job anyway); Disconnect forgets the target.
    pub connected: bool,
    /// The target, as the last connection read it.
    pub info: Vec<(String, String)>,
    pub ob: Vec<OptionBytesRow>,
    pub addr: u32,
    pub size: u32,
    /// The memory read: its address and bytes.
    pub mem: Option<(u32, Vec<u8>)>,
    /// Memory's data width, an index of WIDTHS.
    pub width: usize,
    pub file: Option<PathBuf>,
    /// The folder the file browser showed last.
    pub browsed: Option<PathBuf>,
    pub bin_addr: u32,
    pub verify: bool,
    pub full_erase: bool,
    pub run_after: bool,
    pub sectors: String,
    job: Option<Job>,
    /// A field edited on the page: which, and what is typed so far (it starts empty).
    pub editing: Option<(Field, String)>,
    /// Its caret, as chars from the end (`kit::line_caret`).
    pub editing_back: usize,
    /// Why the last value typed in a field was refused (red, under it).
    pub field_err: Option<(Field, String)>,
    /// The last job: whether it worked, and how it ended.
    pub last: Option<(bool, String)>,
    /// Its op (its page shows how it ended).
    last_op: Option<Op>,
    pub log: Vec<String>,
    /// The panel shows ours (the log, or with `serial_tab` the serial output), not a terminal.
    pub log_shown: bool,
    pub serial_tab: bool,
    /// The serial console: the port chosen, its rate, the open port, what came (the last
    /// line still coming).
    pub tty: Option<PathBuf>,
    pub baud: u32,
    pub serial: Option<crate::programmer::serial::Port>,
    serial_gen: u64,
    pub serial_out: Vec<String>,
    serial_off: usize,
    /// Lines the log is scrolled up from its end.
    log_off: usize,
    main_off: usize,
    main_area: Rect,
    runs: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    hits: Vec<(Rect, Hit)>,
    redrawn: Instant,
}

impl Default for Programmer {
    fn default() -> Self {
        let (tx, rx) = channel();
        Programmer {
            family: Family::Stm32,
            ard: Default::default(),
            idf: Default::default(),
            reopen: false,
            want: Want::Firmware,
            cli: None,
            checked: false,
            installing: None,
            feature: 0,
            port: 0,
            mode: 0,
            freq: 0,
            probes: None,
            probe: 0,
            connected: false,
            info: Vec::new(),
            ob: Vec::new(),
            addr: 0x0800_0000,
            size: 0x400,
            mem: None,
            width: 2,
            file: None,
            browsed: None,
            bin_addr: 0x0800_0000,
            verify: true,
            full_erase: false,
            run_after: true,
            sectors: String::new(),
            job: None,
            editing: None,
            editing_back: 0,
            field_err: None,
            last: None,
            last_op: None,
            log: Vec::new(),
            log_shown: false,
            serial_tab: false,
            tty: None,
            baud: 115200,
            serial: None,
            serial_gen: 0,
            serial_out: Vec::new(),
            serial_off: 0,
            log_off: 0,
            main_off: 0,
            main_area: Rect::default(),
            runs: 0,
            tx,
            rx,
            hits: Vec::new(),
            redrawn: Instant::now(),
        }
    }
}

impl Programmer {
    /// The panel has our tabs.
    pub fn has_log(&self) -> bool {
        !self.log.is_empty() || self.job.is_some() || self.has_serial()
    }

    /// Something comes in to show: a job's output, the console's, an install to notice.
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.serial.is_some() || self.installing.is_some() || self.ard.installing.is_some() || self.idf.installing.is_some()
    }

    pub fn busy_job(&self) -> bool {
        self.job.is_some()
    }

    fn has_serial(&self) -> bool {
        self.serial.is_some() || !self.serial_out.is_empty()
    }

    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }
}

// ---------------------------------------------------------------- the tool

fn is_exe(p: &Path) -> bool {
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// STM32_Programmer_CLI: on PATH, where ST's installer puts it, or in STM32CubeIDE.
fn detect() -> Option<PathBuf> {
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

fn ensure_checked(app: &mut App) {
    if !app.prog.checked {
        app.prog.checked = true;
        app.prog.cli = detect();
    }
}

/// A line of the tool's output as text: its colours dropped, no control characters.
fn plain(s: &str) -> String {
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
fn progress(s: &str) -> Option<u8> {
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
fn first_error(out: &[String]) -> Option<String> {
    out.iter()
        .find(|l| {
            let t = l.trim_start().to_lowercase();
            t.starts_with("error") || t.contains(": error:") || t.starts_with("failed:") || t.starts_with("a fatal error occurred")
        })
        .cloned()
}

/// The tool with `args`, its output (stdout and stderr, as it prints them) sent line by
/// line, its progress bars as percentages; then whether it succeeded.
fn spawn(cli: PathBuf, args: Vec<String>, tx: Sender<Msg>) {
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

fn hex(n: u32) -> String {
    format!("0x{n:08X}")
}

fn size_text(n: usize) -> String {
    match n {
        n if n >= 1 << 20 && n % (1 << 20) == 0 => format!("{} MB", n >> 20),
        n if n >= 1 << 10 && n % (1 << 10) == 0 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

/// "0x08000000", "134217728", "16K", "2M".
fn num(s: &str) -> Option<u32> {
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
fn sector_args(s: &str) -> Option<Vec<String>> {
    let s = s.trim();
    if let Some((a, b)) = s.split_once('-') {
        let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return (a <= b).then(|| vec![format!("[{a}"), format!("{b}]")]);
    }
    let v: Vec<String> = s.split([',', ' ']).filter(|x| !x.is_empty()).map(|x| x.parse::<u32>().ok().map(|n| n.to_string())).collect::<Option<_>>()?;
    (!v.is_empty()).then_some(v)
}

fn is_firmware(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| FIRMWARE.contains(&e.to_ascii_lowercase().as_str()))
}

/// A .bin has no address of its own: it is programmed at `bin_addr`.
fn is_bin(p: &Path) -> bool {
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
fn build(s: &Programmer, op: Op) -> Result<(Vec<String>, String, Option<PathBuf>), String> {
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
fn shown_cmd(tool: &str, args: &[String]) -> String {
    let q = |a: &String| if a.contains(char::is_whitespace) { format!("'{a}'") } else { a.clone() };
    std::iter::once(tool.to_string()).chain(args.iter().map(q)).collect::<Vec<_>>().join(" ")
}

/// Run the tool for `op` (one job at a time); its output goes to the panel.
pub fn run(app: &mut App, op: Op) {
    if app.prog.job.is_some() {
        app.msg = "Programmer: a job is still running".into();
        return;
    }
    let s = &app.prog;
    let line = match op.family() {
        Family::Stm32 => match s.cli.clone() {
            None => Ok(None),
            Some(cli) => build(s, op).map(|(args, what, tmp)| Some(Cmdline { shown: shown_cmd(CLI, &args), program: cli, args, what, tmp })),
        },
        Family::Arduino => arduino::command(s, op),
        Family::Idf => idf::command(s, op),
    };
    let Cmdline { program, args, what, tmp, shown } = match line {
        Ok(Some(c)) => c,
        Ok(None) => return show(app),
        Err(e) => {
            app.msg = e;
            return;
        }
    };
    // An upload needs the port: the console lets go of it (and opens it again after).
    if op.uses_port() {
        let port = if op == Op::Upload { app.prog.ard.chosen().map(|b| PathBuf::from(&b.port)) } else { idf::flash_port(&app.prog) };
        let same = |a: &Path, b: &Path| fs::canonicalize(a).ok().zip(fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y);
        if let (Some(open), Some(port)) = (app.prog.serial.as_ref().map(|p| p.path.clone()), port) {
            if same(&open, &port) {
                serial_toggle(app);
                app.prog.reopen = true;
            }
        }
    }
    let s = &mut app.prog;
    s.runs += 1;
    s.log.push(format!("$ {shown}"));
    s.job = Some(Job { op, what, since: Instant::now(), pct: None, out: Vec::new(), tmp });
    (s.last, s.log_off, s.log_shown, s.serial_tab) = (None, 0, true, false);
    app.term_open = true;
    if app.focus == Focus::Term {
        app.focus = Focus::Editor;
    }
    spawn(program, args, app.prog.tx.clone());
}

/// A palette command: the view first when the tool is missing.
pub fn command(app: &mut App, op: Op) {
    if app.prog.family != Family::Stm32 {
        app.prog.family = Family::Stm32; // the palette's commands are STM32's
    }
    ensure_checked(app);
    if app.prog.cli.is_none() {
        return show(app);
    }
    run(app, op)
}

/// "Time elapsed during download operation: 00:00:01.250" as "1.3 s".
fn elapsed(out: &[String]) -> Option<String> {
    let t = out.iter().rev().find(|l| l.trim_start().starts_with("Time elapsed"))?.rsplit_once(": ")?.1.trim().to_string();
    let mut parts = t.split(':').rev();
    let secs: f64 = parts.next()?.parse().ok()?;
    let mins: u64 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0) + 60 * parts.next().and_then(|h| h.parse::<u64>().ok()).unwrap_or(0);
    Some(if mins == 0 { format!("{secs:.1} s") } else { format!("{mins}:{:02.0}", secs) })
}

/// The job ended: what it read kept, how it went shown.
fn finish(app: &mut App, ok: bool) {
    let Some(job) = app.prog.job.take() else { return };
    let s = &mut app.prog;
    let err = first_error(&job.out);
    let ok = ok && err.is_none();
    let info = parse_info(&job.out);
    if !info.is_empty() {
        s.info = info;
    }
    // Any STM32 job but the probes' connects first.
    if job.op == Op::Connect {
        s.connected = ok;
    } else if ok && job.op.family() == Family::Stm32 && job.op != Op::Probes {
        s.connected = true;
    }
    match job.op {
        Op::Probes => {
            let p = parse_probes(&job.out);
            s.probe = s.probe.min(p.len().saturating_sub(1));
            s.probes = Some(p);
        }
        Op::ReadOb if ok => (s.ob, s.main_off) = (parse_ob(&job.out), 0),
        Op::ReadMem => {
            if let Some(p) = &job.tmp {
                if ok {
                    match fs::read(p) {
                        Ok(b) => s.mem = Some((s.addr, b)),
                        Err(e) => s.log.push(format!("Error: {}: {e}", p.display())),
                    }
                }
                let _ = fs::remove_file(p);
            }
        }
        _ => {}
    }
    let boards = (job.op == Op::Boards).then(|| arduino::boards_came(&mut s.ard, &job.out));
    let size = match job.op {
        Op::Compile | Op::Upload => arduino::summary(&job.out),
        Op::IdfBuild | Op::IdfFlash => idf::summary(&job.out),
        _ => None,
    };
    if job.op.family() == Family::Idf {
        idf::read_project(&mut s.idf);
    }
    let mut text = job.what.clone();
    if ok {
        text.push_str(": done");
        if let Some(t) = elapsed(&job.out) {
            text.push_str(&format!(" in {t}"));
        }
        if job.out.iter().any(|l| l.contains("verified successfully")) {
            text.push_str(", verified");
        }
        if let Some(b) = boards {
            text = b;
        }
        if let Some(x) = size {
            text.push_str(&format!(" · {x}"));
        }
        if job.op == Op::Probes {
            text = match s.probes.as_deref().unwrap_or_default().len() {
                0 => "No ST-LINK probe found".into(),
                1 => "Found an ST-LINK probe".into(),
                n => format!("Found {n} ST-LINK probes"),
            };
        }
    } else {
        let why = err.map_or("the tool failed".to_string(), |e| e.split_once(':').map_or(e.trim(), |x| x.1.trim()).to_string());
        text = format!("{} failed: {why}", job.what);
    }
    (s.last, s.last_op) = (Some((ok, text)), Some(job.op));
    if std::mem::take(&mut s.reopen) && s.serial.is_none() {
        serial_toggle(app);
    }
    let s = &mut app.prog;
    // The target started again: what it prints, if the console is open.
    if ok && s.serial.is_some() && (job.op == Op::Reset || (job.op == Op::Program && s.run_after)) {
        s.serial_tab = true;
    }
}

/// A line of the console's own ("── connected … ──").
fn serial_note(s: &mut Programmer, note: &str) {
    let rule = if crate::theme::ascii() { "--" } else { "──" };
    if s.serial_out.last().is_some_and(String::is_empty) {
        s.serial_out.pop();
    }
    s.serial_out.push(format!("{rule} {note} {rule}"));
    s.serial_out.push(String::new());
}

/// Text from the target: lines, the last one still coming.
fn serial_data(s: &mut Programmer, text: &str) {
    if s.serial_out.is_empty() {
        s.serial_out.push(String::new());
    }
    let before = s.serial_out.len();
    for c in text.chars() {
        match c {
            '\n' => s.serial_out.push(String::new()),
            '\r' => {}
            c => {
                // No newline coming (a wrong baud rate, binary data): lines of 4096 at most.
                if s.serial_out.last().is_some_and(|l| l.len() >= 4096) {
                    s.serial_out.push(String::new());
                }
                s.serial_out.last_mut().expect("a line").push(c);
            }
        }
    }
    if s.serial_off > 0 {
        s.serial_off += s.serial_out.len() - before; // a scrolled-up console stays put
    }
    if s.serial_out.len() > LOG_MAX {
        s.serial_out.drain(..s.serial_out.len() - LOG_MAX);
    }
}

/// The port the console opens unless one is chosen: the probe's own virtual COM port,
/// else any ST-LINK's, else the first.
fn default_tty(s: &Programmer) -> Option<PathBuf> {
    if s.family == Family::Arduino {
        if let Some(b) = s.ard.chosen() {
            return Some(PathBuf::from(&b.port));
        }
    }
    // ESP boards: their USB serial bridges (CP210x, CH34x) or their own USB, not an ST-LINK.
    if s.family == Family::Idf {
        let ports = crate::programmer::serial::ports();
        let esp = ["CP210", "CH34", "CH910", "Espressif", "JTAG", "1a86", "Silicon_Labs"];
        let pick = ports.iter().find(|(p, _)| esp.iter().any(|k| p.to_string_lossy().contains(k))).or_else(|| ports.iter().find(|(p, _)| !p.to_string_lossy().contains("STLink")));
        return pick.map(|(p, _)| p.clone());
    }
    let ports = crate::programmer::serial::ports();
    let sn = s.probes.as_ref().and_then(|p| p.get(s.probe)).map(|p| p.sn.clone()).filter(|sn| !sn.is_empty());
    let pick = |want: &dyn Fn(&str) -> bool| ports.iter().find(|(p, _)| want(&p.to_string_lossy())).map(|(p, _)| p.clone());
    sn.and_then(|sn| pick(&|p| p.contains(&sn))).or_else(|| pick(&|p| p.contains("STLink"))).or_else(|| ports.first().map(|(p, _)| p.clone()))
}

fn tty_name(p: &Path) -> String {
    let dev = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    dev.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

/// Connect or Disconnect the console.
fn serial_toggle(app: &mut App) {
    let s = &mut app.prog;
    if let Some(port) = s.serial.take() {
        serial_note(s, &format!("disconnected from {}", tty_name(&port.path)));
        return;
    }
    let Some(path) = s.tty.clone().or_else(|| default_tty(s)) else {
        app.msg = "No serial port: plug the board in, or choose the port".into();
        return;
    };
    s.serial_gen += 1;
    let (tx, gen) = (s.tx.clone(), s.serial_gen);
    match crate::programmer::serial::Port::open(&path, s.baud, Box::new(move |e| drop(tx.send(Msg::Serial(gen, e))))) {
        Ok(port) => {
            serial_note(s, &format!("connected to {} at {} baud", tty_name(&path), s.baud));
            (s.tty, s.serial, s.serial_off) = (Some(path), Some(port), 0);
            (s.log_shown, s.serial_tab) = (true, true);
            app.term_open = true;
            if app.focus == Focus::Term {
                app.focus = Focus::Editor;
            }
        }
        Err(e) => app.msg = format!("{}: {e}", path.display()),
    }
}

fn pick_tty(app: &mut App) {
    let items: Vec<Item> = crate::programmer::serial::ports().into_iter().map(|(p, what)| Item { label: what, detail: p.display().to_string(), pick: Pick::Prog(Browse::Port(p)) }).collect();
    if items.is_empty() {
        app.msg = "No serial port: plug the board in".into();
        return;
    }
    crate::git::actions::open_picker(app, "Serial port", items, None);
}

/// The tool's output, as the jobs run (tick).
pub fn tick(app: &mut App) -> bool {
    let mut changed = false;
    while let Ok(m) = app.prog.rx.try_recv() {
        changed = true;
        let s = &mut app.prog;
        match m {
            Msg::Line(l) => {
                if let Some(j) = s.job.as_mut() {
                    j.out.push(l.clone());
                    // Its start (what connected) and its end (how it went) are what count.
                    if j.out.len() > JOB_MAX {
                        j.out.drain(1000..j.out.len() - (JOB_MAX - 1000));
                    }
                }
                s.log.push(l);
                if s.log_off > 0 {
                    s.log_off += 1; // a scrolled-up log stays where it is
                }
            }
            Msg::Progress(p) => {
                if let Some(j) = s.job.as_mut() {
                    j.pct = Some(p);
                }
            }
            Msg::Done(ok) => finish(app, ok),
            Msg::Serial(gen, _) if gen != s.serial_gen => {}
            Msg::Serial(_, crate::programmer::serial::Event::Data(t)) => serial_data(s, &t),
            Msg::Serial(_, crate::programmer::serial::Event::End(why)) => {
                if let (Some(why), Some(port)) = (why, s.serial.take()) {
                    serial_note(s, &format!("{} closed: {why}", tty_name(&port.path)));
                }
            }
        }
    }
    let s = &mut app.prog;
    if s.log.len() > LOG_MAX {
        s.log.drain(..s.log.len() - LOG_MAX);
    }
    if s.installing.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) {
        s.installing = Some(Instant::now());
        if let Some(c) = detect() {
            (s.cli, s.installing) = (Some(c), None);
            app.msg = "STM32CubeProgrammer is installed".into();
            shown(app);
            return true;
        }
    }
    let a = &mut app.prog.ard;
    if a.installing.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) {
        a.installing = Some(Instant::now());
        if let Some(c) = arduino::detect() {
            (a.cli, a.installing) = (Some(c), None);
            app.msg = "arduino-cli is installed".into();
            arduino::shown(app);
            return true;
        }
    }
    let i = &mut app.prog.idf;
    if i.installing.is_some_and(|t| t.elapsed() >= Duration::from_secs(5)) {
        i.installing = Some(Instant::now());
        if let Some(r) = idf::detect() {
            (i.root, i.installing) = (Some(r), None);
            app.msg = "ESP-IDF is installed".into();
            idf::shown(app);
            return true;
        }
    }
    let s = &mut app.prog;
    // The running job's clock.
    if s.job.is_some() && s.redrawn.elapsed() >= Duration::from_millis(500) {
        s.redrawn = Instant::now();
        changed = true;
    }
    changed
}

// ---------------------------------------------------------------- reading the output

/// The target as a connection prints it ("Device name : STM32F76x/STM32F77x").
fn parse_info(out: &[String]) -> Vec<(String, String)> {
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
fn parse_probes(out: &[String]) -> Vec<Probe> {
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
fn parse_ob(out: &[String]) -> Vec<OptionBytesRow> {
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

// ---------------------------------------------------------------- the view and its page

/// The view was shown: the tool looked for; with it, the page and the probes.
pub fn shown(app: &mut App) {
    match app.prog.family {
        Family::Arduino => return arduino::shown(app),
        Family::Idf => return idf::shown(app),
        Family::Stm32 => {}
    }
    ensure_checked(app);
    if app.prog.cli.is_none() {
        return;
    }
    open_page(app);
    if app.prog.probes.is_none() && app.prog.job.is_none() {
        run(app, Op::Probes);
    }
}

/// The page's tab closed: back to the code, the Explorer beside it and the terminal under
/// it (a job still running goes on; its log stays in the panel).
pub fn closed(app: &mut App) {
    app.prog.editing = None;
    if app.side == crate::panel::Side::PROGRAMMER {
        app.side = crate::panel::Side::EXPLORER;
        if app.focus == Focus::Side {
            app.focus = Focus::Editor;
        }
        app.save_layout();
    }
    if app.prog.log_shown {
        app.prog.log_shown = false;
        if app.terms.is_empty() {
            app.hide_terminal();
        }
    }
}

fn show(app: &mut App) {
    app.show_side(crate::panel::Side::PROGRAMMER, false);
}

fn open_page(app: &mut App) {
    app.show_tab(app.ag, KEY.into(), false);
}

/// Is the active group's tab the page (the editors' Outline stays off).
pub fn active(app: &App) -> bool {
    app.groups.get(app.ag).and_then(|g| g.tabs.get(g.active)).is_some_and(|t| t.key == KEY)
}

fn select(app: &mut App, i: usize) {
    app.prog.feature = i.min(FEATURES.len() - 1);
    app.prog.main_off = 0;
    // Program takes an open firmware file, unless one is chosen.
    if FEATURES[app.prog.feature].0 == Feature::Program && app.prog.file.is_none() {
        let open = app.groups.iter().flat_map(|g| g.tabs.iter()).filter_map(|t| t.key.strip_prefix("file:")).map(|rel| app.root.join(rel)).find(|p| is_firmware(p));
        app.prog.file = open;
    }
    open_page(app);
}

fn install(app: &mut App) {
    app.prog.log_shown = false;
    // ST's download needs a sign-in: its installer comes from ~/Downloads, or the page opens.
    #[cfg(target_os = "macos")]
    let cmd = format!(
        "sh -c 'z=$(ls -t \"$HOME\"/Downloads/en.stm32cubeprg-mac*.zip 2>/dev/null | head -n 1); if [ -n \"$z\" ]; then d=$(mktemp -d) && unzip -q \"$z\" -d \"$d\" && open -W \"$d\"/SetupSTM32CubeProgrammer*.app; else echo \"Download STM32CubeProgrammer for macOS (ST asks you to sign in), then press Install again: {DOWNLOAD}\"; open {DOWNLOAD} >/dev/null 2>&1; fi'"
    );
    #[cfg(not(target_os = "macos"))]
    let cmd = format!(
        "sh -c 'z=$(ls -t \"$HOME\"/Downloads/en.stm32cubeprg-lin*.zip 2>/dev/null | head -n 1); if [ -n \"$z\" ]; then d=$(mktemp -d) && unzip -q \"$z\" -d \"$d\" && \"$d\"/SetupSTM32CubeProgrammer*.linux; else echo \"Download STM32CubeProgrammer for Linux (ST asks you to sign in), then press Install again: {DOWNLOAD}\"; xdg-open {DOWNLOAD} >/dev/null 2>&1; fi'"
    );
    if app.run_in_new_terminal(&cmd) {
        app.prog.installing = Some(Instant::now());
    }
}

fn recheck(app: &mut App) {
    app.prog.cli = detect();
    app.prog.checked = true;
    if app.prog.cli.is_some() {
        app.prog.installing = None;
        shown(app);
    } else {
        app.msg = format!("{CLI} is still not found");
    }
}

/// The input box for `field`, empty (typing or pasting replaces the value); the value
/// now in its title.
fn ask(app: &mut App, field: Field) {
    let s = &app.prog;
    let title = match field {
        Field::Addr => format!("Address to read from, now {} (hex 0x…, or decimal)", hex(s.addr)),
        Field::Size => format!("Bytes to read, now {} (0x400, 1024, 16K, 1M)", hex(s.size)),
        Field::File => "File to program: a path (~/ and absolute too)".to_string(),
        Field::BinAddr => format!("Address a .bin file is programmed at, now {}", hex(s.bin_addr)),
        Field::Sectors => "Sectors to erase: a range (0-3) or a list (0 1 2)".to_string(),
        Field::Baud => format!("Baud rate, now {}", s.baud),
        Field::Send => "Send a line to the target (Enter sends it with a newline, Esc closes)".to_string(),
        Field::Fqbn => "The board's FQBN (e.g. arduino:avr:uno)".to_string(),
        Field::SaveAs => match &s.mem {
            Some((a, b)) => format!("Save the memory read as (in the folder unless absolute), e.g. memory-{}-{}.bin", hex(*a), b.len()),
            None => return,
        },
    };
    crate::git::actions::open_picker(app, &title, Vec::new(), Some(Input::Prog(field)));
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// `p` with the home folder as `~`.
fn tilde(p: &Path) -> String {
    match p.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// A typed or pasted path: quotes and file:// dropped, `~` the home folder, relative to
/// the workspace.
fn typed_path(root: &Path, t: &str) -> PathBuf {
    let t = t.trim().trim_matches(|c| c == '\'' || c == '"');
    let t = t.strip_prefix("file://").unwrap_or(t);
    match t.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
        _ if Path::new(t).is_absolute() => PathBuf::from(t),
        _ => root.join(t),
    }
}

/// Enter in the input box: the value kept, or why not (the box stays).
pub fn entered(app: &mut App, field: Field, text: &str) -> Result<(), String> {
    let p = typed_path(&app.root, text);
    let s = &mut app.prog;
    match field {
        Field::Addr => s.addr = num(text).ok_or("Type an address: 0x08000000, or decimal")?,
        Field::BinAddr => s.bin_addr = num(text).ok_or("Type an address: 0x08000000, or decimal")?,
        Field::Size => s.size = num(text).filter(|n| (1..=MAX_READ).contains(n)).ok_or(format!("Type a size from 1 byte to {}", size_text(MAX_READ as usize)))?,
        Field::Sectors => {
            sector_args(text).ok_or("Type the sectors as a range (0-3) or a list (0 1 2)")?;
            s.sectors = text.trim().to_string();
        }
        Field::File => {
            if !p.is_file() {
                return Err(format!("{}: no such file", text.trim()));
            }
            if !is_firmware(&p) {
                return Err("The tool programs .bin, .hex, .elf, .srec and .s19 files".into());
            }
            s.file = Some(p);
        }
        Field::Baud => {
            let n = num(text).filter(|n| crate::programmer::serial::BAUDS.contains(n)).ok_or(format!("Type a rate: {}", crate::programmer::serial::BAUDS.map(|b| b.to_string()).join(", ")))?;
            s.baud = n;
            if s.serial.is_some() {
                serial_toggle(app);
                serial_toggle(app); // again at the new rate
            }
        }
        Field::Fqbn => {
            let t = text.trim();
            if t.split(':').filter(|p| !p.is_empty()).count() < 3 {
                return Err("Type an FQBN: vendor:architecture:board, e.g. arduino:avr:uno".into());
            }
            s.ard.fqbn = t.to_string();
        }
        Field::Send => {
            let port = s.serial.as_mut().ok_or("Connect the console first")?;
            port.send(&format!("{text}\n")).map_err(|e| e.to_string())?;
            ask(app, Field::Send); // the next line
        }
        Field::SaveAs => {
            let Some((_, bytes)) = &s.mem else { return Ok(()) };
            if text.trim().is_empty() || p.exists() {
                return Err(format!("{}: choose a name no file has", text.trim()));
            }
            fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))?;
            app.msg = format!("saved {}", p.display());
        }
    }
    Ok(())
}

/// A row of the file browser.
#[derive(Clone, Debug)]
pub enum Browse {
    Type,
    Dir(PathBuf),
    File(PathBuf),
    /// A serial port for the console.
    Port(PathBuf),
    /// ESP-IDF: the chip set-target sets.
    Target(String),
}

/// What the file browser looks for: a firmware file, a sketch (its .ino), an ESP-IDF
/// project (its CMakeLists.txt); a file picked, the folder holding it for the last two.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Want {
    Firmware,
    Sketch,
    Project,
}

impl Want {
    fn takes(self, p: &Path) -> bool {
        match self {
            Want::Firmware => is_firmware(p),
            Want::Sketch => p.extension().is_some_and(|x| x == "ino"),
            Want::Project => p.file_name().is_some_and(|n| n == "CMakeLists.txt"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Want::Firmware => "File to program",
            Want::Sketch => "Sketch (its .ino)",
            Want::Project => "ESP-IDF project (its CMakeLists.txt)",
        }
    }
}

/// The file browser: a folder's subfolders and firmware files, a click going into a
/// folder or choosing a file. It starts where it last was, else in the chosen file's
/// folder, else in the home folder.
fn browse(app: &mut App, dir: Option<PathBuf>) {
    let s = &app.prog;
    let want = s.want;
    let now = match want {
        Want::Firmware => s.file.clone(),
        Want::Sketch => s.ard.sketch.clone(),
        Want::Project => s.idf.project.clone(),
    };
    let dir = dir.or_else(|| s.browsed.clone()).or_else(|| now.as_ref().and_then(|f| f.parent().map(Path::to_path_buf))).unwrap_or_else(home);
    let entries = match fs::read_dir(&dir) {
        Ok(rd) => rd.flatten().collect::<Vec<_>>(),
        Err(e) => {
            app.msg = format!("{}: {e}", tilde(&dir));
            app.prog.browsed = None;
            return;
        }
    };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            dirs.push(name);
        } else if want.takes(&path) {
            files.push((name, e.metadata().map_or(0, |m| m.len())));
        }
    }
    dirs.sort_by_key(|n| n.to_lowercase());
    files.sort_by_key(|(n, _)| n.to_lowercase());
    let item = |label: String, detail: String, b: Browse| Item { label, detail, pick: Pick::Prog(b) };
    let mut items = vec![item("Type a path…".into(), String::new(), Browse::Type)];
    if let Some(up) = dir.parent() {
        items.push(item(".. (up)".into(), tilde(up), Browse::Dir(up.to_path_buf())));
    }
    if dir != app.root {
        items.push(item("The workspace".into(), tilde(&app.root), Browse::Dir(app.root.clone())));
    }
    items.extend(dirs.into_iter().map(|n| item(format!("{n}/"), String::new(), Browse::Dir(dir.join(&n)))));
    let first_file = items.len();
    let chosen = if want == Want::Firmware { now } else { None };
    items.extend(files.into_iter().map(|(n, len)| item(n.clone(), size_text(len as usize), Browse::File(dir.join(&n)))));
    // The chosen file, else the first file, is selected.
    let sel = items.iter().position(|i| matches!(&i.pick, Pick::Prog(Browse::File(p)) if Some(p) == chosen.as_ref())).unwrap_or(if items.len() > first_file { first_file } else { 0 });
    app.prog.browsed = Some(dir.clone());
    crate::git::actions::open_picker(app, &format!("{}: {}", want.title(), tilde(&dir)), items, None);
    if let Some(p) = app.gitui.cmds.picker.as_mut() {
        p.sel = sel;
    }
}

/// A row of the file browser picked.
pub fn picked(app: &mut App, b: Browse) {
    match b {
        Browse::Type => ask(app, Field::File),
        Browse::Dir(d) => browse(app, Some(d)),
        Browse::File(p) => match app.prog.want {
            Want::Firmware => app.prog.file = Some(p),
            Want::Sketch => app.prog.ard.sketch = p.parent().map(Path::to_path_buf),
            Want::Project => {
                app.prog.idf.project = p.parent().map(Path::to_path_buf);
                idf::read_project(&mut app.prog.idf);
            }
        },
        Browse::Target(t) => {
            app.prog.idf.want = t;
            confirm(app, Op::IdfTarget);
        }
        Browse::Port(p) => {
            let reopen = app.prog.serial.is_some();
            if reopen {
                serial_toggle(app);
            }
            app.prog.tty = Some(p);
            if reopen {
                serial_toggle(app);
            }
        }
    }
}

fn confirm(app: &mut App, op: Op) {
    let (text, button) = match op {
        Op::EraseChip => ("Erase the whole flash of the target?".to_string(), "Erase Chip"),
        Op::IdfErase => ("Erase the whole flash of the board (idf.py erase-flash)?".to_string(), "Erase Flash"),
        Op::IdfTarget => (format!("Set the target to {}? set-target deletes sdkconfig and the build folder.", app.prog.idf.want), "Set Target"),
        _ => (format!("Erase sectors {} of the target?", app.prog.sectors.trim()), "Erase Sectors"),
    };
    if op == Op::EraseSectors && sector_args(&app.prog.sectors).is_none() {
        return start_edit(app, Field::Sectors);
    }
    app.prompt = Some(Prompt { text: vec![text, "This can't be undone.".into()], buttons: vec![(button.into(), PromptAction::Prog(op)), ("Cancel".into(), PromptAction::Cancel)], sel: 1 });
}

// ---------------------------------------------------------------- input

/// A click on the view, the page or the panel's tabs. True when it was ours.
pub fn click(app: &mut App, p: Position) -> bool {
    let Some(h) = app.prog.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| h.clone()) else { return false };
    // A click elsewhere takes the value being typed first; a bad one stays, with why.
    let same = matches!((&h, &app.prog.editing), (Hit::Ask(f), Some((g, _))) if f == g);
    if app.prog.editing.is_some() && !same && !commit(app, false) {
        return true;
    }
    let s = &mut app.prog;
    match h {
        Hit::Feature(i) => {
            select(app, i);
            app.focus = Focus::Side;
        }
        Hit::Install => install(app),
        Hit::Recheck => recheck(app),
        Hit::Port(i) => s.port = i,
        Hit::Mode(i) => s.mode = i,
        Hit::ProbeRow(i) => s.probe = i,
        Hit::Freq(i) => s.freq = i,
        Hit::Run(op) => run(app, op),
        Hit::Confirm(op) => confirm(app, op),
        Hit::Ask(f) if inline(f) => start_edit(app, f),
        Hit::Ask(f) => ask(app, f),
        Hit::Browse => {
            s.want = Want::Firmware;
            browse(app, None);
        }
        Hit::Verify => s.verify = !s.verify,
        Hit::FullErase => s.full_erase = !s.full_erase,
        Hit::RunAfter => s.run_after = !s.run_after,
        Hit::Disconnect => {
            (s.connected, s.last) = (false, Some((true, "Disconnected".into())));
            s.info.clear();
        }
        Hit::Width(i) => s.width = i,
        Hit::Tty => pick_tty(app),
        Hit::SerialToggle => serial_toggle(app),
        Hit::SerialClear => (s.serial_out, s.serial_off) = (Vec::new(), 0),
        Hit::PanelTerm => {
            s.log_shown = false;
            if app.terms.is_empty() {
                app.new_terminal();
            } else {
                app.focus = Focus::Term;
            }
        }
        Hit::Family(i) => {
            s.family = FAMILIES[i].0;
            s.editing = None;
            shown(app);
        }
        Hit::ArdFeature(i) => {
            s.ard.feature = i;
            if i == arduino::SKETCH {
                arduino::ensure_sketch(app);
            }
            open_page(app);
            app.focus = Focus::Side;
        }
        Hit::Board(i) => arduino::choose(&mut s.ard, i),
        Hit::ArdInstall => arduino::install(app),
        Hit::ArdRecheck => arduino::recheck(app),
        Hit::ArdVerify => s.ard.verify = !s.ard.verify,
        Hit::BrowseSketch => {
            s.want = Want::Sketch;
            browse(app, None);
        }
        Hit::IdfFeature(i) => {
            s.idf.feature = i;
            open_page(app);
            app.focus = Focus::Side;
        }
        Hit::IdfInstall => idf::install(app),
        Hit::IdfRecheck => idf::recheck(app),
        Hit::IdfTargetPick => idf::pick_target(app),
        Hit::BrowseProject => {
            s.want = Want::Project;
            browse(app, None);
        }
        Hit::PanelLog | Hit::PanelSerial => {
            (s.log_shown, s.serial_tab) = (true, h == Hit::PanelSerial);
            if app.focus == Focus::Term {
                app.focus = Focus::Editor;
            }
        }
    }
    true
}

/// The wheel over the log or the page.
pub fn wheel(app: &mut App, p: Position, d: isize) -> bool {
    let s = &mut app.prog;
    if s.log_shown && app.term_open && app.ui.term.contains(p) {
        let (off, len) = if s.serial_tab { (&mut s.serial_off, s.serial_out.len()) } else { (&mut s.log_off, s.log.len()) };
        *off = off.saturating_add_signed(-d).min(len.saturating_sub(1));
        return true;
    }
    if active(app) && app.prog.main_area.contains(p) {
        app.prog.main_off = app.prog.main_off.saturating_add_signed(d); // the page clamps it
        return true;
    }
    false
}

/// Fields typed in on the page itself (the others ask in a box).
fn inline(f: Field) -> bool {
    matches!(f, Field::Addr | Field::Size | Field::BinAddr | Field::Sectors | Field::Baud | Field::Fqbn)
}

/// Typing in field `f`, from empty (Esc keeps the value it had).
fn start_edit(app: &mut App, f: Field) {
    app.prog.editing = Some((f, String::new()));
    app.prog.field_err = None;
    app.focus = Focus::Editor;
}

/// The value typed taken (true), or refused with why under the field (false). Enter in
/// Memory's Address or Size reads the memory there (`enter`).
fn commit(app: &mut App, enter: bool) -> bool {
    let Some((f, text)) = app.prog.editing.take() else { return true };
    match entered(app, f, &text) {
        Ok(()) => {
            app.prog.field_err = None;
            if enter && matches!(f, Field::Addr | Field::Size) && app.prog.job.is_none() {
                run(app, Op::ReadMem);
            }
            true
        }
        Err(e) => {
            app.prog.editing = Some((f, text));
            app.prog.field_err = Some((f, e));
            false
        }
    }
}

/// A paste into the field being typed in (its first line). False when none is.
pub fn paste(app: &mut App, text: &str) -> bool {
    if !active(app) {
        return false;
    }
    let Some((_, t)) = app.prog.editing.as_mut() else { return false };
    t.insert_str(crate::ui::kit::line_caret(t, app.prog.editing_back), text.lines().next().unwrap_or("").trim());
    true
}

/// Keys on the page: a field being typed in takes them; else they scroll Memory's grid
/// and the option bytes.
pub fn page_key(app: &mut App, k: KeyEvent) -> bool {
    if !active(app) {
        return false;
    }
    if let Some((_, t)) = app.prog.editing.as_mut() {
        match k.code {
            KeyCode::Enter => {
                commit(app, true);
            }
            KeyCode::Esc => (app.prog.editing, app.prog.field_err) = (None, None),
            // The field's own keys, at its caret.
            _ => {
                crate::ui::kit::line_key(t, &mut app.prog.editing_back, k);
            }
        }
        return true;
    }
    let s = &mut app.prog;
    let page = (s.main_area.height as usize).saturating_sub(1).max(1);
    s.main_off = match k.code {
        KeyCode::Up => s.main_off.saturating_sub(1),
        KeyCode::Down => s.main_off + 1,
        KeyCode::PageUp => s.main_off.saturating_sub(page),
        KeyCode::PageDown => s.main_off + page,
        KeyCode::Home => 0,
        KeyCode::End => usize::MAX / 2, // the page clamps it
        KeyCode::F(5) => {
            primary(app);
            return true;
        }
        _ => return false,
    };
    true
}

/// F5: the page's main action (an erase is clicked, and asked, only).
fn primary(app: &mut App) {
    match app.prog.family {
        Family::Arduino => return arduino::primary(app),
        Family::Idf => return idf::primary(app),
        Family::Stm32 => {}
    }
    match FEATURES[app.prog.feature].0 {
        Feature::Device => run(app, Op::Connect),
        Feature::Memory => run(app, Op::ReadMem),
        Feature::Program => run(app, Op::Program),
        Feature::OptionBytes => run(app, Op::ReadOb),
        Feature::Serial => serial_toggle(app),
        Feature::Erase => {}
    }
}

/// Keys in the view: ↑↓ choose a feature, Enter goes to its page.
pub fn key(app: &mut App, k: KeyEvent) -> bool {
    match app.prog.family {
        Family::Arduino => return arduino::key(app, k),
        Family::Idf => return idf::key(app, k),
        Family::Stm32 => {}
    }
    if app.prog.cli.is_none() {
        if k.code == KeyCode::Enter {
            install(app);
            return true;
        }
        return false;
    }
    let i = app.prog.feature;
    match k.code {
        KeyCode::Up => select(app, i.saturating_sub(1)),
        KeyCode::Down => select(app, i + 1),
        KeyCode::Enter | KeyCode::Char(' ') => {
            select(app, i);
            app.focus = Focus::Editor;
        }
        KeyCode::F(5) => primary(app),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests;
