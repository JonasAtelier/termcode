//! Categorized settings dialog, with reversible previews and explicit persistence.

use crate::ui::kit::Look;
use crate::panel::{App, Doc, Drag};
use crate::parse::Chord;
use crate::settings::{self, Settings};
use crate::settings::fonts::FontPage;
use crate::theme::{icons, Rgba, P};
use crate::ui::{fill, popup_block};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use serde_json::{Map, Value};
use unicode_width::UnicodeWidthStr;

mod draw;
mod fields;
pub use draw::draw;
use fields::*;
pub use fields::{refresh, template};

/// The terminal's font: a page of its own (settings/fonts.rs), not settings.json's.
const FONTS: usize = 10;

use Kind::*;

/// Rows a setting takes in the list: its name, what it does, its control, a gap.
const FIELD_H: u16 = 4;

/// The quick keys' setting: edited on a keyboard (`draw_keyboard`), not as JSON text.
const QUICK: &str = "termcode.prefixKeys";

/// The keyboard's rows of keys, each indented as a keyboard staggers them.
const BOARD: [(u16, &str); 4] = [(0, "`1234567890-="), (2, "qwertyuiop[]\\"), (3, "asdfghjkl;'"), (4, "zxcvbnm,./")];

/// The quick keys' keyboard with the keys: the key chosen, and its command list when open.
struct Board {
    sel: Chord,
    pick: Option<Pick>,
}

/// The commands a key can run: the text typed to find one, the one chosen.
struct Pick {
    query: String,
    /// Its caret, as chars from the end (`kit::line_caret`).
    back: usize,
    at: usize,
}

/// What a key can be given: none (a free key), then every F1 command matching `q`.
fn pick_items(q: &str) -> Vec<String> {
    std::iter::once(String::new()).chain(crate::panel::filter_commands_recent(q, &[], &[])).collect()
}

/// A key as `termcode.prefixKeys` names it: "t", "\\", "left", "ctrl+x".
fn chord_name((code, mods): Chord) -> String {
    let mut s = String::new();
    for (m, name) in [(KeyModifiers::CONTROL, "ctrl+"), (KeyModifiers::ALT, "alt+"), (KeyModifiers::SHIFT, "shift+")] {
        if mods.contains(m) {
            s.push_str(name);
        }
    }
    match code {
        KeyCode::Char(' ') => s.push_str("space"),
        KeyCode::Char(c) => s.push(c),
        KeyCode::F(n) => s.push_str(&format!("f{n}")),
        other => s.push_str(&format!("{other:?}").to_lowercase()),
    }
    s
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    /// The search box at the top.
    Search,
    Categories,
    Fields,
    Apply,
    Save,
}

#[derive(Default)]
struct Hits {
    area: Rect,
    title: Rect,
    close: Rect,
    categories: Vec<(Rect, usize)>,
    rows: Vec<(Rect, Rect, usize)>,
    buttons: Vec<(Rect, usize)>,
    options: Vec<(Rect, usize)>,
    content: Rect,
    search: Rect,
    /// The categories' list (its wheel goes through them).
    nav: Rect,
    /// The quick keys' keyboard: its keys, the command list's rows and frame.
    keys: Vec<(Rect, Chord)>,
    picks: Vec<(Rect, String)>,
    pick: Rect,
}

struct Edit {
    row: usize,
    text: String,
    cursor: usize,
    all: bool,
}

pub struct Dialog {
    original: Map<String, Value>,
    draft: Map<String, Value>,
    disk: Option<String>,
    baseline: Settings,
    toggles: [bool; 5],
    applied: bool,
    category: usize,
    selected: usize,
    focus: Focus,
    scroll: usize,
    dropdown: Option<usize>,
    edit: Option<Edit>,
    position: Option<Position>,
    drag: Option<(Position, Position)>,
    slider: Option<(Rect, usize)>,
    confirm: bool,
    confirm_selected: usize,
    quit_after: bool,
    note: String,
    hits: Hits,
    graphics: crate::ui::graphics::Graphics,
    palette: Option<(Map<String, Value>, Result<crate::theme::Pal, String>)>,
    /// The search box's text: the list shows the settings it finds in every category.
    query: String,
    /// Its caret, as chars from the end (`kit::line_caret`).
    query_back: usize,
    /// The quick keys' keyboard while it has the keys (the arrows choose a key).
    board: Option<Board>,
    /// The Fonts page, made when it first shows.
    fonts: Option<FontPage>,
}

fn toggles(app: &App) -> [bool; 5] {
    [app.rainbow_on, app.guides_on, app.minimap_on, app.rulers_on, app.overview_ruler_on]
}

