//! 直書きの検査:ウィジェットのコードに色・寸法・時間の値を直接書いていないことを確かめる。
//!
//! 対象は `src/` の手書きのコード(生成されたトークンと `widget/interaction.rs` を除く)。
//! - 色:`Color::from_rgb*` / `Color { .. }` / `#RRGGBB` は禁止(`Color::TRANSPARENT` は可)
//! - 数値:0・1・2 以外の数値リテラルは禁止(半分にする・1 足すなどの計算は可)
//!   `Duration::from_millis(定数)` などもトークン経由にする
//! どうしても要る場合は、その行に `// literal-ok: 理由` と書く。

use std::path::{Path, PathBuf};

const EXCLUDED: &[&str] = &["interaction.rs"];
const ALLOWED_NUMBERS: &[&str] = &["0", "1", "2", "0.0", "1.0", "2.0"];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs")
            && !EXCLUDED.contains(&p.file_name().unwrap().to_str().unwrap())
        {
            out.push(p);
        }
    }
}

/// コメントと文字列リテラルを取り除く(1行ずつ。`//` 以降と "..." の中身)
fn strip(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    let mut in_str = false;
    while let Some(c) = chars.next() {
        if in_str {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_str = false;
                out.push('"');
            }
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push('"');
            continue;
        }
        // 文字リテラル('x' / '\u{2212}')。ライフタイム('a)は残す
        if c == '\'' {
            let rest: String = chars.clone().collect();
            if let Some(end) = rest.find('\'') {
                let inner = &rest[..end];
                if inner.starts_with('\\') || inner.chars().count() == 1 {
                    for _ in 0..=end {
                        chars.next();
                    }
                    out.push_str("' '");
                    continue;
                }
            }
        }
        if c == '/' && chars.peek() == Some(&'/') {
            break;
        }
        out.push(c);
    }
    out
}

fn numbers(code: &str) -> Vec<String> {
    let b: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let prev_ident = i > 0 && (b[i - 1].is_alphanumeric() || b[i - 1] == '_');
        if c.is_ascii_digit() && !prev_ident {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.' || b[i] == '_') {
                // `0..=1` の範囲は数値に含めない
                if b[i] == '.' && i + 1 < b.len() && b[i + 1] == '.' {
                    break;
                }
                i += 1;
            }
            // 型の接尾辞(1f32 など)
            while i < b.len() && b[i].is_alphanumeric() {
                i += 1;
            }
            let lit: String = b[start..i].iter().collect();
            let num = lit.trim_end_matches(|c: char| c.is_alphabetic() || c.is_ascii_digit() && false);
            let num = num.split(|c: char| c.is_alphabetic()).next().unwrap_or("").trim_end_matches('.');
            found.push(num.to_owned());
        } else {
            i += 1;
        }
    }
    found
}

#[test]
fn widget_code_has_no_hardcoded_values() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    assert!(!files.is_empty());

    let mut errors = Vec::new();
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        for (n, raw) in src.lines().enumerate() {
            if raw.trim_start().starts_with("#[cfg(test)]") {
                break; // テストのコードは対象外
            }
            if raw.contains("literal-ok:") || raw.trim_start().starts_with("//") {
                continue;
            }
            // 色は文字列の中の #RRGGBB も見る
            let hex = raw.match_indices('#').any(|(i, _)| {
                let rest = &raw[i + 1..];
                rest.len() >= 6 && rest[..6].chars().all(|c| c.is_ascii_hexdigit())
            });
            let code = strip(raw);
            let rel = f.strip_prefix(&root).unwrap().display();
            let struct_literal = code.replace("-> Color {", "").contains("Color {") || code.contains("Color{");
            if hex || code.contains("from_rgb") || struct_literal {
                errors.push(format!("{rel}:{}: 色の直書き: {}", n + 1, raw.trim()));
            }
            // 配列の長さ `[T; N]` は数値の直書きとみなさない
            let code = match code.find("; ") {
                Some(i) if code[i..].trim_start_matches("; ").chars().take_while(|c| c.is_ascii_digit()).count() > 0
                    && code[i..].contains(']') =>
                {
                    let tail = &code[i + 2..];
                    let digits = tail.chars().take_while(|c| c.is_ascii_digit()).count();
                    format!("{}{}", &code[..i], &tail[digits..])
                }
                _ => code,
            };
            for lit in numbers(&code) {
                if !ALLOWED_NUMBERS.contains(&lit.as_str()) {
                    errors.push(format!("{rel}:{}: 数値の直書き `{lit}`: {}", n + 1, raw.trim()));
                }
            }
        }
    }
    assert!(errors.is_empty(), "トークンを使わずに値を書いている箇所:\n{}", errors.join("\n"));
}

#[test]
fn checker_catches_literals() {
    assert_eq!(numbers(".width(Length::Fixed(12.0))"), vec!["12.0"]);
    assert_eq!(numbers("0.0..=1.0"), vec!["0.0", "1.0"]);
    assert!(numbers("dim::SPACING_12 + comp::KNOB_SIZE").is_empty());
    assert_eq!(strip(r#"let s = "12 px"; // 34"#), r#"let s = ""; "#);
}
