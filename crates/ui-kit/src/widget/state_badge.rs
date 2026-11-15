//! State Badge(自動照合とライブラリ解析の状態)。Figma 2016:98
//! 色だけで伝えない:アイコン+言葉+色。

use iced::widget::{container, row};
use iced::{Alignment, Background, Color, Element, Shadow};

use super::{outline, px, rounded};
use crate::icon::{self, Icon};
use crate::{color, comp, dim, effect, text};

/// 状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeState {
    /// 待機(Listening)
    Listening,
    /// 照合中(待機→ロックの間の約1.5秒)
    Checking,
    /// 確認待ち(Pending)
    Pending,
    /// ロック中(Locked)
    Locked,
    /// 解除中(Releasing)
    Releasing,
    /// 未解析
    Unanalyzed,
    /// 解析中
    Analyzing,
    /// 済み
    Done,
    /// 失敗
    Failed,
}

impl BadgeState {
    /// 表示する言葉
    pub fn label(self) -> &'static str {
        match self {
            Self::Listening => "待機",
            Self::Checking => "照合中",
            Self::Pending => "確認待ち",
            Self::Locked => "ロック中",
            Self::Releasing => "解除中",
            Self::Unanalyzed => "未解析",
            Self::Analyzing => "解析中",
            Self::Done => "済み",
            Self::Failed => "失敗",
        }
    }

    /// アイコン
    pub fn icon(self) -> Icon {
        match self {
            Self::Listening => icon::LISTENING,
            Self::Checking | Self::Analyzing => icon::LOADER,
            Self::Pending => icon::PENDING,
            Self::Locked => icon::LOCK,
            Self::Releasing => icon::RELEASING,
            Self::Unanalyzed => icon::CIRCLE_DASHED,
            Self::Done => icon::CHECK,
            Self::Failed => icon::ALERT,
        }
    }

    /// 文字とアイコンの色
    pub fn foreground(self) -> Color {
        match self {
            Self::Listening | Self::Checking => color::STATE_LISTENING,
            Self::Pending => color::STATE_PENDING,
            Self::Locked => color::STATE_LOCKED,
            Self::Releasing => color::STATE_RELEASING,
            Self::Unanalyzed => color::TEXT_TERTIARY,
            Self::Analyzing => color::TEXT_ACCENT,
            Self::Done => color::SUCCESS_DEFAULT,
            Self::Failed => color::DANGER_DEFAULT,
        }
    }

    /// 背景の色
    pub fn background(self) -> Color {
        match self {
            Self::Listening | Self::Checking => color::STATE_LISTENING_MUTED,
            Self::Pending => color::STATE_PENDING_MUTED,
            Self::Locked => color::STATE_LOCKED_MUTED,
            Self::Releasing => color::STATE_RELEASING_MUTED,
            Self::Unanalyzed => color::BACKGROUND_RAISED,
            Self::Analyzing => color::ACCENT_SUBTLE,
            Self::Done => color::SUCCESS_MUTED,
            Self::Failed => color::DANGER_MUTED,
        }
    }
}

/// 状態バッジ(高さ 20)
pub fn state_badge<'a, Message: 'a>(state: BadgeState) -> Element<'a, Message> {
    let fg = state.foreground();
    let bg = state.background();
    let (border, shadow) = match state {
        BadgeState::Pending => (outline(color::STATE_PENDING, dim::BORDER_WIDTH, dim::RADIUS_INNER), effect::GLOW_CUE),
        BadgeState::Checking => (outline(color::BORDER_EMPHASIZED, dim::BORDER_WIDTH, dim::RADIUS_INNER), Shadow::default()),
        _ => (rounded(dim::RADIUS_INNER), Shadow::default()),
    };
    container(
        row![icon::view(state.icon(), comp::STATE_BADGE_ICON, fg), text::LABEL.colored(state.label(), fg)]
            .spacing(dim::SPACING_4)
            .align_y(Alignment::Center),
    )
    .center_y(px(comp::STATE_BADGE_HEIGHT))
    .padding([0.0, dim::SPACING_6])
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border,
        shadow,
        ..Default::default()
    })
    .into()
}