/// The footer's note until something happens (a change, Apply, Save, an error).
const START_NOTE: &str = "Apply previews; Save keeps changes. Drag the title to see the editor.";

pub fn open(app: &mut App) {
    if app.settings_dlg.is_some() {
        return;
    }
    let disk = app.settings_file.as_deref().map(settings::read_text).transpose();
    let result = disk.and_then(|s| {
        let disk = s.flatten();
        Ok((settings::parse_jsonc(disk.as_deref().unwrap_or(""))?, disk))
    });
    match result {
        Err(e) => app.msg = format!("Cannot open Settings: {e}"),
        Ok((original, disk)) => {
            crate::nav::hover::dismiss(app);
            app.drag = Drag::None;
            app.drop = None;
            app.nav.peek = None;
            app.settings_dlg = Some(Dialog {
                draft: original.clone(),
                original,
                disk,
                baseline: app.settings.clone(),
                toggles: toggles(app),
                applied: false,
                category: 0,
                selected: 0,
                focus: Focus::Categories,
                scroll: 0,
                dropdown: None,
                edit: None,
                position: None,
                drag: None,
                slider: None,
                confirm: false,
                confirm_selected: 0,
                quit_after: false,
                note: START_NOTE.into(),
                hits: Hits::default(),
                graphics: crate::ui::graphics::Graphics::new(),
                palette: None,
                query: String::new(),
                query_back: 0,
                board: None,
                fonts: None,
            });
        }
    }
}

/// A search's lower-cased text `q` is in the setting's name, key or description.
fn found(f: &Field, q: &str) -> bool {
    [f.label, &f.key.replace('/', "."), describe(f.key), CATEGORIES[f.category]].iter().any(|t| t.to_lowercase().contains(q))
}

impl Dialog {
    /// The settings listed: the category's, or (a search) every one the text is found in.
    fn rows(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        FIELDS
            .iter()
            .enumerate()
            .filter(|(_, f)| if q.is_empty() { f.category == self.category } else { found(f, &q) })
            .map(|(i, _)| i)
            .collect()
    }

    /// The Fonts page shows (its category, no search).
    fn fonts_page(&self) -> bool {
        self.category == FONTS && self.query.trim().is_empty()
    }

    /// The setting was set (it is in the settings file), not left at its default.
    fn is_set(&self, row: usize) -> bool {
        let key = FIELDS[row].key;
        match key.split_once('/') {
            Some((k, member)) => self.draft.get(k).is_some_and(|v| v.get(member).is_some()),
            None => self.draft.contains_key(key),
        }
    }

    fn value_in(&self, map: &Map<String, Value>, row: usize) -> Value {
        let field = &FIELDS[row];
        let explicit = if let Some((key, member)) = field.key.split_once('/') {
            map.get(key).and_then(|v| v.get(member))
        } else {
            map.get(field.key)
        };
        if let Some(value) = explicit {
            return value.clone();
        }
        let compact = map.get("workbench.density").and_then(Value::as_str) == Some("compact");
        if compact {
            let spacing = match field.key {
                "termcode.spacing/sidebarWidth" => Some(30),
                "termcode.spacing/sidebarPadding"
                | "termcode.spacing/sectionGap"
                | "termcode.spacing/findWidgetPadding" => Some(0),
                "termcode.spacing/tabPadding"
                | "termcode.spacing/iconGap"
                | "termcode.spacing/titleBarPadding"
                | "termcode.spacing/buttonPadding"
                | "termcode.spacing/statusBarPadding" => Some(1),
                "termcode.spacing/activityBarWidth" => Some(3),
                _ => None,
            };
            if let Some(n) = spacing {
                return Value::from(n);
            }
            if field.key == "termcode.spacing/popupPadding" {
                return serde_json::json!([0, 0]);
            }
            if field.key == "termcode.blocks.style" {
                return Value::from("lines");
            }
        }
        default_of(field.kind)
    }

    fn value(&self, row: usize) -> Value {
        self.value_in(&self.draft, row)
    }

    fn set(&mut self, row: usize, value: Value) {
        let field = &FIELDS[row];
        if let Some((key, member)) = field.key.split_once('/') {
            let v = self.draft.entry(key).or_insert_with(|| Value::Object(Map::new()));
            if !v.is_object() {
                *v = Value::Object(Map::new());
            }
            v.as_object_mut().unwrap().insert(member.into(), value);
            // Returning an inherited setting to its original value should leave no override.
            if self.value(row) == self.value_in(&self.original, row) {
                let original = self.original.get(key).and_then(|v| v.get(member));
                if original.is_none() {
                    self.draft[key].as_object_mut().unwrap().remove(member);
                }
                if self.draft[key].as_object().is_some_and(Map::is_empty) && !self.original.contains_key(key) {
                    self.draft.remove(key);
                }
            }
        } else if value == self.value_in(&self.original, row) && !self.original.contains_key(field.key) {
            self.draft.remove(field.key);
        } else {
            self.draft.insert(field.key.into(), value);
        }
        self.note = "Changes are pending. Apply to preview, or Save to keep them.".into();
    }

