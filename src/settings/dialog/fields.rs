//! The settings the dialog lists (`FIELDS`: each one's category, label, key and kind), what
//! each does, and the commented settings.json template written from them.

use super::*;
use Kind::*;

pub(super) const CATEGORIES: &[&str] =
    &["Appearance", "Layout", "Editor", "Minimap", "Indent Rainbow", "Files & Session", "Source Control", "Keys", "API", "Assist Key", "Fonts"];

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Check(bool),
    Number(u16, u16, u16),
    Choice(&'static [&'static str]),
    Text(&'static str),
    Json(&'static str),
}

pub(super) struct Field {
    pub(super) category: usize,
    pub(super) label: &'static str,
    // A slash separates a member of the spacing object from its top-level key.
    pub(super) key: &'static str,
    pub(super) kind: Kind,
}

pub(super) const FIELDS: &[Field] = &[
    Field { category: 0, label: "Color theme", key: "workbench.colorTheme", kind: Text(settings::EMBEDDED_ID) },
    Field { category: 0, label: "Follow VS Code theme", key: "termcode.followVSCode", kind: Check(false) },
    Field { category: 0, label: "Density", key: "workbench.density", kind: Choice(&["comfortable", "compact"]) },
    Field {
        category: 0,
        label: "Block borders",
        key: "termcode.blocks.style",
        kind: Choice(&["cards", "lines", "none"]),
    },
    Field { category: 0, label: "Icons", key: "termcode.icons", kind: Choice(&["auto", "nerd", "unicode", "ascii"]) },
    Field { category: 0, label: "Colors", key: "termcode.colors", kind: Choice(&["auto", "truecolor", "256", "16"]) },
    Field { category: 0, label: "Workbench colors (JSON)", key: "workbench.colorCustomizations", kind: Json("{}") },
    Field { category: 0, label: "Token colors (JSON)", key: "editor.tokenColorCustomizations", kind: Json("{}") },
    Field { category: 0, label: "File icons (JSON)", key: "termcode.fileIcons", kind: Json("{}") },
    Field { category: 1, label: "Sidebar width", key: "termcode.spacing/sidebarWidth", kind: Number(12, 200, 36) },
    Field { category: 1, label: "Sidebar padding", key: "termcode.spacing/sidebarPadding", kind: Number(0, 4, 2) },
    Field { category: 1, label: "Section gap", key: "termcode.spacing/sectionGap", kind: Number(0, 3, 1) },
    Field { category: 1, label: "Editor padding", key: "termcode.spacing/editorPadding", kind: Number(0, 8, 0) },
    Field { category: 1, label: "Tab padding", key: "termcode.spacing/tabPadding", kind: Number(0, 4, 2) },
    Field { category: 1, label: "Status item gap", key: "termcode.spacing/statusBarGap", kind: Number(1, 8, 3) },
    Field {
        category: 1,
        label: "Activity bar width",
        key: "termcode.spacing/activityBarWidth",
        kind: Number(2, 9, 5),
    },
    Field { category: 1, label: "List item gap", key: "termcode.spacing/listItemGap", kind: Number(0, 1, 0) },
    Field {
        category: 1,
        label: "Popup padding [x,y] (JSON)",
        key: "termcode.spacing/popupPadding",
        kind: Json("[3,1]"),
    },
    Field { category: 1, label: "Icon gap", key: "termcode.spacing/iconGap", kind: Number(1, 4, 2) },
    Field { category: 1, label: "Tree indent", key: "termcode.spacing/treeIndent", kind: Number(0, 8, 2) },
    Field { category: 1, label: "Title padding", key: "termcode.spacing/titleBarPadding", kind: Number(0, 6, 2) },
    Field { category: 1, label: "Button padding", key: "termcode.spacing/buttonPadding", kind: Number(0, 4, 2) },
    Field {
        category: 1,
        label: "Find widget padding",
        key: "termcode.spacing/findWidgetPadding",
        kind: Number(0, 3, 1),
    },
    Field {
        category: 1,
        label: "Status bar padding",
        key: "termcode.spacing/statusBarPadding",
        kind: Number(0, 6, 2),
    },
    Field { category: 2, label: "Tab size", key: "editor.tabSize", kind: Number(1, 16, 4) },
    Field {
        category: 2,
        label: "Render whitespace",
        key: "editor.renderWhitespace",
        kind: Choice(&["boundary", "none", "selection", "trailing", "all"]),
    },
    Field {
        category: 2,
        label: "Word occurrences",
        key: "editor.occurrencesHighlight",
        kind: Choice(&["singleFile", "off"]),
    },
    Field { category: 2, label: "Matching brackets", key: "editor.matchBrackets", kind: Choice(&["always", "never"]) },
    Field { category: 2, label: "Bracket pair colours", key: "editor.bracketPairColorization.enabled", kind: Check(true) },
    Field { category: 2, label: "Word wrap", key: "editor.wordWrap", kind: Choice(&["off", "on"]) },
    Field { category: 2, label: "Breadcrumbs", key: "breadcrumbs.enabled", kind: Check(true) },
    Field { category: 2, label: "Error checking (shell, C/C++)", key: "termcode.errorChecking", kind: Check(true) },
    Field {
        category: 2,
        label: "Auto-close brackets",
        key: "editor.autoClosingBrackets",
        kind: Choice(&["always", "never"]),
    },
    Field {
        category: 2,
        label: "Auto-close quotes",
        key: "editor.autoClosingQuotes",
        kind: Choice(&["always", "never"]),
    },
    Field { category: 2, label: "Indent guides", key: "editor.guides.indentation", kind: Check(true) },
    Field { category: 2, label: "Column rulers (JSON)", key: "editor.rulers", kind: Json("[90]") },
    Field {
        category: 2,
        label: "Multiple definitions",
        key: "editor.gotoLocation.multipleDefinitions",
        kind: Choice(&["peek", "gotoAndPeek", "goto"]),
    },
    Field { category: 3, label: "Enable minimap", key: "editor.minimap.enabled", kind: Check(true) },
    Field { category: 3, label: "Maximum column", key: "editor.minimap.maxColumn", kind: Number(20, 400, 120) },
    Field { category: 3, label: "Render characters", key: "editor.minimap.renderCharacters", kind: Check(true) },
    Field {
        category: 3,
        label: "Show slider",
        key: "editor.minimap.showSlider",
        kind: Choice(&["always", "mouseover"]),
    },
    Field { category: 3, label: "Minimap side", key: "editor.minimap.side", kind: Choice(&["right", "left"]) },
    Field { category: 3, label: "Minimap scale", key: "editor.minimap.scale", kind: Number(1, 3, 3) },
    Field {
        category: 3,
        label: "Minimap size",
        key: "editor.minimap.size",
        kind: Choice(&["proportional", "fill", "fit"]),
    },
    Field {
        category: 3,
        label: "Minimum editor width",
        key: "termcode.minimap.minEditorWidth",
        kind: Number(10, 400, 40),
    },
    Field { category: 4, label: "Enable indent rainbow", key: "indentRainbow.enabled", kind: Check(true) },
    Field {
        category: 4,
        label: "Indicator style",
        key: "indentRainbow.indicatorStyle",
        kind: Choice(&["classic", "light"]),
    },
    Field {
        category: 4,
        label: "Rainbow colors (JSON)",
        key: "indentRainbow.colors",
        kind: Json(
            r#"["rgba(255,255,64,0.07)","rgba(127,255,127,0.07)","rgba(255,127,255,0.07)","rgba(79,236,236,0.07)"]"#,
        ),
    },
    Field {
        category: 4,
        label: "Indent error color",
        key: "indentRainbow.errorColor",
        kind: Text("rgba(128,32,32,0.6)"),
    },
    Field {
        category: 4,
        label: "Mixed-tab color",
        key: "indentRainbow.tabmixColor",
        kind: Text("rgba(128,32,96,0.6)"),
    },
    Field {
        category: 4,
        label: "Excluded languages (JSON)",
        key: "indentRainbow.excludedLanguages",
        kind: Json(r#"["plaintext"]"#),
    },
    Field { category: 4, label: "Included languages (JSON)", key: "indentRainbow.includedLanguages", kind: Json("[]") },
    Field {
        category: 4,
        label: "Ignore error languages (JSON)",
        key: "indentRainbow.ignoreErrorLanguages",
        kind: Json(r#"["markdown"]"#),
    },
    Field {
        category: 4,
        label: "Ignore line patterns (JSON)",
        key: "indentRainbow.ignoreLinePatterns",
        kind: Json(r#"["/[ \\t]* [*]/g","/[ \\t]+[/]{2}/g"]"#),
    },
    Field { category: 5, label: "Trim trailing whitespace", key: "files.trimTrailingWhitespace", kind: Check(true) },
    Field { category: 5, label: "Insert final newline", key: "files.insertFinalNewline", kind: Check(true) },
    Field { category: 5, label: "Restore session", key: "termcode.restoreSession", kind: Check(true) },
    Field {
        category: 5,
        label: "Restore file view state",
        key: "workbench.editor.restoreViewState",
        kind: Check(true),
    },
    Field { category: 5, label: "Enable sticky scroll", key: "workbench.tree.enableStickyScroll", kind: Check(true) },
    Field { category: 5, label: "Reveal the open file", key: "explorer.autoReveal", kind: Check(true) },
    Field {
        category: 5,
        label: "Sticky scroll rows",
        key: "workbench.tree.stickyScrollMaxItemCount",
        kind: Number(1, 10, 1),
    },
    Field { category: 6, label: "Status bar blame", key: "git.blame.statusBarItem.enabled", kind: Check(true) },
    Field { category: 6, label: "Inline blame", key: "git.blame.editorDecoration.enabled", kind: Check(false) },
    Field { category: 6, label: "Confirm sync", key: "git.confirmSync", kind: Check(true) },
    Field { category: 7, label: "Prefix", key: "termcode.prefix", kind: Text(crate::settings::DEFAULT_PREFIX) },
    Field { category: 7, label: "Quick keys", key: "termcode.prefixKeys", kind: Json(crate::settings::DEFAULT_PREFIX_KEYS) },
    Field { category: 7, label: "Keybindings (JSON)", key: "termcode.keybindings", kind: Json("{}") },
    Field { category: 8, label: "Programs may", key: "termcode.api", kind: Choice(&["ask", "read-only", "off"]) },
    // Terminal pane assist keys: git's pager in a window, its editor the Commit popup, each
    // command on its own.
    Field { category: 9, label: "Git", key: "termcode.assist.git", kind: Check(true) },
    Field { category: 9, label: "git log", key: "termcode.assist.git.log", kind: Check(true) },
    Field { category: 9, label: "git diff", key: "termcode.assist.git.diff", kind: Check(true) },
    Field { category: 9, label: "git show", key: "termcode.assist.git.show", kind: Check(true) },
    Field { category: 9, label: "git blame", key: "termcode.assist.git.blame", kind: Check(true) },
    Field { category: 9, label: "git branch", key: "termcode.assist.git.branch", kind: Check(true) },
    Field { category: 9, label: "git tag", key: "termcode.assist.git.tag", kind: Check(true) },
    Field { category: 9, label: "git grep", key: "termcode.assist.git.grep", kind: Check(true) },
    Field { category: 9, label: "git reflog", key: "termcode.assist.git.reflog", kind: Check(true) },
    Field { category: 9, label: "git stash", key: "termcode.assist.git.stash", kind: Check(true) },
    Field { category: 9, label: "git commit", key: "termcode.assist.git.commit", kind: Check(true) },
    Field { category: 9, label: "git rebase -i", key: "termcode.assist.git.rebase", kind: Check(true) },
];

/// What a setting does, under its name (and what the search box also finds).
pub(super) fn describe(key: &str) -> &'static str {
    match key {
        "workbench.colorTheme" => "The color theme: a VS Code theme's name, or a path to its JSON file.",
        "termcode.followVSCode" => "Use the theme VS Code is set to, read from its settings.",
        "workbench.density" => "Comfortable spacing, or compact for small terminals.",
        "termcode.blocks.style" => "How panels are framed: cards, lines between them, or nothing.",
        "termcode.icons" => "Icon glyphs: Nerd Font, plain Unicode or ASCII (auto picks by the fonts found).",
        "termcode.colors" => "Colour depth sent to the terminal (auto reads it from the environment).",
        "workbench.colorCustomizations" => "Workbench colour overrides, as VS Code's setting of that name.",
        "editor.tokenColorCustomizations" => "Syntax colour overrides, as VS Code's setting of that name.",
        "termcode.fileIcons" => "File and folder icons by name or extension, over the built-in ones.",
        "termcode.spacing/sidebarWidth" => "The sidebar's width, in columns.",
        "termcode.spacing/sidebarPadding" => "Blank columns inside the sidebar's edges.",
        "termcode.spacing/sectionGap" => "Blank rows between the sidebar's sections.",
        "termcode.spacing/editorPadding" => "Blank columns left of the editor's text.",
        "termcode.spacing/tabPadding" => "Blank columns on each side of a tab's name.",
        "termcode.spacing/statusBarGap" => "Columns between the status bar's items.",
        "termcode.spacing/activityBarWidth" => "The activity bar's width, in columns.",
        "termcode.spacing/listItemGap" => "A blank row between list items (1) or none (0).",
        "termcode.spacing/popupPadding" => "Columns and rows inside popups, as [x, y].",
        "termcode.spacing/iconGap" => "Columns between an icon and its text.",
        "termcode.spacing/treeIndent" => "Columns each Explorer level is indented by.",
        "termcode.spacing/titleBarPadding" => "Blank columns at the title bar's ends.",
        "termcode.spacing/buttonPadding" => "Blank columns inside a button.",
        "termcode.spacing/findWidgetPadding" => "Blank columns inside the Find widget.",
        "termcode.spacing/statusBarPadding" => "Blank columns at the status bar's ends.",
        "editor.tabSize" => "Columns a tab takes, and an indent when the file does not say.",
        "editor.renderWhitespace" => "Show spaces and tabs: none, between words (boundary), selected, or all.",
        "editor.occurrencesHighlight" => "Light up the other places of the word under the cursor.",
        "editor.matchBrackets" => "Light up the bracket that matches the one at the cursor.",
        "editor.bracketPairColorization.enabled" => "Colour nested brackets by depth.",
        "editor.wordWrap" => "Wrap long lines at the editor's edge.",
        "breadcrumbs.enabled" => "The file's path and the symbols around the cursor, over the text.",
        "termcode.errorChecking" => "Underline problems shellcheck and the C/C++ compiler find.",
        "termcode.keybindings" => "Your own keys for F1 commands: \"ctrl+alt+p\": \"Git: Pull\".",
        "termcode.prefix" => "The key before a quick key, anywhere, the terminal too: then one key runs a command.",
        "termcode.prefixKeys" => "The quick keys after the prefix: click a key (or Enter, then the arrows) to give it a command.",
        "editor.autoClosingBrackets" => "Type the closing bracket with the opening one.",
        "editor.autoClosingQuotes" => "Type the closing quote with the opening one.",
        "editor.guides.indentation" => "Thin lines at each indentation level.",
        "editor.rulers" => "Vertical lines at these columns, as [80, 120].",
        "editor.gotoLocation.multipleDefinitions" => "Go to Definition with more than one: peek them, or go to the first.",
        "editor.minimap.enabled" => "The code overview at the editor's side.",
        "editor.minimap.maxColumn" => "The widest a line is drawn in the minimap.",
        "editor.minimap.renderCharacters" => "Draw the text's shapes, or plain blocks.",
        "editor.minimap.showSlider" => "When the visible part shows on the minimap.",
        "editor.minimap.side" => "Which side of the editor the minimap is on.",
        "editor.minimap.size" => "How the minimap fits the file: proportional, fill or fit.",
        "editor.minimap.scale" => "How large the minimap draws code in Ghostty and kitty: 1, 2 or 3 (a line 2, 4 or 6 pixels tall).",
        "termcode.minimap.minEditorWidth" => "Hide the minimap when the editor is narrower than this.",
        "indentRainbow.enabled" => "Colour each indentation level.",
        "indentRainbow.indicatorStyle" => "Colour whole indents (classic) or a light line (light).",
        "indentRainbow.colors" => "The colours, one per level, as a JSON list.",
        "indentRainbow.errorColor" => "The colour of an indent that is not a multiple of the tab size.",
        "indentRainbow.tabmixColor" => "The colour of an indent mixing tabs and spaces.",
        "indentRainbow.excludedLanguages" => "Languages without the rainbow.",
        "indentRainbow.includedLanguages" => "Only these languages (empty: all).",
        "indentRainbow.ignoreErrorLanguages" => "Languages whose odd indents are not errors.",
        "indentRainbow.ignoreLinePatterns" => "Lines matching these patterns are left alone.",
        "files.trimTrailingWhitespace" => "Remove spaces at the ends of lines when saving.",
        "files.insertFinalNewline" => "End the file with a newline when saving.",
        "termcode.restoreSession" => "Reopen the tabs and layout a folder had last time.",
        "termcode.api" => "What other programs (scripts, AI agents) may do through `termcode api`: ask you before they change files or run anything, only read, or nothing.",
        "termcode.assist.git" => "Terminal pane assist keys for git: in termcode's terminal, git's output opens in a window over termcode, read as less (search, & to filter, copy, the branch above), and git commit and git rebase -i write in termcode's Commit popup. Off: git pages and edits as in any terminal.",
        "termcode.assist.git.commit" => "git commit's message (and a merge's, a revert's, a rebase's reword and squash) in the Commit popup, git's notes and --verbose diff beside it; Cancel aborts the commit. Off, or GIT_EDITOR set: your own editor, as in any terminal.",
        "termcode.assist.git.rebase" => "git rebase -i's todo in the same popup: Alt+Up/Down moves a line, Alt+P/R/E/S/F/D sets its verb; Cancel aborts the rebase. Off, or your own sequence.editor or GIT_EDITOR: your editor.",
        k if k.starts_with("termcode.assist.git.") => "This git command's output in the window (with Git on). Off: git's own pager for it, as in any terminal.",
        "workbench.editor.restoreViewState" => "Reopened files come back where you were in them.",
        "workbench.tree.enableStickyScroll" => "Keep the folders of the top row in view while scrolling.",
        "explorer.autoReveal" => "Show the open file in the Explorer: its folders opened, it selected.",
        "workbench.tree.stickyScrollMaxItemCount" => "The most folder rows kept in view.",
        "git.blame.statusBarItem.enabled" => "Who changed the cursor's line, and when, in the status bar.",
        "git.blame.editorDecoration.enabled" => "Who changed the cursor's line, at its end.",
        "git.confirmSync" => "Ask before pulling and pushing with Sync.",
        _ => "",
    }
}

pub(super) fn validate(key: &str, v: &Value) -> Result<(), String> {
    if key.starts_with("indentRainbow.") {
        if let Some(a) = v.as_array() {
            for value in a {
                let s = value.as_str().ok_or("expected an array of strings")?;
                if key.ends_with("colors") && crate::theme::Rgba::parse(s).is_none() {
                    return Err(format!("invalid color: {s}"));
                }
                if key.ends_with("ignoreLinePatterns") {
                    crate::ui::decor::js_regex(s).map_err(|e| e.to_string())?;
                }
            }
        } else if key.ends_with("Color")
            && !v.as_str().is_some_and(|s| s.is_empty() || crate::theme::Rgba::parse(s).is_some())
        {
            return Err("invalid color".into());
        }
    }
    if key == "termcode.spacing/popupPadding" {
        let a = v.as_array().ok_or("expected [horizontal, vertical]")?;
        if a.len() != 2 || !a[0].as_u64().is_some_and(|n| n <= 8) || !a[1].as_u64().is_some_and(|n| n <= 4) {
            return Err("padding must be [0..8, 0..4]".into());
        }
    }
    if key == "editor.rulers" {
        for r in v.as_array().ok_or("expected an array of columns")? {
            let col = r.as_u64().or_else(|| r.get("column").and_then(Value::as_u64));
            if !col.is_some_and(|n| n > 0) {
                return Err("each ruler needs a positive column".into());
            }
            if let Some(c) = r.get("color") {
                if !c.as_str().is_some_and(|s| crate::theme::Rgba::parse(s).is_some()) {
                    return Err("invalid ruler color".into());
                }
            }
        }
    }
    Ok(())
}

/// A field's default (comfortable density).
pub(super) fn default_of(kind: Kind) -> Value {
    match kind {
        Check(b) => Value::from(b),
        Number(_, _, n) => Value::from(n),
        Choice(options) => Value::from(options[0]),
        Text(s) => Value::from(s),
        Json(s) => serde_json::from_str(s).unwrap(),
    }
}

/// What is sensible for a setting beyond its range: the values that work best, and the
/// ones that may break the layout or a feature.
fn advice(key: &str) -> &'static str {
    match key {
        "workbench.colorTheme" => "an installed VS Code theme's name; an unknown one falls back to the default",
        "workbench.density" => "compact for terminals under about 100 columns",
        "termcode.icons" => "ascii or unicode if boxes show instead of icons (no Nerd Font)",
        "termcode.colors" => "keep auto; 256 or 16 only when colours look wrong in an old terminal",
        "termcode.spacing/sidebarWidth" => "recommended 28-48 · under 20 cuts file names, over 80 crowds the editor",
        "termcode.spacing/sidebarPadding" => "recommended 1-2",
        "termcode.spacing/sectionGap" => "recommended 0-1",
        "termcode.spacing/editorPadding" => "recommended 0-2 · more takes columns from the text",
        "termcode.spacing/tabPadding" => "recommended 1-2 · 0 runs tab names together",
        "termcode.spacing/statusBarGap" => "recommended 2-4",
        "termcode.spacing/activityBarWidth" => "recommended 4-6 · under 4 its icons may be cut",
        "termcode.spacing/listItemGap" => "0 or 1 · 1 halves the rows a list shows",
        "termcode.spacing/popupPadding" => "recommended [2-4, 0-1] · more shrinks what a popup shows",
        "termcode.spacing/iconGap" => "recommended 1-2",
        "termcode.spacing/treeIndent" => "recommended 2-4 · 0 flattens the tree",
        "termcode.spacing/titleBarPadding" => "recommended 1-3",
        "termcode.spacing/buttonPadding" => "recommended 1-2 · 0 makes buttons hard to hit",
        "termcode.spacing/findWidgetPadding" => "recommended 0-1",
        "termcode.spacing/statusBarPadding" => "recommended 1-3",
        "editor.tabSize" => "recommended 2, 4 or 8 · new indents use it too",
        "editor.rulers" => "columns, as [80, 120]; [] for none · past the window's width they do not show",
        "editor.minimap.maxColumn" => "recommended 80-160 · in pixels the minimap's width limits it (up to 24 cells)",
        "editor.minimap.scale" => "recommended 2-3 · 1 is barely legible; dots elsewhere ignore it",
        "editor.minimap.size" => "proportional keeps the slider easy to grab; fill squeezes a long file into dots",
        "termcode.minimap.minEditorWidth" => "recommended 30-60 · higher hides the minimap in split editors",
        "indentRainbow.colors" => "rgba with alpha 0.05-0.15 keeps the text readable",
        "workbench.tree.stickyScrollMaxItemCount" => "recommended 1-3 · each sticky row is a row less of the list",
        "termcode.restoreSession" => "off: every start is a clean window",
        "termcode.api" => "ask is safe: you approve each program once; read-only or off if no program should drive termcode",
        "git.confirmSync" => "off: Sync pulls and pushes without asking",
        "termcode.prefix" => "a key your shell rarely needs; \"\" turns it off · not ctrl+b (herdr's) or a key termcode uses",
        "termcode.prefixKeys" => "\"\" removes a default; any F1 command name works",
        "termcode.keybindings" => "a key termcode uses gets yours instead; \"\" turns a key off",
        _ => "",
    }
}

/// The settings.json a new user starts with (and `termcode --default-config` prints):
/// this window's options in its categories, each commented out at its default, so
/// uncommenting a line is all it takes to change one.
pub fn template() -> String {
    template_with(None)
}

/// The settings file: its categories, and for each option what it does, the values it
/// takes, what works best (and what may break), then the option, commented out at its
/// default, or as `user` has it (Refresh Settings File). `user`'s options the window does
/// not know close the file.
fn template_with(user: Option<&serde_json::Map<String, Value>>) -> String {
    let mut out = String::from(
        "// termcode settings, by category. For each option: what it does, the values it takes\n\
         // (and which work best), then the option itself. A line starting with // is off and\n\
         // shows the default: remove the // and change the value; saving applies it. VS Code's\n\
         // settings.json format: comments and trailing commas are fine. A broken file is\n\
         // reported in the status bar and the last good settings stay.\n\
         // F1 Preferences: Refresh Settings File rewrites this layout, keeping your values.\n{\n",
    );
    // An object over lines, nested by 4 spaces as the file is; anything else on one.
    let json = |v: &Value| match v {
        Value::Object(m) if !m.is_empty() => serde_json::to_string_pretty(v)
            .unwrap()
            .lines()
            .map(|l| {
                let n = l.len() - l.trim_start().len();
                format!("{}{}", " ".repeat(n * 2), l.trim_start())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => serde_json::to_string(v).unwrap(),
    };
    // An option: its lines, commented out (off) or not, the value's lines indented with it.
    let option = |out: &mut String, indent: &str, key: &str, value: &Value, on: bool| {
        let mark = if on { "" } else { "// " };
        let text = format!("\"{key}\": {},", json(value));
        for l in text.lines() {
            out.push_str(&format!("    {mark}{indent}{l}\n"));
        }
    };
    let range = |f: &Field| -> String {
        let r = match f.kind {
            Check(_) => "true or false".to_string(),
            Number(lo, hi, _) => format!("{lo} to {hi}"),
            Choice(o) => o.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", "),
            Text(_) => "text".to_string(),
            Json(_) => "JSON".to_string(),
        };
        match advice(f.key) {
            "" => r,
            a => format!("{r} · {a}"),
        }
    };
    let mut known: Vec<&str> = Vec::new();
    for (c, name) in CATEGORIES.iter().enumerate() {
        out.push_str(&format!("\n    // ---- {name} ----\n"));
        if c == FONTS {
            out.push_str("    // The terminal's font and its size are set in the terminal's own config, not here:\n    // Settings › Fonts, or termcode font set.\n");
        }
        let mut group: Option<(&str, bool)> = None;
        for f in FIELDS.iter().filter(|f| f.category == c) {
            let (key, member) = f.key.split_once('/').map_or((f.key, None), |(k, m)| (k, Some(m)));
            known.push(key);
            if let Some((_, on)) = group.filter(|(g, _)| member.is_none() || *g != key) {
                out.push_str(if on { "    },\n" } else { "    // },\n" });
                group = None;
            }
            match member {
                Some(m) => {
                    let set = user.and_then(|u| u.get(key)).and_then(Value::as_object);
                    if group.is_none() {
                        out.push_str(&format!("\n    // {}: {}\n", "Spacing", "the layout's gaps, in cells (the compact density starts from smaller ones)"));
                        out.push_str(&format!("    {}\"{key}\": {{\n", if set.is_some() { "" } else { "// " }));
                        group = Some((key, set.is_some()));
                    }
                    let mine = set.and_then(|s| s.get(m));
                    out.push_str(&format!("    //     {} · {}\n", describe(f.key), range(f)));
                    option(&mut out, "    ", m, mine.unwrap_or(&default_of(f.kind)), mine.is_some());
                }
                None => {
                    out.push_str(&format!("\n    // {}\n    //   {}\n", describe(f.key), range(f)));
                    let mine = user.and_then(|u| u.get(key));
                    option(&mut out, "", key, mine.unwrap_or(&default_of(f.kind)), mine.is_some());
                }
            }
        }
        if let Some((_, on)) = group {
            out.push_str(if on { "    },\n" } else { "    // },\n" });
        }
    }
    // The user's options this window does not have, kept as they are.
    let other: Vec<(&String, &Value)> = user.map(|u| u.iter().filter(|(k, _)| !known.contains(&k.as_str())).collect()).unwrap_or_default();
    if !other.is_empty() {
        out.push_str("\n    // ---- Yours, not in the Settings window ----\n");
        for (k, v) in other {
            option(&mut out, "", k, v, true);
        }
    }
    out.push_str("}\n");
    out
}

/// Settings.json rewritten in the template's layout with the user's values (the old file
/// kept beside it as settings.json.bak, its comments in it): where it went, or why not.
pub fn refresh(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let user = if text.trim().is_empty() { serde_json::Map::new() } else { crate::settings::parse_jsonc(&text).map_err(|e| format!("fix it first: {e}"))? };
    let backup = path.with_extension("json.bak");
    if !text.is_empty() {
        std::fs::write(&backup, &text).map_err(|e| format!("{}: {e}", backup.display()))?;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, template_with(Some(&user))).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(backup)
}
