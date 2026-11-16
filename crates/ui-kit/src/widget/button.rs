//! Button(Primary / Secondary / Ghost / Danger)。Figma 2005:44

use iced::widget::{button as iced_button, row, text::IntoFragment, Button};
use iced::{Alignment, Background, Color, Length, Theme};

use super::{outline, px, rounded};
use crate::icon::{self, Icon};
use crate::{color, dim, text};

/// ボタンの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// 主操作(1画面に1つ)
    Primary,
    /// 通常操作
    Secondary,
    /// ツールバー・パネル内の控えめな操作
    Ghost,
    /// 停止・ブラックアウト・削除
    Danger,
}

/// ボタン(高さ size/control-md)。`.on_press(msg)` をつけて使う。
pub fn button<'a, Message: 'a>(label: impl IntoFragment<'a>, variant: Variant) -> Button<'a, Message> {
    // iced のボタンは中身を上詰めで置くので、中身をボタンの高さいっぱいにして縦の中央にそろえる
    iced_button(text::LABEL.text(label).height(Length::Fill).align_y(Alignment::Center))
        .height(px(dim::SIZE_CONTROL_MD))
        .padding([0.0, dim::SPACING_12])
        .style(button_style(variant, false))
}

/// アイコンつきのボタン
pub fn icon_button<'a, Message: 'a>(
    icon: Icon,
    label: impl IntoFragment<'a>,
    variant: Variant,
) -> Button<'a, Message> {
    let fg = idle_text(variant);
    iced_button(
        row![icon::view(icon, dim::SIZE_ICON_MD, fg), text::LABEL.text(label)]
            .spacing(dim::SPACING_6)
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .height(px(dim::SIZE_CONTROL_MD))
    .padding([0.0, dim::SPACING_12])
    .style(button_style(variant, false))
}

fn idle_text(variant: Variant) -> Color {
    match variant {
        Variant::Primary => color::TEXT_ON_ACCENT,
        Variant::Secondary => color::TEXT_PRIMARY,
        Variant::Ghost => color::TEXT_SECONDARY,
        Variant::Danger => color::DANGER_DEFAULT,
    }
}

/// ボタンの style 関数。`focused` はキーボードフォーカス(border/focus 2px)。
pub fn button_style(
    variant: Variant,
    focused: bool,
) -> impl Fn(&Theme, iced_button::Status) -> iced_button::Style {
    move |_theme, status| {
        use iced_button::Status::*;
        let r = dim::RADIUS_ELEMENT;
        let none = rounded(r);
        let line = |c: Color| outline(c, dim::BORDER_WIDTH, r);
        let (bg, fg, border): (Option<Color>, Color, _) = match (variant, status) {
            (_, Disabled) => match variant {
                Variant::Primary => (Some(color::BACKGROUND_MUTED), color::TEXT_DISABLED, none),
                Variant::Ghost => (None, color::TEXT_DISABLED, none),
                _ => (Some(color::BACKGROUND_SURFACE), color::TEXT_DISABLED, line(color::BORDER_SUBTLE)),
            },
            (Variant::Primary, Active) => (Some(color::ACCENT_DEFAULT), color::TEXT_ON_ACCENT, none),
            (Variant::Primary, Hovered) => (Some(color::ACCENT_HOVER), color::TEXT_ON_ACCENT, none),
            (Variant::Primary, Pressed) => (Some(color::ACCENT_PRESSED), color::TEXT_ON_ACCENT, none),
            (Variant::Secondary, Active) => (Some(color::BACKGROUND_RAISED), color::TEXT_PRIMARY, line(color::BORDER_DEFAULT)),
            (Variant::Secondary, Hovered) => (Some(color::BACKGROUND_OVERLAY), color::TEXT_PRIMARY, line(color::BORDER_EMPHASIZED)),
            (Variant::Secondary, Pressed) => (Some(color::BACKGROUND_MUTED), color::TEXT_PRIMARY, line(color::BORDER_EMPHASIZED)),
            (Variant::Ghost, Active) => (None, color::TEXT_SECONDARY, none),
            (Variant::Ghost, Hovered) => (Some(color::BACKGROUND_RAISED), color::TEXT_PRIMARY, none),
            (Variant::Ghost, Pressed) => (Some(color::BACKGROUND_MUTED), color::TEXT_PRIMARY, none),
            (Variant::Danger, Active | Pressed) => (Some(color::DANGER_MUTED), color::DANGER_DEFAULT, line(color::DANGER_DEFAULT)),
            (Variant::Danger, Hovered) => (Some(color::DANGER_DEFAULT), color::TEXT_ON_ACCENT, none),
        };
        let border = if focused && status != Disabled {
            outline(color::BORDER_FOCUS, dim::BORDER_WIDTH_FOCUS, r)
        } else {
            border
        };
        iced_button::Style {
            background: bg.map(Background::Color),
            text_color: fg,
            border,
            ..Default::default()
        }
    }
}