    fn dirty(&self) -> bool {
        self.draft != self.original || self.edit.as_ref().is_some_and(|e| e.text != self.display(e.row))
    }

    fn display(&self, row: usize) -> String {
        let v = self.value(row);
        if matches!(FIELDS[row].kind, Text(_) | Choice(_)) {
            v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
        } else {
            v.to_string()
        }
    }

    fn commit_edit(&mut self) -> bool {
        let Some(e) = self.edit.as_ref() else {
            return true;
        };
        let row = e.row;
        let parsed = match FIELDS[row].kind {
            Json(default) => serde_json::from_str::<Value>(&crate::theme::jsonc_to_json(&e.text))
                .map_err(|e| e.to_string())
                .and_then(|v| {
                    if (default.starts_with('{') && !v.is_object()) || (default.starts_with('[') && !v.is_array()) {
                        Err("expected the same JSON object or array type as the default".into())
                    } else {
                        Ok(v)
                    }
                }),
            _ => Ok(Value::from(e.text.clone())),
        };
        let checked = parsed.and_then(|v| {
            validate(FIELDS[row].key, &v)?;
            Ok(v)
        });
        match checked {
            Ok(v) => {
                self.edit = None;
                self.set(row, v);
                true
            }
            Err(e) => {
                self.note = format!("{}: {e}", FIELDS[row].label);
                false
            }
        }
    }

    fn change(&mut self, row: usize, delta: i32) {
        let value = self.value(row);
        match FIELDS[row].kind {
            Check(default) => self.set(row, Value::Bool(!value.as_bool().unwrap_or(default))),
            Number(lo, hi, default) => self.set(
                row,
                Value::from((value.as_i64().unwrap_or(default as i64) + delta as i64).clamp(lo as i64, hi as i64)),
            ),
            Choice(options) => {
                let current = options.iter().position(|s| Some(*s) == value.as_str()).unwrap_or(0);
                let next = (current as i32 + delta).rem_euclid(options.len() as i32) as usize;
                self.set(row, Value::from(options[next]));
            }
            _ => {}
        }
    }

    fn activate(&mut self, row: usize) {
        match FIELDS[row].kind {
            Check(_) => self.change(row, 1),
            Choice(options) => {
                self.dropdown = Some(options.iter().position(|s| Some(*s) == self.value(row).as_str()).unwrap_or(0))
            }
            Json(_) if FIELDS[row].key == QUICK => {
                self.board = Some(Board { sel: (KeyCode::Char('t'), KeyModifiers::NONE), pick: None })
            }
            Text(_) | Json(_) => {
                let text = self.display(row);
                self.edit = Some(Edit { row, cursor: text.len(), text, all: false });
            }
            Number(..) => {}
        }
    }

