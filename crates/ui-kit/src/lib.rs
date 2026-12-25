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
    register_weights(font::NOTO_SANS_JP_BYTES);
    register_weights(font::JETBRAINS_MONO_BYTES);
    app.default_font(font::UI)
}

/// 可変フォントを、太さごとの面として登録する。
/// 文字を組む cosmic-text は、頼まれた太さと同じ太さで登録された面だけを使う。可変フォントを読み込むだけだと
/// 既定の太さ(Noto Sans JP は Thin)の 1 面になり、ほかの太さの文字は OS のフォントに置き換わる
fn register_weights(bytes: &'static [u8]) {
    use iced::advanced::graphics::text::cosmic_text::fontdb;
    let mut system = iced::advanced::graphics::text::font_system().write().expect("font system");
    let db = system.raw().db_mut();
    let ids = db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(bytes)));
    let Some(face) = ids.first().and_then(|id| db.face(*id)).cloned() else { return };
    for weight in (100..=900).step_by(100).filter(|w| *w != face.weight.0) { // literal-ok: 太さは 100 刻みで Thin から Black まで
        db.push_face_info(fontdb::FaceInfo { weight: fontdb::Weight(weight), ..face.clone() });
    }
}

/// `motion::*`(ミリ秒)を [`std::time::Duration`] にする。
pub const fn ms(millis: u64) -> std::time::Duration {
    std::time::Duration::from_millis(millis)
}
