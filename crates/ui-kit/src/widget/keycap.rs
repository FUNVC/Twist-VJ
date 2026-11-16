//! Keycap / Key Hint / Key Button。Figma 2016:21 / 2016:37 / 2022:377

use iced::widget::{button as iced_button, container, row, text::IntoFragment, Button};
use iced::{Alignment, Background, Color, Element, Length, Shadow, Theme};

use super::{outline, px};
use crate::{color, comp, dim, effect, text};

/// キーの状態
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyState {
    /// 押せる
    #[default]
    Normal,
    /// いま押すべき(確認待ちの確定キーなど)
    Emphasized,
    /// 押下中(キーが押されている間だけ)
    Pressed,
}

/// キーキャップ(高さ size/keycap、最小幅 size/keycap)
pub fn keycap<'a, Message: 'a>(key: impl IntoFragment<'a>, state: KeyState) -> Element<'a, Message> {
    let (bg, line, fg, shadow) = match state {
        KeyState::Normal => (color::BACKGROUND_RAISED, color::BORDER_EMPHASIZED, color::TEXT_PRIMARY, Shadow::default()),
        KeyState::Emphasized => (color::STATE_PENDING_MUTED, color::STATE_PENDING, color::STATE_PENDING, effect::GLOW_CUE),
        KeyState::Pressed => (color::ACCENT_DEFAULT, color::ACCENT_DEFAULT, color::TEXT_ON_ACCENT, Shadow::default()),
    };
    container(text::MONO_CAPTION.colored(key, fg))
        .height(px(dim::SIZE_KEYCAP))
        .center_y(px(dim::SIZE_KEYCAP))
        .align_x(Alignment::Center)
        .padding([0.0, dim::SPACING_6])
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: outline(line, dim::BORDER_WIDTH, dim::RADIUS_INNER),
            shadow,
            ..Default::default()
        })
        .into()
}

/// キーヒント1項目(キーキャップ+意味)
pub fn key_hint<'a, Message: 'a>(
    key: impl IntoFragment<'a>,
    label: impl IntoFragment<'a>,
    state: KeyState,
) -> Element<'a, Message> {
    let fg = match state {
        KeyState::Normal => color::TEXT_SECONDARY,
        _ => color::TEXT_PRIMARY,
    };
    row![keycap(key, state), text::LABEL.colored(label, fg)]
        .spacing(dim::SPACING_6)
        .align_y(Alignment::Center)
        .into()
}

/// キーが見えるボタン(高さ size/control-md)。`.on_press(msg)` をつけて使う。
///
/// `state` はキーの状態:`Emphasized` で強調(確認待ちの確定)、`Pressed` はキーボードのキーが押されている間。
/// マウスでの押下・ホバー・無効は iced のボタンの状態で表す。
pub fn key_button<'a, Message: 'a>(
    key: impl IntoFragment<'a>,
    label: impl IntoFragment<'a>,
    state: KeyState,
) -> Button<'a, Message> {
    let fg = match state {
        KeyState::Emphasized => color::STATE_PENDING,
        _ => color::TEXT_PRIMARY,
    };
    iced_button(
        // iced のボタンは中身を上詰めで置く。行をボタンの高さいっぱいにして、キーキャップと文字を縦の中央にそろえる
        row![keycap(key, state), text::LABEL.colored(label, fg)]
            .spacing(dim::SPACING_8)
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .height(px(dim::SIZE_CONTROL_MD))
    .padding([0.0, dim::SPACING_12])
    .style(key_button_style(state))
}

/// Key Button の style 関数
pub fn key_button_style(state: KeyState) -> impl Fn(&Theme, iced_button::Status) -> iced_button::Style {
    move |_theme, status| {
        use iced_button::Status::*;
        let line = |c: Color| outline(c, dim::BORDER_WIDTH, dim::RADIUS_ELEMENT);
        let (bg, border, shadow) = match (status, state) {
            (Disabled, _) => (
                color::BACKGROUND_SURFACE.scale_alpha(comp::OPACITY_DISABLED_KEY_BUTTON),
                line(color::BORDER_SUBTLE.scale_alpha(comp::OPACITY_DISABLED_KEY_BUTTON)),
                Shadow::default(),
            ),
            (Pressed, _) | (_, KeyState::Pressed) => (color::ACCENT_MUTED, line(color::ACCENT_DEFAULT), Shadow::default()),
            (_, KeyState::Emphasized) => (color::STATE_PENDING_MUTED, line(color::STATE_PENDING), effect::GLOW_CUE),
            (Hovered, _) => (color::BACKGROUND_OVERLAY, line(color::BORDER_EMPHASIZED), Shadow::default()),
            (Active, _) => (color::BACKGROUND_RAISED, line(color::BORDER_DEFAULT), Shadow::default()),
        };
        iced_button::Style {
            background: Some(Background::Color(bg)),
            text_color: if status == Disabled { color::TEXT_DISABLED } else { color::TEXT_PRIMARY },
            border,
            shadow,
            ..Default::default()
        }
    }
}
