//! iced のテーマ。色はすべて `color::*` から取る。
//!
//! ui-kit のウィジェットは自分の style 関数でトークンを直接使うので、ここのパレットは
//! iced の標準ウィジェット(scrollable など)をそのまま使ったときの見た目を合わせるためのもの。

use iced::theme::{Palette, Style};
use iced::Theme;

use crate::color;

/// テーマの名前
pub const NAME: &str = "ui-kit dark";

/// iced のパレット(セマンティック色から作る)
pub const PALETTE: Palette = Palette {
    background: color::BACKGROUND_APP,
    text: color::TEXT_PRIMARY,
    primary: color::ACCENT_DEFAULT,
    success: color::SUCCESS_DEFAULT,
    warning: color::WARNING_DEFAULT,
    danger: color::DANGER_DEFAULT,
};

/// アプリのテーマ。`application(..).theme(|_| ui_kit::theme())` のように渡す。
pub fn theme() -> Theme {
    Theme::custom(NAME, PALETTE)
}

/// ウィンドウの背景と既定の文字色。`application(..).style(|_, theme| ui_kit::theme::base_style(theme))`
pub fn base_style(_theme: &Theme) -> Style {
    Style {
        background_color: color::BACKGROUND_APP,
        text_color: color::TEXT_PRIMARY,
    }
}
