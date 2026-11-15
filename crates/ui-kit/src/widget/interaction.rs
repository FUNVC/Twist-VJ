//! 操作の感度。docs と Figma に値がないので仮に決めたもの(006 の報告に書いた)。
//! 見た目のトークンではないので tokens.json には入れていない。

/// Shift+ドラッグのときの動きの倍率(微調整)
pub const FINE_RATIO: f32 = 0.1;
/// ホイール1ノッチで動かす量(範囲全体に対する割合)
pub const WHEEL_STEP: f32 = 0.02;
/// Shift+ホイールのときの量
pub const WHEEL_STEP_FINE: f32 = 0.002;
/// つまみ:範囲全体を動かすのに要る縦ドラッグ量(px)
pub const KNOB_DRAG_RANGE: f32 = 200.0;
/// ダブルクリックとみなす間隔(ms)
pub const DOUBLE_CLICK_MS: u64 = 400;
