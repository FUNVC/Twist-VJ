//! トークンは ui-kit のもの(docs/design/tokens.json から生成)。文字の大きさだけここで名前をつける。
#![allow(dead_code)]



pub mod color {
    pub use ui_kit::color::*;
    use iced::Color;
    /// レイヤーの色(クリップ色タグ 1〜8)
    pub const CLIP_LABELS: [Color; 8] = [CLIP_LABEL_1, CLIP_LABEL_2, CLIP_LABEL_3, CLIP_LABEL_4, CLIP_LABEL_5, CLIP_LABEL_6, CLIP_LABEL_7, CLIP_LABEL_8];
}

pub mod dim {
    pub use ui_kit::dim::*;
}

pub mod text {
    pub const TITLE: f32 = 18.0;
    pub const HEADING: f32 = 14.0;
    pub const BODY: f32 = 13.0;
    pub const LABEL: f32 = 12.0;
    pub const CAPTION: f32 = 11.0;
    pub const OVERLINE: f32 = 10.0;
    pub const MONO_METER: f32 = 32.0;
    pub const MONO_VALUE: f32 = 13.0;
}
