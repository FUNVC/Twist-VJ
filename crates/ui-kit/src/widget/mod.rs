//! ウィジェット。Figma の VJ Components に対応する。
//!
//! どれも `iced::Element` か iced のウィジェット型を返す関数。色・寸法・時間はトークンから取る。
//! 押せるものは iced の `Button` を返すので、使う側で `.on_press(msg)` をつける
//! (つけないと無効状態になる)。

mod badge;
mod blend_select;
mod button;
mod confidence_meter;
mod fader;
mod keycap;
mod knob;
mod level_meter;
mod number_field;
mod panel_header;
mod parameter_row;
mod segmented;
mod state_badge;
mod tab;
mod toggle;

pub mod interaction;

pub use badge::{badge, Tone};
pub use blend_select::{blend_select, blend_select_of, BlendMode};
pub use button::{button, button_style, icon_button, Variant};
pub use confidence_meter::{confidence_meter, Confidence};
pub use fader::{fader, Fader, Orientation};
pub use keycap::{key_button, key_button_style, key_hint, keycap, KeyState};
pub use knob::{knob, Knob};
pub use level_meter::{level_meter, LevelState};
pub use number_field::{input_style, number_field};
pub use panel_header::panel_header;
pub use parameter_row::parameter_row;
pub use segmented::{segmented, segmented_options, Side};
pub use state_badge::{state_badge, BadgeState};
pub use tab::tab;
pub use toggle::toggle;

use iced::{border, Border, Color, Length};

use crate::{dim, text};

/// 枠線
pub(crate) fn outline(color: Color, width: f32, radius: f32) -> Border {
    Border { color, width, radius: border::Radius::from(radius) }
}

/// 角丸だけ(枠線なし)
pub(crate) fn rounded(radius: f32) -> Border {
    Border { color: Color::TRANSPARENT, width: 0.0, radius: border::Radius::from(radius) }
}

/// 固定の長さ
pub(crate) fn px(v: f32) -> Length {
    Length::Fixed(v)
}

/// 等幅数字で数値を出す(`text::MONO_VALUE`)。
pub fn number<'a>(value: impl iced::widget::text::IntoFragment<'a>, color: Color) -> iced::widget::Text<'a> {
    text::MONO_VALUE.colored(value, color)
}

/// 等幅数字で小さく出す(`text::MONO_CAPTION`)。
pub fn number_small<'a>(value: impl iced::widget::text::IntoFragment<'a>, color: Color) -> iced::widget::Text<'a> {
    text::MONO_CAPTION.colored(value, color)
}

/// 区切り線(横、1px、border/subtle)
pub fn divider<'a, Message: 'a>() -> iced::Element<'a, Message> {
    iced::widget::container(iced::widget::Space::new())
        .width(Length::Fill)
        .height(px(dim::BORDER_WIDTH))
        .style(|_| iced::widget::container::Style {
            background: Some(crate::color::BORDER_SUBTLE.into()),
            ..Default::default()
        })
        .into()
}
