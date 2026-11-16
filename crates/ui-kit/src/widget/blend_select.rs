//! Blend Select(ブレンドモードの選択)。Figma 2017:262。iced の pick_list の style を上書きする。
//! 項目は Figma の提案(Normal / Add / Screen / Multiply / Overlay / Lighten)。仕様は未決。

use iced::widget::{overlay::menu, pick_list};
use iced::{Background, Element, Pixels};

use super::{outline, px};
use crate::{color, comp, dim, effect, text};

/// ブレンドモード(Figma の提案。仕様未決)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Normal,
    Add,
    Screen,
    Multiply,
    Overlay,
    Lighten,
}

impl BlendMode {
    /// すべて(表示順)
    pub const ALL: [BlendMode; 6] =
        [Self::Normal, Self::Add, Self::Screen, Self::Multiply, Self::Overlay, Self::Lighten];

    /// 制御プロトコルなどで使う小文字の名前(`normal` / `add` …)
    pub fn id(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Add => "add",
            Self::Screen => "screen",
            Self::Multiply => "multiply",
            Self::Overlay => "overlay",
            Self::Lighten => "lighten",
        }
    }

    /// [`BlendMode::id`] の逆。知らない名前は `None`
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }
}

impl std::fmt::Display for BlendMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

/// ブレンドモードの選択(幅 112、高さ 24)
pub fn blend_select<'a, Message: Clone + 'a>(
    selected: BlendMode,
    on_select: impl Fn(BlendMode) -> Message + 'a,
) -> Element<'a, Message> {
    blend_select_of(&BlendMode::ALL, selected, on_select)
}

/// 項目を絞った版(エンジンが対応しているものだけ出すとき)
pub fn blend_select_of<'a, Message: Clone + 'a>(
    options: &[BlendMode],
    selected: BlendMode,
    on_select: impl Fn(BlendMode) -> Message + 'a,
) -> Element<'a, Message> {
    pick_list(options.to_vec(), Some(selected), on_select)
        .width(px(comp::BLEND_SELECT_WIDTH))
        .padding([(dim::SIZE_CONTROL_SM - text::LABEL.line_height) / 2.0 - dim::BORDER_WIDTH, dim::SPACING_8])
        .font(text::LABEL.font)
        .text_size(Pixels(text::LABEL.size))
        .text_line_height(iced::widget::text::LineHeight::Absolute(Pixels(text::LABEL.line_height)))
        .style(|_theme, status| {
            let line = match status {
                pick_list::Status::Opened { .. } => color::BORDER_FOCUS,
                pick_list::Status::Hovered => color::BORDER_EMPHASIZED,
                pick_list::Status::Active => color::BORDER_DEFAULT,
            };
            pick_list::Style {
                text_color: color::TEXT_PRIMARY,
                placeholder_color: color::TEXT_TERTIARY,
                handle_color: color::TEXT_SECONDARY,
                background: Background::Color(color::BACKGROUND_SURFACE),
                border: outline(line, dim::BORDER_WIDTH, dim::RADIUS_ELEMENT),
            }
        })
        .menu_style(|_theme| menu::Style {
            background: Background::Color(color::BACKGROUND_OVERLAY),
            border: outline(color::BORDER_DEFAULT, dim::BORDER_WIDTH, dim::RADIUS_ELEMENT),
            text_color: color::TEXT_SECONDARY,
            selected_text_color: color::TEXT_PRIMARY,
            selected_background: Background::Color(color::ACCENT_MUTED),
            shadow: effect::ELEVATION_OVERLAY,
        })
        .into()
}
