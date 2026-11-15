//! デザイントークン+独自ウィジェット
//!
//! - トークン:`color`・`palette`・`dim`・`comp`・`motion`・`text`・`effect`・`font`。
//!   `docs/design/tokens.json` からビルド時に生成する(`build.rs`)。手で写さない
//! - テーマ:[`theme()`]、アプリへの登録:[`setup`]
//! - ウィジェット:[`widget`]、アイコン:[`icon`]
//!
//! ウィジェットのコードでは色・余白・寸法・時間を直接書かない。必ずここのトークンから取る
//! (`tests/no_literals.rs` で検査する)。

mod tokens {
    include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
}

pub use tokens::{color, comp, dim, effect, motion, palette, text};

pub mod font;
pub mod icon;
pub mod numeric;
pub mod theme;
pub mod typography;
pub mod widget;

pub use theme::theme;
pub use typography::TextStyle;

/// iced のアプリにフォントを登録し、既定のフォントを UI 用(Noto Sans JP)にする。
///
/// ```ignore
/// ui_kit::setup(iced::application(boot, update, view)).theme(|_| ui_kit::theme()).run()
/// ```
pub fn setup<P: iced::Program>(app: iced::Application<P>) -> iced::Application<P> {
    app.font(font::NOTO_SANS_JP_BYTES)
        .font(font::JETBRAINS_MONO_BYTES)
        .default_font(font::UI)
}

/// `motion::*`(ミリ秒)を [`std::time::Duration`] にする。
pub const fn ms(millis: u64) -> std::time::Duration {
    std::time::Duration::from_millis(millis)
}
