use super::*;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termcode-set-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn render_whitespace_defaults_to_boundary() {
    use crate::editor::Whitespace as W;
    let mode = |text: &str| from_maps(&parse_jsonc(text).unwrap(), None, &[]).unwrap().render_whitespace;
    assert_eq!(mode("{}"), W::Boundary);
    for (name, want) in [("none", W::None), ("boundary", W::Boundary), ("selection", W::Selection), ("trailing", W::Trailing), ("all", W::All)] {
        assert_eq!(mode(&format!(r#"{{"editor.renderWhitespace": "{name}"}}"#)), want);
    }
}

#[test]
fn word_highlight_is_on_unless_turned_off() {
    let on = |text: &str| from_maps(&parse_jsonc(text).unwrap(), None, &[]).unwrap().occurrences;
    assert!(on("{}"));
    assert!(on(r#"{"editor.occurrencesHighlight": "singleFile"}"#));
    assert!(!on(r#"{"editor.occurrencesHighlight": "off"}"#));
    assert!(!on(r#"{"editor.occurrencesHighlight": false}"#));
}

#[test]
fn matching_brackets_are_on_unless_set_to_never() {
    let on = |text: &str| from_maps(&parse_jsonc(text).unwrap(), None, &[]).unwrap().match_brackets;
    assert!(on("{}"));
    assert!(!on(r#"{"editor.matchBrackets": "never"}"#));
}

#[test]
fn auto_closing_is_on_unless_set_to_never() {
    let on = |text: &str| {
        let s = from_maps(&parse_jsonc(text).unwrap(), None, &[]).unwrap();
        (s.auto_brackets, s.auto_quotes)
    };
    assert_eq!(on("{}"), (true, true));
    assert_eq!(on(r#"{"editor.autoClosingBrackets": "never"}"#), (false, true));
    assert_eq!(on(r#"{"editor.autoClosingQuotes": "never"}"#), (true, false));
    assert_eq!(on(r#"{"editor.autoClosingBrackets": "always"}"#), (true, true));
}

#[test]
fn save_cleanup_is_on_unless_turned_off() {
    let on = |text: &str| {
        let s = from_maps(&parse_jsonc(text).unwrap(), None, &[]).unwrap();
        (s.trim_trailing, s.final_newline)
    };
    assert_eq!(on("{}"), (true, true));
    assert_eq!(on(r#"{"files.trimTrailingWhitespace": false, "files.insertFinalNewline": false}"#), (false, false));
}

#[test]
fn jsonc_settings_and_defaults() {
    let m = parse_jsonc("// c\n{ \"workbench.density\": \"compact\", /* x */ \"editor.tabSize\": 2, }\n").unwrap();
    let s = from_maps(&m, None, &[]).unwrap();
    assert!(s.compact);
    assert_eq!(s.spacing, Spacing::COMPACT);
    assert_eq!(s.tab_size, 2);
    let m = parse_jsonc(r#"{"termcode.spacing": {"listItemGap": 1, "sidebarWidth": 500, "popupPadding": [5]}}"#).unwrap();
    let sp = from_maps(&m, None, &[]).unwrap().spacing;
    assert_eq!((sp.list_gap, sp.sidebar_width, sp.popup_padding), (1, 200, (5, 1)), "clamped; unset keys keep the density's");
    assert_eq!(sp.tab_padding, Spacing::COMFORTABLE.tab_padding);
    assert!(s.guides && s.rainbow.enabled && s.icons.is_none(), "icons: auto");
    assert!(parse_jsonc("").unwrap().is_empty(), "empty file = {{}}");
    assert!(parse_jsonc("// only a comment\n").unwrap().is_empty());
    let e = parse_jsonc("{\n  \"a\": 1\n  \"b\": 2\n}").unwrap_err();
    assert!(e.contains("line 3"), "{e}");
    assert!(parse_jsonc("[1]").is_err());
    let d = tmp("missing");
    let s = load(&d.join("settings.json")).unwrap();
    assert_eq!(s.theme.json, *theme::embedded_theme(), "missing file = defaults");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn theme_id_resolves_through_an_include_chain() {
    let d = tmp("theme");
    let ext = d.join("me.themes-1.0.0");
    fs::create_dir_all(ext.join("themes")).unwrap();
    fs::write(
        ext.join("package.json"),
        r#"{"contributes":{"themes":[{"id":"My Dark","label":"%myLabel%","path":"./themes/my.json"}]}}"#,
    )
    .unwrap();
    fs::write(ext.join("package.nls.json"), r#"{"myLabel": "My Dark (label)"}"#).unwrap();
    fs::write(
        ext.join("themes/base.json"),
        "{ // base\n \"colors\": {\"editor.background\": \"#111111\", \"editor.foreground\": \"#222222\"},\n \"tokenColors\": [{\"scope\": \"comment\", \"settings\": {\"foreground\": \"#00ff00\"}}] }",
    )
    .unwrap();
    fs::write(
        ext.join("themes/my.json"),
        r##"{"name": "My", "include": "./base.json", "colors": {"editor.foreground": "#333333",},
               "tokenColors": [{"scope": "string", "settings": {"foreground": "#ff0000"}}]}"##,
    )
    .unwrap();
    for sel in ["My Dark", "My Dark (label)", "Default My Dark"] {
        let t = resolve_theme(Some(sel), std::slice::from_ref(&d)).unwrap();
        assert_eq!(t["colors"]["editor.background"], "#111111", "from the include");
        assert_eq!(t["colors"]["editor.foreground"], "#333333", "own colour wins");
        let scopes: Vec<&str> = t["tokenColors"].as_array().unwrap().iter().map(|r| r["scope"].as_str().unwrap()).collect();
        assert_eq!(scopes, ["comment", "string"], "included rules first");
    }
    assert!(resolve_theme(Some("Nope"), std::slice::from_ref(&d)).unwrap_err().contains("Nope"));
    let abs = ext.join("themes/my.json");
    assert_eq!(resolve_theme(Some(abs.to_str().unwrap()), &[]).unwrap()["name"], "My");
    assert_eq!(resolve_theme(Some(EMBEDDED_ID), &[]).unwrap(), *theme::embedded_theme());
    // An include loop is an error, not a hang.
    fs::write(d.join("loop.json"), r#"{"include": "./loop.json"}"#).unwrap();
    assert!(load_theme_file(&d.join("loop.json"), 0).unwrap_err().contains("too deep"));
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn customizations_override_colours_and_tokens() {
    let m = parse_jsonc(
        r##"{
            "workbench.colorCustomizations": {
                "statusBar.background": "#123456",
                "[Some Other Theme]": { "sideBar.background": "#000001" },
                "[Visual Studio Dark - C++]": { "activityBar.background": "#654321" },
            },
            "editor.tokenColorCustomizations": {
                "comments": "#abcdef",
                "textMateRules": [{ "scope": "keyword.control", "settings": { "foreground": "#010203" } }],
            },
        }"##,
    )
    .unwrap();
    let s = from_maps(&m, None, &[]).unwrap();
    let pal = theme::build_pal(s.theme.json["colors"].as_object().unwrap());
    use ratatui::style::Color;
    assert_eq!(pal.status_bg, Color::Rgb(0x12, 0x34, 0x56));
    assert_eq!(pal.activity_bg, Color::Rgb(0x65, 0x43, 0x21), "scoped to the active theme");
    assert_eq!(pal.sidebar_bg, Color::Rgb(0x25, 0x25, 0x26), "scoped to another theme: ignored");
    let syn = theme::build_syntax(&s.theme.json, &s.theme.extra_rules);
    let h = syntect::highlighting::Highlighter::new(&syn.theme);
    let fg = |sc: &str| {
        let c = h.style_for_stack(&[syntect::parsing::Scope::new(sc).unwrap()]).foreground;
        (c.r, c.g, c.b)
    };
    assert_eq!(fg("comment.line"), (0xAB, 0xCD, 0xEF));
    assert_eq!(fg("keyword.control"), (1, 2, 3));
    assert_eq!(fg("string"), (0xCE, 0x91, 0x78), "untouched rules stay");
    // followVSCode: VS Code's theme keys win.
    let vs = parse_jsonc(r##"{"workbench.colorCustomizations": {"statusBar.background": "#0000ff"}}"##).unwrap();
    let s = from_maps(&m, Some(&vs), &[]).unwrap();
    assert_eq!(s.theme.json["colors"]["statusBar.background"], "#0000ff");
    assert!(s.follow_vscode);
}

#[test]
fn rainbow_keys_and_bad_patterns() {
    let m = parse_jsonc(
        r#"{"indentRainbow.colors": ["rgba(1,2,3,0.5)"], "indentRainbow.tabmixColor": "",
                "indentRainbow.indicatorStyle": "light", "indentRainbow.excludedLanguages": ["c"]}"#,
    )
    .unwrap();
    let r = from_maps(&m, None, &[]).unwrap().rainbow;
    // editor.rulers: [90] by default, [] for none, numbers and objects with colours.
    assert_eq!(Settings::default().rulers, vec![(90, None)]);
    let none = parse_jsonc(r#"{"editor.rulers": []}"#).unwrap();
    assert!(from_maps(&none, None, &[]).unwrap().rulers.is_empty());
    let two = parse_jsonc(r##"{"editor.rulers": [{"column": 80, "color": "#ff0000"}, 100, "x"]}"##).unwrap();
    assert_eq!(from_maps(&two, None, &[]).unwrap().rulers, vec![(80, Some(Rgba(255, 0, 0, 255))), (100, None)]);
    assert_eq!(r.colors, vec![Rgba(1, 2, 3, 128)]);
    assert!(r.tabmix.is_none() && r.light && !r.applies("c") && r.applies("rust"));
    let bad = parse_jsonc(r#"{"indentRainbow.ignoreLinePatterns": ["/(/", "/x/"]}"#).unwrap();
    let s = from_maps(&bad, None, &[]).unwrap();
    assert_eq!(s.rainbow.ignore_lines.len(), 1, "the bad pattern is skipped, the good one kept");
    assert!(s.warnings[0].contains("skipped"), "{:?}", s.warnings);
}

#[test]
fn settings_dialog_saves_structured_values_and_keeps_jsonc_outside_them() {
    let dir = tmp("dialog-jsonc");
    let path = dir.join("settings.json");
    let text = "// leading 中\n{\n  \"editor.tabSize\": 2,\n  \"editor.tabSize\": /* before */ 4 /* after */,\n  \"workbench.colorCustomizations\": {\"old\": [1, {\"text\": \"} // ,\"}]},\n  \"custom.key\": \"keep 中文\",\n  \"termcode.spacing\": { /* spacing */ \"sidebarWidth\": 36, /* width */ \"iconGap\": 3 /* gap */ },\n}\n";
    fs::write(&path, text).unwrap();
    let changes = serde_json::json!({
        "editor.tabSize": 6,
        "termcode.spacing": {"sidebarWidth": 42, "iconGap": 3},
        "workbench.colorCustomizations": {"editor.background": "#123456"},
        "editor.rulers": [80, {"column": 100, "color": "#555555"}],
    }).as_object().unwrap().clone();
    let saved = write_changes(&path, Some(text), &changes).unwrap();
    assert!(saved.contains("// leading 中") && saved.contains("/* before */ 6 /* after */"));
    assert!(saved.contains("\"custom.key\": \"keep 中文\""));
    assert!(saved.contains("/* spacing */") && saved.contains("/* width */") && saved.contains("/* gap */"));
    let s = load(&path).unwrap();
    assert_eq!(s.tab_size, 6);
    assert_eq!(s.rulers.len(), 2);
    assert_eq!(s.theme.json["colors"]["editor.background"], "#123456");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn settings_dialog_creates_missing_config_and_preserves_crlf_on_insert() {
    let dir = tmp("dialog-new-crlf");
    let path = dir.join("nested/settings.json");
    let changes = serde_json::json!({"editor.tabSize": 7}).as_object().unwrap().clone();
    write_changes(&path, None, &changes).unwrap();
    assert_eq!(load(&path).unwrap().tab_size, 7);
    let text = "{\r\n  // keep\r\n  \"custom.key\": true,\r\n}\r\n";
    fs::write(&path, text).unwrap();
    let saved = write_changes(&path, Some(text), &changes).unwrap();
    assert!(saved.contains("  // keep\r\n  \"custom.key\": true,\r\n"));
    assert_eq!(load(&path).unwrap().tab_size, 7);
    assert!(!saved.replace("\r\n", "").contains('\n'), "inserted lines must match CRLF");
    fs::remove_dir_all(dir).unwrap();
}