    fn apply(&mut self, app: &mut App, save: bool) -> bool {
        if !self.commit_edit() {
            return false;
        }
        let resolved = match settings::resolve(&self.draft) {
            Ok(s) => s,
            Err(e) => {
                self.note = format!("Not applied: {e}");
                return false;
            }
        };
        if save {
            let Some(path) = app.settings_file.as_deref() else {
                self.note = "No settings file in this session".into();
                return false;
            };
            if app.docs.values().any(|d| matches!(d, Doc::Text(b) if b.path.as_deref() == Some(path) && b.dirty())) {
                self.note = "settings.json has unsaved editor changes; save or discard them first".into();
                return false;
            }
            let changes = self
                .draft
                .iter()
                .filter(|(k, v)| self.original.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            match settings::write_changes(path, self.disk.as_deref(), &changes) {
                Ok(text) => self.disk = Some(text),
                Err(e) => {
                    self.note = format!("Not saved: {e}");
                    return false;
                }
            }
        }
        app.apply_settings(resolved);
        self.applied = true;
        self.note = "Preview applied. Save to keep it; Discard restores the previous settings.".into();
        if save {
            self.original = self.draft.clone();
            self.baseline = app.settings.clone();
            self.toggles = toggles(app);
            self.applied = false;
            self.note = "Settings saved and applied.".into();
        }
        true
    }

    /// Save. On the Fonts page it is Use: the settings changed in other categories saved
    /// first when there are any (a failure stops it, its note saying why), then the change to
    /// the terminal's config for the font and size chosen asked about, as Use asks.
    /// A terminal termcode cannot tell has no Use: there Save saves settings.json alone.
    fn save(&mut self, app: &mut App) {
        if !(self.fonts_page() && self.fonts.get_or_insert_with(FontPage::load).controls() > 1) {
            self.apply(app, true);
        } else if !self.dirty() || self.apply(app, true) {
            let p = self.fonts.get_or_insert_with(FontPage::load);
            if !p.modal() {
                p.activate(2); // Use
            }
        }
    }

    fn restore(&self, app: &mut App) {
        if self.applied {
            app.apply_settings(self.baseline.clone());
            [app.rainbow_on, app.guides_on, app.minimap_on, app.rulers_on, app.overview_ruler_on] = self.toggles;
        }
    }

    fn close(&mut self, app: &mut App) -> bool {
        if self.dirty() {
            self.confirm = true;
            self.confirm_selected = 0;
            self.drag = None;
            self.slider = None;
            true
        } else {
            self.restore(app);
            false
        }
    }

    fn category(&mut self, category: usize) {
        self.category = category;
        self.board = None;
        self.query.clear();
        self.selected = 0;
        self.scroll = 0;
        self.dropdown = None;
        self.focus = Focus::Categories;
        if let Some(p) = self.fonts.as_mut() {
            p.close_popups();
        }
    }

    fn tab(&mut self, back: bool) {
        // The Fonts page: its controls in place of settings.
        let count = if self.fonts_page() { self.fonts.as_ref().map_or(1, FontPage::controls) } else { self.rows().len() };
        // Search, the categories, each setting, Apply, Save; round again.
        let current = match self.focus {
            Focus::Search => 0,
            Focus::Categories => 1,
            Focus::Fields => self.selected + 2,
            Focus::Apply => count + 2,
            Focus::Save => count + 3,
        };
        let next = (current as i32 + if back { -1 } else { 1 }).rem_euclid((count + 4) as i32) as usize;
        self.focus = match next {
            0 => Focus::Search,
            1 => Focus::Categories,
            n if n < count + 2 => {
                self.selected = n - 2;
                Focus::Fields
            }
            n if n == count + 2 => Focus::Apply,
            _ => Focus::Save,
        };
    }

    /// A key in the search box: text, Backspace; ↓ or Enter go to what it found; Esc
    /// empties it (then closes, as Esc does).
    fn search_key(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Down | KeyCode::Enter if !self.rows().is_empty() => self.focus = Focus::Fields,
            KeyCode::Esc if !self.query.is_empty() => self.query.clear(),
            // The box's own keys, at its caret: only an edit starts the list again.
            _ => match crate::ui::kit::line_key(&mut self.query, &mut self.query_back, k) {
                None => return false,
                Some(false) => return true,
                Some(true) => {}
            },
        }
        (self.selected, self.scroll) = (0, 0);
        true
    }

