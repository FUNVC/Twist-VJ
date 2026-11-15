//! Segmented Switch(2択)。Figma 2017:193
//! 選んでいる側は accent/muted の面+text/primary。両方の言葉が常に見える。

use iced::widget::{button as iced_button, container, row, text::IntoFragment};
use iced::{Alignment, Background, Element};

use super::{outline, px, rounded};
use crate::{color, comp, dim, text};

/// どちら側か
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// 左(A)
    A,
    /// 右(B)
    B,
}

/// 2択スイッチ。`on_select` が `None` なら無効。
pub fn segmented<'a, Message: Clone + 'a>(
    a: impl IntoFragment<'a>,
    b: impl IntoFragment<'a>,
    value: Side,
    on_select: Option<fn(Side) -> Message>,
) -> Element<'a, Message> {
    let enabled = on_select.is_some();
    let option = |label: iced::widget::Text<'a>, side: Side| {
        let selected = value == side;
        let mut btn = iced_button(label.align_y(Alignment::Center))
            .height(iced::Length::Fill)
            .padding([0.0, dim::SPACING_8])
            .style(move |_theme, status| {
                use iced_button::Status::*;
                let fg = match (selected, status) {
                    (true, _) => color::TEXT_PRIMARY,
                    (false, Hovered | Pressed) => color::TEXT_SECONDARY,
                    (false, _) => color::TEXT_TERTIARY,
                };
                let alpha = if enabled { 1.0 } else { comp::OPACITY_DISABLED_SEGMENTED };
                iced_button::Style {
                    background: selected.then_some(Background::Color(color::ACCENT_MUTED.scale_alpha(alpha))),
                    text_color: fg.scale_alpha(alpha),
                    border: rounded(dim::RADIUS_INNER),
                    ..Default::default()
                }
            });
        if let Some(f) = on_select {
            if !selected {
                btn = btn.on_press(f(side));
            } else {
                btn = btn.on_press_maybe(None);
            }
        }
        btn
    };
    let alpha = if enabled { 1.0 } else { comp::OPACITY_DISABLED_SEGMENTED };
    container(
        row![option(text::LABEL.text(a), Side::A), option(text::LABEL.text(b), Side::B)]
            .spacing(dim::SPACING_2)
            .height(iced::Length::Fill),
    )
    .height(px(dim::SIZE_CONTROL_SM))
    .padding(dim::SPACING_2)
    .style(move |_| iced::widget::container::Style {
        background: Some(Background::Color(color::BACKGROUND_SURFACE.scale_alpha(alpha))),
        border: outline(color::BORDER_DEFAULT.scale_alpha(alpha), dim::BORDER_WIDTH, dim::RADIUS_ELEMENT),
        ..Default::default()
    })
    .into()
}
