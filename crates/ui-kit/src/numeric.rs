//! 数値の表示。等幅数字(JetBrains Mono)で、桁が変わっても横に揺れないようにする。
//!
//! 表示は `text::MONO_*` の文字スタイルで出す([`crate::widget::number`])。
//! ここでは文字列の形(符号・桁数・幅)をそろえる。

/// 符号つき(`+3.0` / `−3.0`)。マイナスは U+2212。0 は `+` をつける。
pub fn signed(value: f64, decimals: usize) -> String {
    let abs = format!("{:.*}", decimals, value.abs());
    let negative = value < 0.0 && abs.chars().any(|c| c.is_ascii_digit() && c != '0');
    format!("{}{}", if negative { '\u{2212}' } else { '+' }, abs)
}

/// 符号なし。小数点以下の桁を固定する。
pub fn fixed(value: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, value);
    s.replace('-', "\u{2212}")
}

/// 右揃えで `width` 文字にそろえる(等幅フォント前提)。
pub fn pad(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n >= width {
        s.to_owned()
    } else {
        format!("{}{}", " ".repeat(width - n), s)
    }
}

/// 単位つき(`+42 ms`)。
pub fn with_unit(value: &str, unit: &str) -> String {
    format!("{value}\u{00a0}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs() {
        assert_eq!(signed(3.0, 1), "+3.0");
        assert_eq!(signed(-3.0, 1), "\u{2212}3.0");
        assert_eq!(signed(-0.01, 1), "+0.0");
        assert_eq!(pad("1.0", 5), "  1.0");
    }
}

/// dB の表示用:0 以上は `+0.0`、負は `−12`(Figma の見本に合わせる)。
pub fn signed_or_plain(db: f32) -> String {
    if db >= 0.0 {
        signed(db as f64, 1)
    } else {
        signed(db as f64, 0)
    }
}
