//! Number Field(高さ size/control-sm)。Figma 2007:33
//! 値は JetBrains Mono、単位は右に tertiary。テキスト入力全般もこの style を流用できる([`input_style`])。

use iced::widget::{container, stack, text_input};
use iced::{Alignment, Background, Element, Length, Pixels, Theme};

use super::{outline, px};
use crate::{color, comp, dim, text};

/// 数値入力。`on_input` が `None` なら無効。
pub fn number_field<'a, Message: Clone + 'a>(
    value: &str,
    unit: &'a str,
    on_input: Option<impl Fn(String) -> Message + 'a>,
    on_submit: Option<Message>,
) -> Element<'a, Message> {
    let mut input = text_input("", value)
        .font(text::MONO_VALUE.font)
        .size(text::MONO_VALUE.size)
        .line_height(iced::widget::text::LineHeight::Absolute(Pixels(text::MONO_VALUE.line_height)))
        .padding(iced::Padding {
            top: (dim::SIZE_CONTROL_SM - text::MONO_VALUE.line_height) / 2.0 - dim::BORDER_WIDTH,
            bottom: (dim::SIZE_CONTROL_SM - text::MONO_VALUE.line_height) / 2.0 - dim::BORDER_WIDTH,
            left: dim::SPACING_8,
            right: dim::SPACING_8 + dim::SPACING_4 + dim::SPACING_24,
        })
        .width(Length::Fill)
        .on_input_maybe(on_input)
        .style(input_style);
    if let Some(m) = on_submit {
        input = input.on_submit(m);
    }
    stack![
        input,
        container(text::MONO_CAPTION.colored(unit, color::TEXT_TERTIARY))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Center)
            .padding([0.0, dim::SPACING_8]),
    ]
    .width(px(comp::NUMBER_FIELD_WIDTH))
    .height(px(dim::SIZE_CONTROL_SM))
    .into()
}

/// 入力欄の style 関数(Focused で border/focus 2px)
pub fn input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    use text_input::Status::*;
    let r = dim::RADIUS_ELEMENT;
    let (bg, border, value) = match status {
        Active => (color::BACKGROUND_RAISED, outline(color::BORDER_DEFAULT, dim::BORDER_WIDTH, r), color::TEXT_PRIMARY),
        Hovered => (color::BACKGROUND_RAISED, outline(color::BORDER_EMPHASIZED, dim::BORDER_WIDTH, r), color::TEXT_PRIMARY),
        Focused { .. } => (color::BACKGROUND_RAISED, outline(color::BORDER_FOCUS, dim::BORDER_WIDTH_FOCUS, r), color::TEXT_PRIMARY),
        Disabled => (color::BACKGROUND_SURFACE, outline(color::BORDER_SUBTLE, dim::BORDER_WIDTH, r), color::TEXT_DISABLED),
    };
    text_input::Style {
        background: Background::Color(bg),
        border,
        icon: color::TEXT_TERTIARY,
        placeholder: color::TEXT_TERTIARY,
        value,
        selection: color::ACCENT_MUTED,
    }
}
