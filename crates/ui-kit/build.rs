//! `docs/design/tokens.json` から Rust のトークン(定数)を生成する。
//!
//! 手で写さないために、ビルドのたびに JSON を読み、`$OUT_DIR/tokens.rs` を書く。
//! JSON の `rust` 欄(例 `color::BACKGROUND_APP`)がそのまま定数のパスになる。

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::Value;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let path = manifest.join("../../docs/design/tokens.json");
    println!("cargo:rerun-if-changed={}", path.display());

    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("tokens.json を読めない ({}): {e}", path.display()));
    let json: Value = serde_json::from_str(&src).expect("tokens.json が JSON として読めない");

    let mut out = String::new();
    out.push_str("// 自動生成(crates/ui-kit/build.rs)。編集しない。元は docs/design/tokens.json\n");

    // palette / color: iced::Color
    for group in ["palette", "color"] {
        let entries = collect(&json[group], group);
        let mut body = String::new();
        for (name, v, note) in entries {
            let hex = v["value"].as_str().unwrap_or_else(|| panic!("{group}.{name}: value が文字列でない"));
            let (r, g, b, a) = parse_hex(hex);
            doc(&mut body, &name, &note);
            writeln!(
                body,
                "    pub const {}: Color = Color::from_rgba8({r}, {g}, {b}, {a:?});",
                const_name(&v, group, &name)
            )
            .unwrap();
        }
        module(&mut out, group, "use iced::Color;\n", &body);
    }

    // dim / comp: f32
    let mut dims = String::new();
    for (name, v, note) in collect(&json["dim"], "dim") {
        doc(&mut dims, &name, &note);
        writeln!(dims, "    pub const {}: f32 = {:?};", const_name(&v, "dim", &name), num(&v)).unwrap();
    }
    module(&mut out, "dim", "", &dims);

    let mut comp = String::new();
    for (name, v, note) in collect(&json["component"], "comp") {
        doc(&mut comp, &name, &note);
        writeln!(comp, "    pub const {}: f32 = {:?};", const_name(&v, "comp", &name), num(&v)).unwrap();
    }
    module(&mut out, "comp", "", &comp);

    // motion: u64 ミリ秒
    let mut motion = String::new();
    for (name, v, note) in collect(&json["motion"], "motion") {
        doc(&mut motion, &name, &note);
        writeln!(
            motion,
            "    pub const {}: u64 = {};",
            const_name(&v, "motion", &name),
            num(&v) as u64
        )
        .unwrap();
    }
    module(&mut out, "motion", "", &motion);

    // font: ファミリー名
    let mut font = String::new();
    for (name, v, note) in collect(&json["font"], "font") {
        doc(&mut font, &name, &note);
        writeln!(
            font,
            "    pub const {}: &str = {:?};",
            const_name(&v, "font", &name),
            v["value"].as_str().unwrap()
        )
        .unwrap();
    }
    module(&mut out, "font", "", &font);

    // text: 文字スタイル
    let mut text = String::new();
    for t in json["text"].as_array().expect("text が配列でない") {
        let name = t["name"].as_str().unwrap();
        let ident = upper(name.trim_start_matches("vj/"));
        let family = t["family"].as_str().unwrap();
        let weight = match t["weight"].as_str().unwrap() {
            "Regular" => "Normal",
            "Medium" => "Medium",
            "Bold" => "Bold",
            "SemiBold" => "Semibold",
            other => panic!("text {name}: 未対応の weight {other}"),
        };
        writeln!(text, "    /// `{name}`").unwrap();
        writeln!(
            text,
            "    pub const {ident}: TextStyle = TextStyle {{ font: Font {{ family: Family::Name({family:?}), weight: Weight::{weight}, stretch: Stretch::Normal, style: Style::Normal }}, size: {:?}, line_height: {:?} }};",
            t["size"].as_f64().unwrap() as f32,
            t["lineHeight"].as_f64().unwrap() as f32,
        )
        .unwrap();
    }
    module(
        &mut out,
        "text",
        "use iced::font::{Family, Stretch, Style, Weight};\n    use iced::Font;\n    use crate::typography::TextStyle;\n",
        &text,
    );

    // effect: iced::Shadow
    let mut effect = String::new();
    for e in json["effect"].as_array().expect("effect が配列でない") {
        let name = e["name"].as_str().unwrap();
        let ident = upper(name.trim_start_matches("vj/"));
        let s = &e["shadow"];
        let (r, g, b, a) = parse_hex(s["color"].as_str().unwrap());
        let off = s["offset"].as_array().unwrap();
        writeln!(effect, "    /// `{name}`").unwrap();
        writeln!(
            effect,
            "    pub const {ident}: Shadow = Shadow {{ color: Color::from_rgba8({r}, {g}, {b}, {a:?}), offset: Vector::new({:?}, {:?}), blur_radius: {:?} }};",
            off[0].as_f64().unwrap() as f32,
            off[1].as_f64().unwrap() as f32,
            s["blur"].as_f64().unwrap() as f32,
        )
        .unwrap();
    }
    module(&mut out, "effect", "use iced::{Color, Shadow, Vector};\n", &effect);

    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("tokens.rs");
    std::fs::write(dest, out).unwrap();
}

fn collect(v: &Value, group: &str) -> Vec<(String, Value, Option<String>)> {
    let obj = v.as_object().unwrap_or_else(|| panic!("tokens.json に {group} がない"));
    obj.iter()
        .filter(|(k, _)| !k.starts_with('$'))
        .map(|(k, v)| (k.clone(), v.clone(), v["note"].as_str().map(str::to_owned)))
        .collect()
}

fn const_name(v: &Value, module: &str, name: &str) -> String {
    match v["rust"].as_str() {
        Some(path) => {
            let (m, c) = path
                .split_once("::")
                .unwrap_or_else(|| panic!("{name}: rust 欄が `mod::NAME` の形でない"));
            assert_eq!(m, module, "{name}: rust 欄のモジュールが {module} でない");
            c.to_owned()
        }
        None => upper(name),
    }
}

fn upper(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect()
}

fn num(v: &Value) -> f32 {
    v["value"].as_f64().unwrap_or_else(|| panic!("数値でない: {v}")) as f32
}

fn parse_hex(hex: &str) -> (u8, u8, u8, f32) {
    let h = hex.trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap();
    let a = if h.len() == 8 { byte(6) as f32 / 255.0 } else { 1.0 };
    (byte(0), byte(2), byte(4), a)
}

fn doc(out: &mut String, name: &str, note: &Option<String>) {
    match note {
        Some(n) => writeln!(out, "    /// `{name}` — {n}").unwrap(),
        None => writeln!(out, "    /// `{name}`").unwrap(),
    }
}

fn module(out: &mut String, name: &str, uses: &str, body: &str) {
    writeln!(out, "pub mod {name} {{\n    #![allow(missing_docs)]\n    {uses}\n{body}}}\n").unwrap();
}
