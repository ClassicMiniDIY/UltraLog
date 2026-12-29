//! Two gates on the text the GUI shows (4.2.0, plan item C6).
//!
//! 1. No English string literal in a call that draws text (`label("…")`, `button("…")`,
//!    `RichText::new("…")`, ...) in `src/ui/`. GUI text comes from `i18n/en.yaml` through `t!`.
//! 2. No emoji or pictograph in `src/` or `i18n/`. Icons are Phosphor (`components::icon`).
//!
//! Both read the source files at test time. The scan is plain text: comments are blanked,
//! string literals are found by their quotes, and a call is its name, `(` and the text up to
//! the matching `)`. A literal counts when it is an argument of the call, or the format
//! string of a `format!` that is an argument of the call.
//!
//! What the text gate does not see: text that reaches a call through a variable or a
//! `Result` (`Err("…")`), and text made outside `src/ui/` and `src/app.rs` (analyzer names,
//! channel role and reject reason labels, load errors). Those are listed in the Language
//! Contract in CLAUDE.md.

use std::fs;
use std::path::{Path, PathBuf};

/// Calls whose string arguments are drawn on screen. A name ending in `::new` or with a
/// path is matched as written; the others match a method or function of that name.
const TEXT_CALLS: &[&str] = &[
    "label",
    "heading",
    "strong",
    "weak",
    "small",
    "monospace",
    "button",
    "small_button",
    "button_sm",
    "icon_button",
    "confirm_button",
    "menu_button",
    "menu_item",
    "link",
    "hyperlink_to",
    "checkbox",
    "radio",
    "radio_value",
    "selectable_label",
    "selectable_value",
    "toggle_value",
    "on_hover_text",
    "on_disabled_hover_text",
    "hint_text",
    "notice",
    "notice_inline",
    "disabled_reason",
    "with_keys",
    "add_filter",
    "show_toast",
    "show_toast_success",
    "show_toast_warning",
    "show_toast_error",
    "toast_with_undo",
    "RichText::new",
    "Label::new",
    "Button::new",
    "CollapsingHeader::new",
    "Window::new",
    "components::window",
    "painter().text",
    "painter.text",
];

/// Literals that are allowed in a text call: (file under `src/ui/`, exact literals as
/// written in the source, why).
const ALLOWED_TEXT: &[(&str, &[&str], &str)] = &[
    (
        "settings_panel.rs",
        &[
            "kPa", "psi", "bar", "km/h", "mph", "km", "mi", "L/100km", "mpg", "km/L", "gal",
            "cc/min", "lb/hr", "AFR",
        ],
        "unit symbols, the same in every language",
    ),
    (
        "spectrum.rs",
        &[
            "  {} Hz \u{00B7} {} s",
            "{} Hz \u{00B7} {} s \u{00B7} {amp} {unit}",
        ],
        "Hz and s are unit symbols",
    ),
    (
        "widgets/track_map.rs",
        &["Esri World Imagery", "OpenStreetMap"],
        "names of the map tile providers",
    ),
    ("export.rs", &["CSV"], "the name of the file format"),
    ("pulls.rs", &["CSV"], "the name of the file format"),
    (
        "table_generator.rs",
        &["CSV"],
        "the name of the file format",
    ),
];

