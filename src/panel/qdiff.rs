//! `App`: the quick diff in the gutter and its peek.

use super::*;

/// Hot-exit backups: where they go, the version backed up per document, the next write.
pub struct Backups {
    pub dir: Option<PathBuf>,
    pub(super) backed: HashMap<String, u64>,
    /// The next write is due then.
    pub(super) due: Option<Instant>,
    /// The first edit not backed up yet (a write is due 5 s after it at the latest).
    pub(super) first: Option<Instant>,
    /// herdr socket path ("local" outside herdr) and this panel (pane id or
    /// `local`, plus pid): the backups this panel writes and removes.
    pub(super) scope: String,
    pub(super) instance: String,
}

impl Backups {
    pub(super) fn new() -> Backups {
        Backups {
            dir: None,
            backed: HashMap::new(),
            due: None,
            first: None,
            // Outside herdr (in place in a plain terminal) the session is "local".
            scope: std::env::var("HERDR_SOCKET_PATH")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "local".into()),
            // The pid too: panels run one after another in one pane never share a file.
            instance: format!(
                "{}-{}",
                std::env::var("HERDR_PANE_ID")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "local".into()),
                std::process::id()
            ),
        }
    }
}

impl App {
    // ---- quick diff ------------------------------------------------------------

    /// Fetch the index version of every open file (after open, stage, focus...).
    pub(super) fn load_bases(&mut self) {
        let keys: Vec<String> = self
            .docs
            .iter()
            .filter(|(k, d)| k.starts_with("file:") && matches!(d, Doc::Text(b) if b.readonly.is_none()))
            .map(|(k, _)| k.clone())
            .collect();
        self.qdiff.retain(|k, _| keys.contains(k));
        for key in keys {
            // No repo, or outside it: no base, no gutter marks, no git call.
            let Some(rel) = self.repo_path(&key["file:".len()..]) else { continue };
            self.load(format!("base:{key}"), move |root| Load::Base(git::blob(&root, &format!(":0:{rel}"))));
        }
    }

    /// Recompute the gutter marks of buffers edited since their last diff.
    pub(super) fn update_qdiff(&mut self) {
        self.qdiff_due = None;
        for (key, qd) in self.qdiff.iter_mut() {
            let Some(Doc::Text(b)) = self.docs.get(key) else { continue };
            if qd.ver == Some(b.version()) && qd.marks.len() == b.lines.len() {
                continue;
            }
            qd.ver = Some(b.version());
            (qd.marks, qd.hunks) = match &qd.base {
                Some(base) => decor::quick_diff(base, &b.lines),
                None => (Vec::new(), Vec::new()),
            };
        }
        // The peek follows its hunks: the same index if it still exists, else gone.
        if let Some(pk) = &mut self.peek {
            match self.qdiff.get(&pk.key).map_or(0, |q| q.hunks.len()) {
                0 => self.peek = None,
                n => pk.hunk = pk.hunk.min(n - 1),
            }
        }
    }

    // ---- quick-diff peek ----------------------------------------------------------

    /// The active editor's document key and cursor line.
    pub(super) fn active_text(&self) -> Option<(usize, String, usize)> {
        let grp = self.groups.get(self.ag)?;
        let tab = grp.tabs.get(grp.active)?;
        matches!(self.docs.get(&tab.key), Some(Doc::Text(_))).then(|| (self.ag, tab.key.clone(), tab.view.cursor.line))
    }

    pub(super) fn hunks(&self, key: &str) -> &[Hunk] {
        self.qdiff.get(key).map_or(&[][..], |q| &q.hunks)
    }

    /// Open the peek on hunk `i` of group `g`'s active document and bring it into view.
    pub(super) fn show_peek(&mut self, g: usize, key: String, i: usize) {
        let Some(h) = self.hunks(&key).get(i).cloned() else { return };
        self.peek = Some(Peek { group: g, key, hunk: i, scroll: 0 });
        self.ag = g;
        self.focus = Focus::Editor;
        if let Some(t) = self.groups.get_mut(g).and_then(|grp| grp.tabs.get_mut(grp.active)) {
            t.view.collapsed.clear();
            t.view.rebuild_folds();
            let rows = self.ui.groups.get(g).map_or(20, |gh| gh.text.height as usize);
            // As VS Code: the cursor on the hunk's last line, and the zone below it on
            // screen even for a hunk taller than the view (context above when it fits).
            if h.mark_line() < t.view.scroll || h.peek_before() + rows / 3 > t.view.scroll + rows {
                t.view.scroll = h.mark_line().saturating_sub(3).max((h.peek_before() + rows / 3).saturating_sub(rows));
            }
            t.view.cursor = Pos::new(if h.cur.is_empty() { h.mark_line() } else { h.cur.end - 1 }, 0);
            t.view.anchor = None;
        }
    }

