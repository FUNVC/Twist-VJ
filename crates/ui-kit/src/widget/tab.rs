//! Tab(本体30+インジケータ2)。Figma 2007:17

use iced::widget::{button as iced_button, container, stack, text::IntoFragment, Button, Space};
use iced::{Background, Length};

use super::px;
use crate::{color, comp, dim, text};

/// タブ。`.on_press(msg)` をつけて使う。
pub fn tab<'a, Message: 'a>(label: impl IntoFragment<'a>, active: bool) -> Button<'a, Message> {
    let indicator = container(Space::new())
        .width(Length::Fill)
        .height(px(comp::TAB_INDICATOR))
        .style(move |_| container::Style {
            background: active.then_some(Background::Color(color::ACCENT_DEFAULT)),
            ..Default::default()
        });
    // 本体の下にインジケータを重ねる(stack の大きさは最初の層で決まる)
    iced_button(stack![
        container(text::LABEL.text(label))
            .center_y(px(comp::TAB_BODY_HEIGHT + comp::TAB_INDICATOR))
            .padding([0.0, dim::SPACING_12]),
        container(indicator).align_bottom(Length::Fill),
    ])
    .padding(0)
    .style(move |_theme, status| {
        use iced_button::Status::*;
        let (bg, fg) = match (active, status) {
            (true, _) => (None, color::TEXT_PRIMARY),
            (false, Hovered | Pressed) => (Some(Background::Color(color::BACKGROUND_RAISED)), color::TEXT_PRIMARY),
            (false, _) => (None, color::TEXT_TERTIARY),
        };
        iced_button::Style { background: bg, text_color: fg, ..Default::default() }
    })
}
