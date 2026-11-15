//! Parameter Row(ラベル 64 + Fader + 値 40)。Figma 2006:135

use iced::widget::{container, row, text::IntoFragment};
use iced::{Alignment, Element, Length};

use super::{px, Fader};
use crate::{color, comp, dim, text};

/// パラメータ1行。`fader` は [`super::fader`] で作ったもの、`value` は表示する値(等幅)。
pub fn parameter_row<'a, Message: Clone + 'a>(
    label: impl IntoFragment<'a>,
    fader: Fader<'a, Message>,
    value: impl IntoFragment<'a>,
) -> Element<'a, Message> {
    row![
        container(text::CAPTION.colored(label, color::TEXT_SECONDARY)).width(px(comp::PARAMETER_ROW_LABEL_WIDTH)),
        fader.length(Length::Fill),
        container(text::MONO_VALUE.colored(value, color::TEXT_PRIMARY))
            .width(px(comp::PARAMETER_ROW_VALUE_WIDTH))
            .align_x(Alignment::End),
    ]
    .spacing(dim::SPACING_8)
    .padding([0.0, dim::SPACING_8])
    .height(px(dim::SIZE_CONTROL_MD))
    .align_y(Alignment::Center)
    .into()
}