    /// A click on the gutter marker of `line`.
    pub(super) fn peek_at_line(&mut self, g: usize, line: usize) {
        let Some(key) = self.groups.get(g).and_then(|grp| grp.tabs.get(grp.active)).map(|t| t.key.clone()) else { return };
        if let Some(i) = self.hunks(&key).iter().position(|h| h.has_line(line)) {
            self.show_peek(g, key, i);
        }
    }

    /// Alt+F5 / Shift+Alt+F5 (and the palette): the next / previous change from
    /// the peek or the cursor, wrapping around, shown in the peek.
    pub fn peek_step(&mut self, d: isize) {
        let Some((g, key, line)) = self.active_text() else { return };
        let n = self.hunks(&key).len();
        if n == 0 {
            self.msg = "No changes".into();
            return;
        }
        let i = match self.peek.as_ref().filter(|p| p.key == key && p.group == g) {
            Some(p) => (p.hunk as isize + d).rem_euclid(n as isize) as usize,
            None if d > 0 => self.hunks(&key).iter().position(|h| h.mark_line() > line).unwrap_or(0),
            None => self.hunks(&key).iter().rposition(|h| h.mark_line() < line).unwrap_or(n - 1),
        };
        self.show_peek(g, key, i);
    }

    /// Revert: the hunk's lines become the index version again, in the buffer
    /// (one undo step; not a git operation).
    /// The peek's hunk still describes the buffer (the diff runs 200 ms after an
    /// edit): else re-diff now and ask again, rather than act on moved lines.
    pub(super) fn peek_fresh(&mut self) -> bool {
        let Some(pk) = self.peek.as_ref() else { return false };
        let ver = match self.docs.get(&pk.key) {
            Some(Doc::Text(b)) => b.version(),
            _ => return false,
        };
        if self.qdiff.get(&pk.key).is_some_and(|q| q.ver == Some(ver)) {
            return true;
        }
        self.update_qdiff();
        self.msg = "Changes moved, try again".into();
        false
    }

    pub(super) fn peek_revert(&mut self) {
        if !self.peek_fresh() {
            return;
        }
        let Some(pk) = self.peek.clone() else { return };
        let Some(q) = self.qdiff.get(&pk.key) else { return };
        if !q.base_utf8 {
            self.msg = "the index version is not UTF-8: Revert is disabled".into();
            return;
        }
        let (Some(base), Some(h)) = (q.base.as_ref(), q.hunks.get(pk.hunk).cloned()) else { return };
        let with = base[h.base.clone()].to_vec();
        let Some(tab) = self.groups.get_mut(pk.group).and_then(|grp| grp.tabs.iter_mut().find(|t| t.key == pk.key)) else { return };
        let ok = match self.docs.get_mut(&pk.key) {
            Some(Doc::Text(b)) => b.replace_lines(&mut tab.view, h.cur.start, h.cur.end, &with),
            _ => false,
        };
        if ok {
            tab.preview = false;
            self.msg = "reverted the change".into();
            self.update_qdiff();
            self.schedule_backup();
        } else {
            self.msg = "read-only: cannot revert".into();
        }
    }

    /// The peek's Stage. git stages the file on disk, so an unsaved buffer is
    /// saved first, after asking (Cancel by default).
    pub(super) fn stage_hunk(&mut self) -> Result<(), String> {
        let pk = self.peek.clone().ok_or("no change selected")?;
        if matches!(self.docs.get(&pk.key), Some(Doc::Text(b)) if b.dirty()) {
            self.prompt = Some(Prompt {
                text: vec!["Save the file and stage this change?".into(), "Staging works on the file as saved.".into()],
                buttons: vec![("Save & Stage".into(), PromptAction::Git(crate::scm::GitAct::SaveStage(pk.key))), ("Cancel".into(), PromptAction::Cancel)],
                sel: 1,
            });
            return Ok(());
        }
        self.stage_peek_hunk()
    }

