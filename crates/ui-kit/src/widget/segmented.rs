//! Segmented Switch(2択)。Figma 2017:193
//! 選んでいる側は accent/muted の面+text/primary。両方の言葉が常に見える。

use iced::widget::{button as iced_button, container, row, text::IntoFragment, Row};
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
        let mut btn = iced_button(label.height(iced::Length::Fill).align_y(Alignment::Center))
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

/// 選択肢がいくつでもよい版(3択など)。`on_select` は選んだ番号を受け取る(閉包でよい)。`None` なら無効。
pub fn segmented_options<'a, Message: Clone + 'a>(
    labels: impl IntoIterator<Item = String>,
    selected: Option<usize>,
    on_select: Option<impl Fn(usize) -> Message + 'a>,
) -> Element<'a, Message> {
    let enabled = on_select.is_some();
    let alpha = if enabled { 1.0 } else { comp::OPACITY_DISABLED_SEGMENTED };
    let mut r = Row::new().spacing(dim::SPACING_2).height(iced::Length::Fill);
    for (i, label) in labels.into_iter().enumerate() {
        let sel = selected == Some(i);
        let mut btn = iced_button(text::LABEL.text(label).height(iced::Length::Fill).align_y(Alignment::Center))
            .height(iced::Length::Fill)
            .padding([0.0, dim::SPACING_8])
            .style(move |_theme, status| {
                use iced_button::Status::*;
                let fg = match (sel, status) {
                    (true, _) => color::TEXT_PRIMARY,
                    (false, Hovered | Pressed) => color::TEXT_SECONDARY,
                    (false, _) => color::TEXT_TERTIARY,
                };
                iced_button::Style {
                    background: sel.then_some(Background::Color(color::ACCENT_MUTED.scale_alpha(alpha))),
                    text_color: fg.scale_alpha(alpha),
                    border: rounded(dim::RADIUS_INNER),
                    ..Default::default()
                }
            });
        if let Some(f) = &on_select {
            if !sel {
                btn = btn.on_press(f(i));
            }
        }
        r = r.push(btn);
    }
    container(r)
        .height(px(dim::SIZE_CONTROL_SM))
        .padding(dim::SPACING_2)
        .style(move |_| iced::widget::container::Style {
            background: Some(Background::Color(color::BACKGROUND_SURFACE.scale_alpha(alpha))),
            border: outline(color::BORDER_DEFAULT.scale_alpha(alpha), dim::BORDER_WIDTH, dim::RADIUS_ELEMENT),
            ..Default::default()
        })
        .into()
}
