//! Badge(短い英大文字のラベル+ドット)。Figma 2005:66

use iced::widget::{container, row, text::IntoFragment, Space};
use iced::{Alignment, Background, Color, Element};

use super::{px, rounded};
use crate::{color, comp, dim, text};

/// 色の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// 出力中
    Live,
    /// キュー済み
    Cue,
    /// 同期など
    Accent,
    /// 接続OK
    Success,
    /// フレーム落ち
    Warning,
    /// 拍子などの情報
    Neutral,
}

impl Tone {
    fn colors(self) -> (Color, Color) {
        // (文字とドット, 背景)
        match self {
            Tone::Live => (color::LIVE_DEFAULT, color::LIVE_MUTED),
            Tone::Cue => (color::CUE_DEFAULT, color::CUE_MUTED),
            Tone::Accent => (color::TEXT_ACCENT, color::ACCENT_SUBTLE),
            Tone::Success => (color::SUCCESS_DEFAULT, color::SUCCESS_MUTED),
            Tone::Warning => (color::WARNING_DEFAULT, color::WARNING_MUTED),
            Tone::Neutral => (color::TEXT_SECONDARY, color::BACKGROUND_RAISED),
        }
    }
}

/// バッジ。`dot` でドットを出す。
pub fn badge<'a, Message: 'a>(label: impl IntoFragment<'a>, tone: Tone, dot: bool) -> Element<'a, Message> {
    let (fg, bg) = tone.colors();
    let dot_color = fg;
    let mut content = row![].spacing(dim::SPACING_4).align_y(Alignment::Center);
    if dot {
        content = content.push(
            container(Space::new())
                .width(px(comp::BADGE_DOT))
                .height(px(comp::BADGE_DOT))
                .style(move |_| container::Style {
                    background: Some(Background::Color(dot_color)),
                    border: rounded(dim::RADIUS_FULL),
                    ..Default::default()
                }),
        );
    }
    content = content.push(text::OVERLINE.colored(label, fg));
    container(content)
        .padding([dim::SPACING_2, dim::SPACING_6])
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: rounded(dim::RADIUS_INNER),
            ..Default::default()
        })
        .into()
}