    /// Stage the peek's hunk: the git hunk (index vs the file as git stages it)
    /// over the same buffer lines, through `actions::stage_hunk`, which refreshes
    /// and refetches the gutter base.
    pub(crate) fn stage_peek_hunk(&mut self) -> Result<(), String> {
        let pk = self.peek.clone().ok_or("no change selected")?;
        let g = self.git_root.clone().ok_or("no git repository")?;
        let rel = pk.key.strip_prefix("file:").and_then(|r| self.repo_path(r)).ok_or("not a file in the repository")?;
        let cur = self.qdiff.get(&pk.key).and_then(|q| q.hunks.get(pk.hunk)).map(|h| h.cur.clone()).ok_or("Changes moved, try again")?;
        // The change as the peek shows it: the git hunk must carry exactly these lines.
        let want: Vec<String> = match self.docs.get(&pk.key) {
            Some(Doc::Text(b)) => b.lines.get(cur.clone()).unwrap_or_default().to_vec(),
            _ => return Err("not a text file".into()),
        };
        // All of it on the index writer: the sides, the matching git hunk, the apply.
        self.gitui.write("stage the change", move || {
            let staged = crate::git::ops::stage_sides(&g, &rel).and_then(|(index, work)| {
                let h = crate::git::ops::hunks(&index, &work)
                    .into_iter()
                    .find(|h| {
                        let n = h.new_start..h.new_start + h.new_len;
                        let lines = String::from_utf8_lossy(&work).split_inclusive('\n').skip(n.start).take(n.len()).map(|l| l.trim_end_matches(['\n', '\r']).to_string()).collect::<Vec<_>>();
                        let same = lines.iter().map(|l| l.trim_end_matches('\r')).eq(want.iter().map(|l| l.trim_end_matches('\r')));
                        let at = if n.is_empty() || cur.is_empty() { n.is_empty() && cur.is_empty() && n.start == cur.start } else { n.start < cur.end && cur.start < n.end };
                        at && same
                    })
                    .ok_or("Changes moved, try again")?;
                crate::git::ops::stage_hunk(&g, &rel, &h)
            });
            crate::git::ops::refresh_index(&g);
            crate::scm::Msg::Wrote(staged.map(|_| "staged the change".into()), false)
        });
        self.peek = None;
        self.msg = "staging the change…".into();
        Ok(())
    }

    pub(super) fn peek_button(&mut self, b: PeekBtn) {
        match b {
            PeekBtn::Stage => {
                if !self.peek_fresh() {
                    return;
                }
                if let Err(e) = self.stage_hunk() {
                    self.msg = e;
                }
            }
            PeekBtn::Revert => self.peek_revert(),
            PeekBtn::Prev => self.peek_step(-1),
            PeekBtn::Next => self.peek_step(1),
            PeekBtn::Close => self.peek = None,
        }
    }

    pub(super) fn schedule_qdiff(&mut self) {
        let stale = self.qdiff.iter().any(|(k, q)| matches!(self.docs.get(k), Some(Doc::Text(b)) if q.ver != Some(b.version())));
        if stale && self.qdiff_due.is_none() {
            self.qdiff_due = Some(Instant::now() + QDIFF_DEBOUNCE);
        }
    }

    /// Files under the root with a backup no running panel owns.
    pub(super) fn pending_backups(&self) -> usize {
        let Some(dir) = &self.backup.dir else { return 0 };
        let files: std::collections::HashSet<String> = editor::orphan_backups(dir, PANEL_COMM)
            .into_iter()
            .filter_map(|(_, v)| v["path"].as_str().map(String::from))
            .filter(|p| Path::new(p).starts_with(&self.root))
            .collect();
        files.len()
    }

