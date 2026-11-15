//! フォント。Noto Sans JP(UI)と JetBrains Mono(数値)。どちらも SIL OFL 1.1。
//! ファイルとライセンス文は `assets/fonts/` にある。可変フォント(wght 軸)を1ファイルずつ埋め込む。

use iced::font::{Family, Stretch, Style, Weight};
use iced::Font;

pub use crate::tokens::font::*;

/// Noto Sans JP の可変フォント(Google Fonts 配布)
pub const NOTO_SANS_JP_BYTES: &[u8] =
    include_bytes!("../assets/fonts/NotoSansJP-VariableFont_wght.ttf");
/// JetBrains Mono の可変フォント(Google Fonts 配布)
pub const JETBRAINS_MONO_BYTES: &[u8] =
    include_bytes!("../assets/fonts/JetBrainsMono-VariableFont_wght.ttf");

/// UI 用の既定フォント(Regular)
pub const UI: Font = Font {
    family: Family::Name(FONT_FAMILY_UI),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: Style::Normal,
};

/// 数値用の等幅フォント(Regular)
pub const MONO: Font = Font {
    family: Family::Name(FONT_FAMILY_MONO),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: Style::Normal,
};

/// 太さだけ変える。
pub const fn weight(font: Font, weight: Weight) -> Font {
    Font { weight, ..font }
}
