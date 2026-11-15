//! Toggle(ON/OFF、32×18)。Figma 2005:82

use iced::widget::{button as iced_button, container, Space};
use iced::{Alignment, Background, Color, Element};

use super::{outline, px, rounded};
use crate::{color, comp, dim};

/// トグル。`on_toggle` は押したときのメッセージ(`None` なら無効)。
pub fn toggle<'a, Message: Clone + 'a>(on: bool, on_toggle: Option<Message>) -> Element<'a, Message> {
    let enabled = on_toggle.is_some();
    let inset = (comp::TOGGLE_HEIGHT - comp::TOGGLE_KNOB) / 2.0;
    let knob = |c: Color| {
        container(Space::new())
            .width(px(comp::TOGGLE_KNOB))
            .height(px(comp::TOGGLE_KNOB))
            .style(move |_| container::Style {
                background: Some(Background::Color(c)),
                border: rounded(dim::RADIUS_FULL),
                ..Default::default()
            })
    };
    iced_button(
        container(knob(if enabled { color::CONTROL_THUMB } else { color::BACKGROUND_MUTED }))
            .width(iced::Length::Fill)
            .height(iced::Length::Fill)
            .align_x(if on { Alignment::End } else { Alignment::Start })
            .align_y(Alignment::Center),
    )
    .width(px(comp::TOGGLE_WIDTH))
    .height(px(comp::TOGGLE_HEIGHT))
    .padding(inset)
    .style(move |_theme, status| {
        use iced_button::Status::*;
        let (bg, border) = match (on, status) {
            (_, Disabled) => (color::BACKGROUND_SURFACE, outline(color::BORDER_SUBTLE, dim::BORDER_WIDTH, dim::RADIUS_FULL)),
            (true, Hovered | Pressed) => (color::ACCENT_HOVER, rounded(dim::RADIUS_FULL)),
            (true, Active) => (color::ACCENT_DEFAULT, rounded(dim::RADIUS_FULL)),
            (false, Hovered | Pressed) => (color::BORDER_EMPHASIZED, rounded(dim::RADIUS_FULL)),
            (false, Active) => (color::BACKGROUND_MUTED, rounded(dim::RADIUS_FULL)),
        };
        iced_button::Style { background: Some(Background::Color(bg)), border, ..Default::default() }
    })
    .on_press_maybe(on_toggle)
    .into()
}