    /// Write backups for dirty buffers whose current version is not on disk yet;
    /// delete backups of buffers that became clean or were closed.
    pub fn sync_backups(&mut self) {
        self.backup.due = None;
        self.backup.first = None;
        let Some(dir) = self.backup.dir.clone() else { return };
        let mut seen = Vec::new();
        for (key, doc) in &self.docs {
            let Doc::Text(b) = doc else { continue };
            if b.path.is_none() || b.readonly.is_some() {
                continue;
            }
            if b.dirty() {
                seen.push(key.clone());
                if self.backup.backed.get(key) != Some(&b.version()) && editor::write_backup(&dir, &self.backup.scope, &self.backup.instance, b).is_ok() {
                    self.backup.backed.insert(key.clone(), b.version());
                }
            }
        }
        let stale: Vec<String> = self
            .backup
            .backed
            .keys()
            .filter(|k| !seen.contains(k))
            .cloned()
            .collect();
        for key in stale {
            self.backup.backed.remove(&key);
            if let Some(rel) = key.strip_prefix("file:") {
                editor::remove_backup(&dir, &self.backup.scope, &self.backup.instance, &self.root.join(rel));
            }
        }
    }

    /// After an edit: back up about 1 s after the last change, and no later than
    /// 5 s after the first unsaved one even while typing continues.
    pub(super) fn schedule_backup(&mut self) {
        let pending = self.docs.iter().any(|(k, d)| matches!(d, Doc::Text(b) if b.dirty() && self.backup.backed.get(k) != Some(&b.version())));
        let clean_backed = self.backup.backed.keys().any(|k| !matches!(self.docs.get(k), Some(Doc::Text(b)) if b.dirty()));
        if pending {
            let now = Instant::now();
            let first = *self.backup.first.get_or_insert(now);
            self.backup.due = Some((now + Duration::from_secs(1)).min(first + Duration::from_secs(5)));
        } else if clean_backed {
            self.sync_backups();
        }
    }

    /// Back up, then save, then drop the backup. A clean buffer is not written
    /// at all; a failed write leaves the buffer dirty with its backup kept, so
    /// closing still prompts.
    pub(crate) fn save_doc(&mut self, key: &str) -> Result<(), String> {
        let Some(Doc::Text(b)) = self.docs.get(key) else { return Ok(()) };
        if !b.dirty() {
            return Ok(());
        }
        let (trim, newline) = (self.settings.trim_trailing, self.settings.final_newline);
        let mut spare = View::default();
        let view = self.groups.iter_mut().flat_map(|g| g.tabs.iter_mut()).find(|t| t.key == key).map_or(&mut spare, |t| &mut t.view);
        let Some(Doc::Text(b)) = self.docs.get_mut(key) else { return Ok(()) };
        b.tidy(view, trim, newline);
        let b = &*b;
        if let Some(dir) = &self.backup.dir {
            editor::write_backup(dir, &self.backup.scope, &self.backup.instance, b).map_err(|e| format!("backup before save failed: {e}"))?;
            self.backup.backed.insert(key.to_string(), b.version());
        }
        let r = match self.docs.get_mut(key) {
            Some(Doc::Text(b)) => b.save(),
            _ => Ok(()),
        };
        self.sync_backups();
        r
    }

    /// A file just opened has backups no running panel owns (any session or
    /// panel): offer the newest; the others wait for the next open.
    pub(crate) fn offer_restore(&mut self, key: &str) {
        let (Some(dir), Some(rel)) = (&self.backup.dir, key.strip_prefix("file:")) else { return };
        let path = self.root.join(rel);
        let mine = path.to_string_lossy();
        let found: Vec<(PathBuf, serde_json::Value)> =
            editor::orphan_backups(dir, PANEL_COMM).into_iter().filter(|(_, v)| v["path"].as_str() == Some(&mine)).collect();
        let Some((file, rec)) = found.first().cloned() else { return };
        let mut text = vec![
            format!("{} has unsaved changes from a closed session.", rel),
            "Restore them into the editor, or discard the backup?".into(),
        ];
        if found.len() > 1 {
            text.push(format!("{} backups found: this is the newest.", found.len()));
        }
        if Buffer::backup_is_stale(&rec, &path) {
            text.push("The file changed on disk after the backup was taken.".into());
        }
        self.prompt = Some(Prompt {
            text,
            buttons: vec![
                ("Restore".into(), PromptAction::RestoreBackup(key.to_string(), file.clone())),
                ("Discard Backup".into(), PromptAction::DiscardBackup(file)),
            ],
            sel: 0,
        });
    }
}