    fn key(&mut self, app: &mut App, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.confirm {
            match k.code {
                KeyCode::Esc => {
                    self.confirm = false;
                    self.quit_after = false;
                }
                KeyCode::Left | KeyCode::BackTab => self.confirm_selected = (self.confirm_selected + 2) % 3,
                KeyCode::Right | KeyCode::Tab => self.confirm_selected = (self.confirm_selected + 1) % 3,
                KeyCode::Enter => return self.confirm_action(app, self.confirm_selected),
                _ => {}
            }
            return true;
        }
        if ctrl && k.code == KeyCode::Char('q') {
            self.quit_after = true;
            return self.close(app);
        }
        if ctrl && k.code == KeyCode::Char('s') {
            self.save(app);
            return true;
        }
        if ctrl && k.code == KeyCode::Char('v') {
            if let Some(text) = crate::panel::clipboard_get() {
                self.insert(&text);
            }
            return true;
        }
        if ctrl && k.code == KeyCode::Char('a') {
            if let Some(e) = self.edit.as_mut() {
                e.all = true;
            }
            return true;
        }
        // The Fonts page's list or question: every key theirs.
        if self.fonts_page() && self.fonts.as_ref().is_some_and(FontPage::modal) {
            if let Some(p) = self.fonts.as_mut() {
                p.key(k, &mut self.selected);
            }
            return true;
        }
        if self.board.is_some() {
            self.board_key(k);
            return true;
        }
        if self.edit.is_some() {
            match k.code {
                KeyCode::Esc => {
                    self.edit = None;
                }
                KeyCode::Enter | KeyCode::Tab | KeyCode::BackTab => {
                    if self.commit_edit() && k.code != KeyCode::Enter {
                        self.tab(k.code == KeyCode::BackTab);
                    }
                }
                _ => self.edit_key(k),
            }
            return true;
        }
        // Ctrl+F or / : the search box.
        if ctrl && k.code == KeyCode::Char('f') || self.focus != Focus::Search && k.code == KeyCode::Char('/') {
            self.focus = Focus::Search;
            return true;
        }
        if self.focus == Focus::Search && self.search_key(k) {
            return true;
        }
        // The Fonts page (no settings.json rows): its controls, else the window's keys.
        if self.fonts_page() {
            if self.focus == Focus::Fields && self.fonts.get_or_insert_with(FontPage::load).key(k, &mut self.selected) {
                return true;
            }
            match k.code {
                KeyCode::Esc => return self.close(app),
                KeyCode::Tab | KeyCode::BackTab => self.tab(k.code == KeyCode::BackTab || k.modifiers.contains(KeyModifiers::SHIFT)),
                KeyCode::Up if self.focus == Focus::Categories => self.category((self.category + CATEGORIES.len() - 1) % CATEGORIES.len()),
                KeyCode::Down if self.focus == Focus::Categories => self.category((self.category + 1) % CATEGORIES.len()),
                KeyCode::Right | KeyCode::Enter if self.focus == Focus::Categories => (self.focus, self.selected) = (Focus::Fields, 0),
                KeyCode::Enter | KeyCode::Char(' ') if self.focus == Focus::Apply => {
                    self.apply(app, false);
                }
                KeyCode::Enter | KeyCode::Char(' ') if self.focus == Focus::Save => self.save(app),
                _ => {}
            }
            return true;
        }
        let rows = self.rows();
        if rows.is_empty() {
            match k.code {
                KeyCode::Esc => return self.close(app),
                KeyCode::Tab | KeyCode::BackTab => self.tab(k.code == KeyCode::BackTab),
                // A search that found nothing: the categories still go by ↑↓ (the search let go).
                KeyCode::Up if self.focus == Focus::Categories => self.category((self.category + CATEGORIES.len() - 1) % CATEGORIES.len()),
                KeyCode::Down if self.focus == Focus::Categories => self.category((self.category + 1) % CATEGORIES.len()),
                _ => {}
            }
            return true;
        }
        let row = rows[self.selected.min(rows.len() - 1)];
        if let Some(option) = self.dropdown {
            if let Choice(options) = FIELDS[row].kind {
                match k.code {
                    KeyCode::Esc => self.dropdown = None,
                    KeyCode::Up => self.dropdown = Some((option + options.len() - 1) % options.len()),
                    KeyCode::Down => self.dropdown = Some((option + 1) % options.len()),
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        self.set(row, Value::from(options[option]));
                        self.dropdown = None;
                    }
                    _ => {}
                }
            }
            return true;
        }
        match k.code {
            KeyCode::Esc => return self.close(app),
            KeyCode::Tab | KeyCode::BackTab => {
                self.tab(k.code == KeyCode::BackTab || k.modifiers.contains(KeyModifiers::SHIFT))
            }
            KeyCode::Up if self.focus == Focus::Categories => {
                self.category((self.category + CATEGORIES.len() - 1) % CATEGORIES.len())
            }
            KeyCode::Down if self.focus == Focus::Categories => self.category((self.category + 1) % CATEGORIES.len()),
            KeyCode::Right | KeyCode::Enter if self.focus == Focus::Categories => self.focus = Focus::Fields,
            KeyCode::Up if self.focus == Focus::Fields => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down if self.focus == Focus::Fields => self.selected = (self.selected + 1).min(rows.len() - 1),
            KeyCode::PageUp if self.focus == Focus::Fields => self.selected = self.selected.saturating_sub(5),
            KeyCode::PageDown if self.focus == Focus::Fields => self.selected = (self.selected + 5).min(rows.len() - 1),
            KeyCode::Left if self.focus == Focus::Fields => self.change(row, -1),
            KeyCode::Right if self.focus == Focus::Fields => self.change(row, 1),
            KeyCode::Enter | KeyCode::Char(' ') => match self.focus {
                Focus::Fields => self.activate(row),
                Focus::Apply => {
                    self.apply(app, false);
                }
                Focus::Save => self.save(app),
                _ => {}
            },
            _ => {}
        }
        true
    }

    fn confirm_action(&mut self, app: &mut App, button: usize) -> bool {
        match button {
            1 => {
                self.restore(app);
                false
            }
            2 if self.apply(app, true) => false,
            _ => {
                self.confirm = false;
                self.quit_after = false;
                true
            }
        }
    }

    /// The quick keys as the draft has them: the defaults with the user's over them.
    fn quick(&self) -> Vec<(Chord, String)> {
        settings::prefix_keys(self.draft.get(QUICK)).unwrap_or_default()
    }

    /// `chord` runs `cmd` ("": none). Only what differs from the defaults is written.
    fn bind(&mut self, chord: Chord, cmd: &str) {
        let row = FIELDS.iter().position(|f| f.key == QUICK).expect("the quick keys' setting");
        let mut user = self.draft.get(QUICK).and_then(Value::as_object).cloned().unwrap_or_default();
        user.retain(|k, _| crate::parse::parse_chord(k).ok() != Some(chord));
        let default = settings::prefix_keys(None).unwrap_or_default().into_iter().find(|(c, _)| *c == chord).map(|(_, n)| n);
        if default.as_deref().unwrap_or("") != cmd {
            user.insert(chord_name(chord), Value::from(cmd));
        }
        self.set(row, if user.is_empty() { default_of(FIELDS[row].kind) } else { Value::Object(user) });
    }

    /// The chosen key's command list, at its command.
    fn open_pick(&mut self) {
        let Some(sel) = self.board.as_ref().map(|b| b.sel) else { return };
        let cur = self.quick().into_iter().find(|(c, _)| *c == sel).map(|(_, n)| n).unwrap_or_default();
        let at = pick_items("").iter().position(|i| *i == cur).unwrap_or(0);
        if let Some(b) = self.board.as_mut() {
            b.pick = Some(Pick { query: String::new(), back: 0, at });
        }
    }

    /// The key beside the chosen one as drawn: along its row (`dx`), or the nearest in
    /// the row above or below (`dy`).
    fn step(&mut self, dx: i32, dy: i32) {
        let Some(b) = self.board.as_mut() else { return };
        let Some(cur) = self.hits.keys.iter().find(|k| k.1 == b.sel).map(|k| k.0) else { return };
        let mid = |r: Rect| r.x as i32 + r.width as i32 / 2;
        let next = self
            .hits
            .keys
            .iter()
            .filter(|(r, _)| if dy == 0 { r.y == cur.y && (mid(*r) - mid(cur)) * dx > 0 } else { (r.y as i32 - cur.y as i32) * dy > 0 })
            .min_by_key(|(r, _)| ((r.y as i32 - cur.y as i32).abs(), (mid(*r) - mid(cur)).abs()));
        if let Some(&(_, c)) = next {
            b.sel = c;
        }
    }

    /// A key while the keyboard shows: the arrows choose a key, a typed one goes to its
    /// key, Enter opens its command list; in the list, typing finds a command, ↑↓ choose,
    /// Enter gives it to the key. Esc closes the list, then the keyboard.
    fn board_key(&mut self, k: KeyEvent) {
        let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let Some(b) = self.board.as_mut() else { return };
        if let Some(p) = b.pick.as_mut() {
            let last = pick_items(&p.query).len().saturating_sub(1);
            match k.code {
                KeyCode::Esc => b.pick = None,
                KeyCode::Up => p.at = p.at.saturating_sub(1),
                KeyCode::Down => p.at = (p.at + 1).min(last),
                KeyCode::PageUp => p.at = p.at.saturating_sub(8),
                KeyCode::PageDown => p.at = (p.at + 8).min(last),
                KeyCode::Enter => {
                    let (sel, cmd) = (b.sel, pick_items(&p.query).swap_remove(p.at.min(last)));
                    b.pick = None;
                    self.bind(sel, &cmd);
                }
                // The box's own keys, at its caret: an edit goes to the best match, past "none".
                _ => {
                    if crate::ui::kit::line_key(&mut p.query, &mut p.back, k) == Some(true) {
                        p.at = usize::from(!p.query.is_empty() && pick_items(&p.query).len() > 1);
                    }
                }
            }
            return;
        }
        match k.code {
            KeyCode::Esc => self.board = None,
            KeyCode::Tab | KeyCode::BackTab => {
                self.board = None;
                self.tab(k.code == KeyCode::BackTab);
            }
            KeyCode::Enter => self.open_pick(),
            KeyCode::Left => self.step(-1, 0),
            KeyCode::Right => self.step(1, 0),
            KeyCode::Up => self.step(0, -1),
            KeyCode::Down => self.step(0, 1),
            KeyCode::Char(c) if plain => {
                let c = (KeyCode::Char(c.to_ascii_lowercase()), KeyModifiers::NONE);
                if self.hits.keys.iter().any(|k| k.1 == c) {
                    b.sel = c;
                }
            }
            _ => {}
        }
    }

    fn edit_key(&mut self, k: KeyEvent) {
        let Some(e) = self.edit.as_mut() else {
            return;
        };
        let prev = |s: &str, i| s[..i].char_indices().next_back().map_or(0, |(j, _)| j);
        match k.code {
            KeyCode::Home => {
                e.cursor = 0;
                e.all = false;
            }
            KeyCode::End => {
                e.cursor = e.text.len();
                e.all = false;
            }
            KeyCode::Left => {
                e.cursor = prev(&e.text, e.cursor);
                e.all = false;
            }
            KeyCode::Right => {
                e.cursor += e.text[e.cursor..].chars().next().map_or(0, char::len_utf8);
                e.all = false;
            }
            KeyCode::Backspace | KeyCode::Delete if e.all => {
                e.text.clear();
                e.cursor = 0;
                e.all = false;
            }
            KeyCode::Backspace if e.cursor > 0 => {
                let i = prev(&e.text, e.cursor);
                e.text.replace_range(i..e.cursor, "");
                e.cursor = i;
            }
            KeyCode::Delete if e.cursor < e.text.len() => {
                let end = e.cursor + e.text[e.cursor..].chars().next().unwrap().len_utf8();
                e.text.replace_range(e.cursor..end, "");
            }
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.insert(&c.to_string())
            }
            _ => {}
        }
    }

    fn insert(&mut self, text: &str) {
        if self.confirm {
            return;
        }
        if self.fonts_page() && self.fonts.as_mut().is_some_and(|p| p.paste(text)) {
            return;
        }
        // A quick key's list, else (no field edited) the search box: the first line, at the caret.
        let line = text.lines().next().unwrap_or("");
        if let Some(b) = self.board.as_mut() {
            if let Some(p) = b.pick.as_mut() {
                p.query.insert_str(crate::ui::kit::line_caret(&p.query, p.back), line);
                p.at = usize::from(!p.query.is_empty() && pick_items(&p.query).len() > 1);
            }
            return;
        }
        let Some(e) = self.edit.as_mut() else {
            if self.focus == Focus::Search {
                self.query.insert_str(crate::ui::kit::line_caret(&self.query, self.query_back), line);
                (self.selected, self.scroll) = (0, 0);
            }
            return;
        };
        if e.text.len().saturating_add(text.len()) > crate::editor::MAX_BYTES as usize {
            self.note = "Setting exceeds 1 MB".into();
            return;
        }
        if e.all {
            e.text.clear();
            e.cursor = 0;
            e.all = false;
        }
        let text = text.replace(['\r', '\n'], " ");
        e.text.insert_str(e.cursor, &text);
        e.cursor += text.len();
    }

    fn slider_at(&mut self, r: Rect, row: usize, x: u16) {
        if let Number(lo, hi, _) = FIELDS[row].kind {
            let width = r.width.saturating_sub(1).max(1) as u32;
            let at = x.saturating_sub(r.x).min(r.width.saturating_sub(1)) as u32;
            self.set(row, Value::from(lo as u32 + (at * (hi - lo) as u32 + width / 2) / width));
        }
    }

    fn mouse(&mut self, app: &mut App, m: MouseEvent) -> bool {
        let p = Position::new(m.column, m.row);
        // The wheel over the Fonts page's open list goes through it.
        let wheel = matches!(m.kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown);
        if wheel && !self.confirm && self.fonts_page() && self.fonts.as_mut().is_some_and(|f| f.wheel(p, m.kind == MouseEventKind::ScrollDown)) {
            return true;
        }
        match m.kind {
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag = None;
                self.slider = None;
            }
            MouseEventKind::Drag(MouseButton::Left) if !self.confirm => {
                if let Some((start, origin)) = self.drag {
                    self.position = Some(Position::new(
                        (origin.x as i32 + p.x as i32 - start.x as i32).max(0) as u16,
                        (origin.y as i32 + p.y as i32 - start.y as i32).max(0) as u16,
                    ));
                } else if let Some((r, row)) = self.slider {
                    self.slider_at(r, row, p.x);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.confirm {
                    if let Some((_, action)) = self.hits.buttons.iter().find(|(r, _)| r.contains(p)) {
                        return self.confirm_action(app, *action);
                    }
                    return true;
                }
                // The Fonts page: its list or question takes the click; its controls theirs.
                if self.fonts_page() {
                    if let Some(f) = self.fonts.as_mut() {
                        if f.modal() {
                            f.click(p);
                            return true;
                        }
                        if let Some(n) = f.control_at(p) {
                            (self.focus, self.selected) = (Focus::Fields, n);
                            f.press(n, p);
                            return true;
                        }
                    }
                }
                if self.hits.close.contains(p) {
                    return self.close(app);
                }
                if self.hits.title.contains(p) {
                    self.drag = Some((p, self.hits.area.as_position()));
                    self.dropdown = None;
                    return true;
                }
                if let Some((_, option)) = self.hits.options.iter().find(|(r, _)| r.contains(p)).copied() {
                    let row = self.rows()[self.selected];
                    if let Choice(options) = FIELDS[row].kind {
                        self.set(row, Value::from(options[option]));
                    }
                    self.dropdown = None;
                    return true;
                }
                if self.dropdown.take().is_some() {
                    return true;
                }
                if let Some((_, button)) = self.hits.buttons.iter().find(|(r, _)| r.contains(p)).copied() {
                    if button == 0 {
                        self.focus = Focus::Apply;
                        self.apply(app, false);
                    } else {
                        self.focus = Focus::Save;
                        self.save(app);
                    }
                    return true;
                }
                if !self.commit_edit() {
                    return true;
                }
                // The quick keys: a command clicked in a key's list goes to the key; a key
                // clicked opens its list; a click anywhere else leaves the keyboard.
                if let Some(b) = self.board.as_mut().filter(|b| b.pick.is_some()) {
                    if let Some((_, cmd)) = self.hits.picks.iter().find(|(r, _)| r.contains(p)).cloned() {
                        let sel = b.sel;
                        b.pick = None;
                        self.bind(sel, &cmd);
                        return true;
                    }
                    if self.hits.pick.contains(p) {
                        return true;
                    }
                }
                self.board = None;
                if let Some(&(_, c)) = self.hits.keys.iter().find(|(r, _)| r.contains(p)) {
                    self.board = Some(Board { sel: c, pick: None });
                    self.focus = Focus::Fields;
                    self.selected = self.rows().iter().position(|&i| FIELDS[i].key == QUICK).unwrap_or(self.selected);
                    self.open_pick();
                    return true;
                }
                if self.hits.search.contains(p) {
                    self.board = None;
                    self.focus = Focus::Search;
                    return true;
                }
                if let Some((_, category)) = self.hits.categories.iter().find(|(r, _)| r.contains(p)).copied() {
                    self.category(category);
                }
                if let Some((_, control, row)) = self.hits.rows.iter().find(|(r, _, _)| r.contains(p)).copied() {
                    self.selected = self.rows().iter().position(|i| *i == row).unwrap_or(0);
                    self.focus = Focus::Fields;
                    if matches!(FIELDS[row].kind, Number(..)) && control.contains(p) {
                        self.slider = Some((control, row));
                        self.slider_at(control, row, p.x);
                    } else if !matches!(FIELDS[row].kind, Number(..)) {
                        self.activate(row);
                    }
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self.hits.pick.contains(p) && self.board.as_ref().is_some_and(|b| b.pick.is_some()) =>
            {
                if let Some(pk) = self.board.as_mut().and_then(|b| b.pick.as_mut()) {
                    let last = pick_items(&pk.query).len().saturating_sub(1);
                    pk.at = if m.kind == MouseEventKind::ScrollDown { (pk.at + 3).min(last) } else { pk.at.saturating_sub(3) };
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if !self.confirm && self.hits.nav.contains(p) && self.commit_edit() => {
                let n = if m.kind == MouseEventKind::ScrollDown { (self.category + 1).min(CATEGORIES.len() - 1) } else { self.category.saturating_sub(1) };
                self.category(n);
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if !self.confirm && self.hits.content.contains(p) && self.commit_edit() =>
            {
                let rows = self.rows();
                if rows.is_empty() {
                    return true;
                }
                let step = 1;
                self.board = None;
                if m.kind == MouseEventKind::ScrollDown {
                    self.selected = (self.selected + step).min(rows.len() - 1);
                } else {
                    self.selected = self.selected.saturating_sub(step);
                }
                self.focus = Focus::Fields;
                self.dropdown = None;
            }
            _ => {}
        }
        true
    }
}

pub fn key(app: &mut App, k: KeyEvent) {
    let Some(mut d) = app.settings_dlg.take() else {
        return;
    };
    let keep = d.key(app, k);
    finish(app, d, keep);
}

pub fn mouse(app: &mut App, m: MouseEvent) -> bool {
    let Some(mut d) = app.settings_dlg.take() else {
        return false;
    };
    // Where the pointer is, for what lights under it (the kit's buttons, the keyboard).
    if m.kind == MouseEventKind::Moved {
        app.hover = Some(Position::new(m.column, m.row));
    }
    let keep = d.mouse(app, m);
    finish(app, d, keep);
    true
}

pub fn paste(app: &mut App, text: &str) {
    if let Some(d) = app.settings_dlg.as_mut() {
        d.insert(text);
    }
}

fn finish(app: &mut App, d: Dialog, keep: bool) {
    if keep {
        app.settings_dlg = Some(d);
    } else {
        app.check_settings();
        if d.quit_after {
            app.request_quit();
        }
    }
}

#[cfg(test)]
mod tests;
