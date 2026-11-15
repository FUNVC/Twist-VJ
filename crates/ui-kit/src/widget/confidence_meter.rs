//! Confidence Meter(照合の確信度)。Figma 2017:159
//! 5 本の棒。本数で強さを読み、色は補助。低=1本(clip)、中=3本(hot)、高=5本(ok)。

use iced::widget::{container, row, Row, Space};
use iced::{Alignment, Background, Element};

use super::{px, rounded};
use crate::{color, comp, dim, text};

/// 確信度
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// 低
    Low,
    /// 中
    Mid,
    /// 高
    High,
}

/// 確信度メーター
pub fn confidence_meter<'a, Message: 'a>(level: Confidence) -> Element<'a, Message> {
    let bars = comp::CONFIDENCE_BARS as usize;
    let (lit, c, label) = match level {
        Confidence::Low => (comp::CONFIDENCE_LIT_LOW as usize, color::METER_CLIP, "確信度 低"),
        Confidence::Mid => (comp::CONFIDENCE_LIT_MID as usize, color::METER_HOT, "確信度 中"),
        Confidence::High => (bars, color::METER_OK, "確信度 高"),
    };
    let step = (comp::CONFIDENCE_BAR_MAX - comp::CONFIDENCE_BAR_MIN) / (bars as f32 - 1.0);
    let row_bars = Row::with_children((0..bars).map(|i| {
        let bg = if i < lit { c } else { color::METER_TRACK };
        container(Space::new())
            .width(px(comp::CONFIDENCE_BAR_WIDTH))
            .height(px(comp::CONFIDENCE_BAR_MIN + step * i as f32))
            .style(move |_| container::Style {
                background: Some(Background::Color(bg)),
                border: rounded(comp::METER_SEGMENT_RADIUS),
                ..Default::default()
            })
            .into()
    }))
    .spacing(comp::METER_SEGMENT_GAP)
    .align_y(Alignment::End);
    row![row_bars, text::CAPTION.colored(label, color::TEXT_SECONDARY)]
        .spacing(dim::SPACING_6)
        .align_y(Alignment::End)
        .into()
}
