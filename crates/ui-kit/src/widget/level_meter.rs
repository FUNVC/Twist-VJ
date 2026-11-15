//! Level Meter(マイク入力)。Figma 2017:131
//! 20 セグメント:1〜14 meter/ok、15〜17 meter/hot、18〜20 meter/clip。無音・過大はアイコンと言葉を併記。

use iced::widget::{container, row, Row, Space};
use iced::{Alignment, Background, Element};

use super::{px, rounded};
use crate::icon;
use crate::{color, comp, dim, numeric, text};

/// メーターの状態(判定はエンジン側が行う)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelState {
    /// 無音
    Silent,
    /// 適正
    Ok,
    /// 過大
    Clip,
}

/// レベルメーター。`level` は 0.0〜1.0(1.0 = 全セグメント点灯)、`db` は表示する dB(`None` で −∞)。
pub fn level_meter<'a, Message: 'a>(level: f32, db: Option<f32>, state: LevelState) -> Element<'a, Message> {
    let n = comp::METER_SEGMENTS as usize;
    let lit = if state == LevelState::Silent { 0 } else { (level.clamp(0.0, 1.0) * n as f32).round() as usize };
    let segs = Row::with_children((1..=n).map(|i| {
        let c = if i > lit {
            color::METER_TRACK
        } else if i as f32 <= comp::METER_OK_UNTIL {
            color::METER_OK
        } else if i as f32 <= comp::METER_HOT_UNTIL {
            color::METER_HOT
        } else {
            color::METER_CLIP
        };
        container(Space::new())
            .width(px(comp::METER_SEGMENT_WIDTH))
            .height(px(comp::METER_SEGMENT_HEIGHT))
            .style(move |_| container::Style {
                background: Some(Background::Color(c)),
                border: rounded(comp::METER_SEGMENT_RADIUS),
                ..Default::default()
            })
            .into()
    }))
    .spacing(comp::METER_SEGMENT_GAP);

    let (mic, mic_color) = match state {
        LevelState::Silent => (icon::MIC_OFF, color::DANGER_DEFAULT),
        LevelState::Ok => (icon::MIC, color::TEXT_SECONDARY),
        LevelState::Clip => (icon::MIC, color::DANGER_DEFAULT),
    };
    let db_text = match db {
        Some(v) => numeric::with_unit(&numeric::signed_or_plain(v), "dB"),
        None => numeric::with_unit("\u{2212}\u{221e}", "dB"),
    };
    let db_color = if state == LevelState::Ok { color::TEXT_SECONDARY } else { color::DANGER_DEFAULT };

    let mut r = row![
        icon::view(mic, dim::SIZE_ICON_MD, mic_color),
        segs,
        container(text::MONO_CAPTION.colored(db_text, db_color))
            .width(px(comp::METER_VALUE_WIDTH))
            .align_x(Alignment::End),
    ]
    .spacing(dim::SPACING_8)
    .align_y(Alignment::Center);
    match state {
        LevelState::Silent => r = r.push(text::LABEL.colored("無音", color::DANGER_DEFAULT)),
        LevelState::Clip => r = r.push(text::LABEL.colored("過大", color::DANGER_DEFAULT)),
        LevelState::Ok => {}
    }
    r.into()
}
