//! Panel Header(32px + 区切り1px)。Figma 2007:76

use iced::widget::{column, container, row, text::IntoFragment, Space};
use iced::{Alignment, Background, Element, Length};

use super::{button, divider, px, Variant};
use crate::{color, dim, text};

/// パネルのヘッダー。`meta` は件数など(等幅)、`action` は右端の Ghost ボタン(言葉と押したときのメッセージ)。
pub fn panel_header<'a, Message: Clone + 'a>(
    title: impl IntoFragment<'a>,
    meta: Option<String>,
    action: Option<(&'a str, Message)>,
) -> Element<'a, Message> {
    let mut r = row![text::OVERLINE.colored(title, color::TEXT_SECONDARY), Space::new().width(Length::Fill)]
        .spacing(dim::SPACING_8)
        .align_y(Alignment::Center);
    if let Some(m) = meta {
        r = r.push(text::MONO_CAPTION.colored(m, color::TEXT_TERTIARY));
    }
    if let Some((label, msg)) = action {
        r = r.push(button(label, Variant::Ghost).height(px(dim::SIZE_CONTROL_SM)).on_press(msg));
    }
    container(column![
        container(r).height(px(dim::SIZE_PANEL_HEADER)).padding([0.0, dim::SPACING_12]).center_y(px(dim::SIZE_PANEL_HEADER)),
        divider(),
    ])
    .width(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(color::BACKGROUND_PANEL)),
        ..Default::default()
    })
    .into()
}