/// Characters in the emoji ranges that may stay: (file from the crate root, character, why).
const ALLOWED_SYMBOLS: &[(&str, char, &str)] = &[(
    "src/ui/fonts.rs",
    '\u{2713}',
    "the check mark in the list of glyphs the bundled fonts must hold; it is not drawn as text",
)];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn files_under(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_under(&path, extension, out);
        } else if path.extension().is_some_and(|x| x == extension) {
            out.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// A string literal: where its opening quote is in the source, and its text as written.
struct Literal {
    start: usize,
    text: String,
}

/// The source with comments and the inside of every literal blanked (same length, so
/// offsets and lines hold), and the string literals that were found.
fn mask(source: &str) -> (Vec<u8>, Vec<Literal>) {
    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut literals = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    masked[i] = b' ';
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = source[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + 2 + n + 2);
                for b in &mut masked[i..end] {
                    if *b != b'\n' {
                        *b = b' ';
                    }
                }
                i = end;
            }
            // A raw string: r"…" or r#"…"#
            b'r' if matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                && (i == 0 || !is_ident(bytes[i - 1])) =>
            {
                let hashes = bytes[i + 1..].iter().take_while(|&&b| b == b'#').count();
                let open = i + 1 + hashes;
                if bytes.get(open) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let close = format!("\"{}", "#".repeat(hashes));
                let end = source[open + 1..]
                    .find(&close)
                    .map_or(bytes.len(), |n| open + 1 + n);
                literals.push(Literal {
                    start: open,
                    text: source[open + 1..end].to_string(),
                });
                blank(&mut masked, open + 1, end);
                i = (end + close.len()).min(bytes.len());
            }
            b'"' => {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let end = end.min(bytes.len());
                literals.push(Literal {
                    start: i,
                    text: source[i + 1..end].to_string(),
                });
                blank(&mut masked, i + 1, end);
                i = end + 1;
            }
            // A char literal ('"', '\'', '(') must not open a string or a bracket.
            // A lifetime ('a) has no closing quote two or three bytes on.
            b'\'' => {
                let end = if bytes.get(i + 1) == Some(&b'\\') {
                    source[i + 2..].find('\'').map(|n| i + 2 + n)
                } else {
                    source[i + 1..]
                        .char_indices()
                        .nth(1)
                        .filter(|&(_, c)| c == '\'')
                        .map(|(n, _)| i + 1 + n)
                };
                match end {
                    Some(end) => {
                        blank(&mut masked, i + 1, end);
                        i = end + 1;
                    }
                    None => i += 1,
                }
            }
            _ => i += 1,
        }
    }
    (masked, literals)
}

