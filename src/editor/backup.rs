//! Hot-exit backups: a dirty buffer's text kept beside the session, offered back on reopen.

use super::*;

/// Hot-exit backup file for `file` inside `dir`, keyed by a hash of the herdr
/// session (`scope`, its socket path), the panel `instance` (pane id or `local`,
/// plus pid) and the file path: two panels editing one file keep two backups.
pub fn backup_file(dir: &Path, scope: &str, instance: &str, file: &Path) -> PathBuf {
    dir.join(format!("{}.json", crate::parse::lock_key(&format!("{scope}\0{instance}"), &file.to_string_lossy())))
}

/// Write `b`'s unsaved content atomically, owner-only (it may hold secrets).
/// The record names its writer (`instance`, `pid`) so a running panel's is left alone.
pub fn write_backup(dir: &Path, scope: &str, instance: &str, b: &Buffer) -> std::io::Result<()> {
    let (Some(mut rec), Some(path)) = (b.backup_record(), b.path.as_ref()) else { return Ok(()) };
    rec["scope"] = scope.into();
    rec["instance"] = instance.into();
    rec["pid"] = std::process::id().into();
    write_record(dir, &backup_file(dir, scope, instance, path), &rec)
}

/// Write a backup record to `dst` in `dir`: temp file, fsync, rename; 0600 in a 0700 dir.
pub fn write_record(dir: &Path, dst: &Path, rec: &serde_json::Value) -> std::io::Result<()> {
    std::os::unix::fs::DirBuilderExt::mode(fs::DirBuilder::new().recursive(true), 0o700).create(dir)?;
    let tmp = dst.with_extension("tmp");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(rec.to_string().as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, dst)
}

/// The record in backup file `bak`, if it is one for `file`.
pub fn read_backup(bak: &Path, file: &Path) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_slice(&fs::read(bak).ok()?).ok()?;
    (v["path"].as_str() == Some(file.to_string_lossy().as_ref())).then_some(v)
}

/// Backups in `dir` no running panel owns, newest first: any session, any panel,
/// and the older key formats too (found by content, so never renamed). A record
/// is a running panel's while its `pid` lives under the command name `live`.
// ponytail: pid + comm liveness; a dead panel's pid reused by another termcode
// hides that backup until the other one exits. A per-panel flock if that bites.
pub fn orphan_backups(dir: &Path, live: &[&str]) -> Vec<(PathBuf, serde_json::Value)> {
    let running = |v: &serde_json::Value| {
        v["pid"].as_u64().is_some_and(|p| i32::try_from(p).ok().and_then(crate::api::proc_stat).is_some_and(|(c, _, _)| live.contains(&c.as_str())))
    };
    let mut v: Vec<(PathBuf, serde_json::Value)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((p.clone(), serde_json::from_slice::<serde_json::Value>(&fs::read(&p).ok()?).ok()?)))
        .filter(|(_, r)| r["path"].is_string() && !running(r))
        .collect();
    v.sort_by_key(|(p, r)| (std::cmp::Reverse(r["taken"].as_u64().unwrap_or(0)), p.clone()));
    v
}

pub fn remove_backup(dir: &Path, scope: &str, instance: &str, file: &Path) {
    let _ = fs::remove_file(backup_file(dir, scope, instance, file));
}

impl Buffer {
    /// Unsaved content as a backup record: the file path, the mtime of the disk
    /// version the edits were made on (not the disk now: an agent may have
    /// written the file since), and the text with its EOL style.
    pub fn backup_record(&self) -> Option<serde_json::Value> {
        let path = self.path.as_ref()?;
        let base = self.mtime.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        Some(serde_json::json!({
            "path": path.to_string_lossy(),
            "base_mtime": base.map(|d| d.as_nanos().to_string()),
            "taken": SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            "crlf": self.crlf,
            "final_newline": self.final_newline,
            "text": self.lines.join("\n"),
        }))
    }

    /// Replace the content with a backup as one undoable edit (so it is dirty).
    pub fn restore_backup(&mut self, v: &mut View, rec: &serde_json::Value) -> bool {
        let Some(text) = rec["text"].as_str() else { return false };
        if self.readonly.is_some() {
            return false;
        }
        self.select_all(v);
        self.insert_kind(v, text, Kind::Other);
        self.crlf = rec["crlf"].as_bool().unwrap_or(self.crlf);
        self.final_newline = rec["final_newline"].as_bool().unwrap_or(self.final_newline);
        // The edits are based on the old disk version: if the file changed since,
        // the normal external-change refusal must fire on the next save. A record
        // without base_mtime cannot prove anything, so it counts as stale: the
        // epoch never matches the disk, and the first save refuses.
        let base = rec["base_mtime"].as_str().and_then(|s| s.parse::<u128>().ok());
        self.mtime = Some(base.map_or(SystemTime::UNIX_EPOCH, |n| {
            SystemTime::UNIX_EPOCH + Duration::new((n / 1_000_000_000) as u64, (n % 1_000_000_000) as u32)
        }));
        true
    }

    /// Did the file on disk change after the version the backup's edits were
    /// made on? A record without `base_mtime` is always stale.
    pub fn backup_is_stale(rec: &serde_json::Value, path: &Path) -> bool {
        let now = fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos().to_string());
        match rec["base_mtime"].as_str() {
            Some(base) => Some(base) != now.as_deref(),
            None => true,
        }
    }
}
