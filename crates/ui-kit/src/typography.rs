//! 文字スタイル。値は `text::*`(tokens.json の `text`)にある。

use iced::widget::{text as iced_text, Text};
use iced::{Color, Font, Pixels};

/// 1つの文字スタイル(フォント・大きさ・行の高さ)。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub font: Font,
    pub size: f32,
    pub line_height: f32,
}

impl TextStyle {
    /// この文字スタイルで文字を作る。
    pub fn text<'a>(self, content: impl iced_text::IntoFragment<'a>) -> Text<'a> {
        iced_text(content)
            .font(self.font)
            .size(self.size)
            .line_height(iced_text::LineHeight::Absolute(Pixels(self.line_height)))
    }

    /// 色つきで文字を作る。
    pub fn colored<'a>(self, content: impl iced_text::IntoFragment<'a>, color: Color) -> Text<'a> {
        self.text(content).color(color)
    }
}

/// 文字スタイル+色で文字を作る(短く書くため)。
pub fn label<'a>(content: impl iced_text::IntoFragment<'a>, style: TextStyle, color: Color) -> Text<'a> {
    style.colored(content, color)
}