fn blank(masked: &mut [u8], from: usize, to: usize) {
    for b in &mut masked[from..to] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The literals a text call draws: (offset, text) for each call of `TEXT_CALLS`.
fn drawn_literals(source: &str) -> Vec<(usize, String)> {
    let (masked, literals) = mask(source);
    let code = String::from_utf8_lossy(&masked).into_owned();
    let mut found = Vec::new();
    for name in TEXT_CALLS {
        let call = format!("{name}(");
        let mut from = 0;
        while let Some(n) = code[from..].find(&call) {
            let at = from + n;
            from = at + call.len();
            // `label(` must not match `my_label(` or `selectable_label(`.
            if at > 0 && is_ident(masked[at - 1]) {
                continue;
            }
            let open = from - 1;
            // Openers of the brackets that are open, the call's own first.
            let mut stack = vec![open];
            let mut i = open + 1;
            while i < masked.len() && !stack.is_empty() {
                match masked[i] {
                    b'(' | b'[' | b'{' => stack.push(i),
                    b')' | b']' | b'}' => {
                        stack.pop();
                    }
                    b'"' => {
                        if let Some(literal) = literals.iter().find(|l| l.start == i) {
                            // A block is transparent: `label(if x { "A" } else { "B" })`
                            // draws both literals.
                            let calls: Vec<usize> = stack
                                .iter()
                                .copied()
                                .filter(|&o| masked[o] != b'{')
                                .collect();
                            let direct = calls.len() == 1;
                            let in_format = calls.len() == 2
                                && code[..calls[1]].trim_end().ends_with("format!");
                            if direct || in_format {
                                found.push((i, literal.text.clone()));
                            }
                            // Go past the closing quote (the inside is blank).
                            i += 1;
                            while i < masked.len() && masked[i] != b'"' {
                                i += 1;
                            }
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// True for text a translator would have to translate: a run of two ASCII letters outside
/// a format placeholder (`{name:.2}`) and an escape (`\n`, `\u{00D7}`).
fn has_words(literal: &str) -> bool {
    let mut plain = String::new();
    let mut chars = literal.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if chars.next() == Some('u') && chars.peek() == Some(&'{') {
                    for c in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                    }
                }
                plain.push(' ');
            }
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
            }
            '{' => {
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
                plain.push(' ');
            }
            c => plain.push(c),
        }
    }
    plain
        .as_bytes()
        .windows(2)
        .any(|pair| pair[0].is_ascii_alphabetic() && pair[1].is_ascii_alphabetic())
}

/// The part of a file before its test module.
fn without_tests(source: &str) -> &str {
    // The module, not the first `#[cfg(test)]`: one on a helper function would hide the
    // rest of the file
    source
        .find("#[cfg(test)]\nmod ")
        .map_or(source, |cut| &source[..cut])
}

fn line_of(source: &str, offset: usize) -> usize {
    source[..offset].matches('\n').count() + 1
}

fn is_pictograph(c: char) -> bool {
    matches!(
        c,
        '\u{1F300}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}'
    )
}

#[test]
fn gui_text_comes_from_the_locale_files() {
    let ui = root().join("src").join("ui");
    let mut files = Vec::new();
    files_under(&ui, "rs", &mut files);
    assert!(files.len() > 40, "src/ui was not found");
    // The app's own toasts and file dialogs
    files.push(root().join("src").join("app.rs"));
    let mut failures = Vec::new();
    for path in files {
        let name = relative(&path);
        // This file names the calls it looks for.
        if name.ends_with("ui/i18n_gate.rs") {
            continue;
        }
        let source = fs::read_to_string(&path).expect("source file");
        let source = without_tests(&source);
        for (offset, literal) in drawn_literals(source) {
            let short = name.trim_start_matches("src/ui/");
            let allowed = ALLOWED_TEXT
                .iter()
                .any(|(file, texts, _)| *file == short && texts.contains(&literal.as_str()));
            if has_words(&literal) && !allowed {
                failures.push(format!("{name}:{}: \"{literal}\"", line_of(source, offset)));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} string(s) are written in the code. Put the text in i18n/en.yaml and use t!(\"key\"), \
         or add the literal to ALLOWED_TEXT in src/ui/i18n_gate.rs with the reason:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn no_emoji_in_the_source_or_the_locale_files() {
    let mut files = Vec::new();
    files_under(&root().join("src"), "rs", &mut files);
    files_under(&root().join("i18n"), "yaml", &mut files);
    let mut failures = Vec::new();
    for path in files {
        let name = relative(&path);
        let source = fs::read_to_string(&path).expect("source file");
        for (number, line) in source.lines().enumerate() {
            for c in line.chars().filter(|&c| is_pictograph(c)) {
                let allowed = ALLOWED_SYMBOLS
                    .iter()
                    .any(|(file, symbol, _)| *file == name && *symbol == c);
                if !allowed {
                    failures.push(format!("{name}:{}: U+{:04X}", number + 1, c as u32));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} emoji or pictograph character(s). Use a Phosphor icon (components::icon) in the \
         code and plain text in i18n/*.yaml:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn the_scan_finds_a_literal_and_passes_a_key() {
    let source = r#"
        fn draw(ui: &mut Ui) {
            ui.label("Plain text"); // ui.label("In a comment")
            ui.label(t!("some.key"));
            ui.label(egui::RichText::new(format!("{} hits", n)));
            ui.checkbox(&mut on, "Tick me");
            ui.label(format!("{} {}", icon::X, t!("some.key")));
            my_label("Not a text call");
            ui.label(name_of("Nested call"));
            let quote = '"';
            ui.button("ms");
        }
    "#;
    let found: Vec<String> = drawn_literals(source)
        .into_iter()
        .map(|(_, text)| text)
        .filter(|text| has_words(text))
        .collect();
    assert_eq!(found, ["Plain text", "{} hits", "Tick me", "ms"]);
    assert!(!has_words("{} {}"));
    assert!(!has_words(r"{speed}\u{00D7}") && !has_words(r"{text}\n{}"));
    assert!(has_words("{name} is on") && has_words("{{ok}}"));
    assert!(is_pictograph('\u{1F4CA}') && is_pictograph('\u{2699}'));
    assert!(!is_pictograph('\u{0192}') && !is_pictograph('\u{2192}'));
}
