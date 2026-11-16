//! 011:操作画面の更新の頻度を決める。出力 > プレビュー > UI のため、操作画面は「変わったときだけ」「必要な速さで」描く。
//! - 操作中(入力から 3 秒以内):state は届いたまま(1 秒に 10 回)、時計も細かく
//! - 前面だが操作していない:state は 1 秒に 4 回まで
//! - 前面でない:state は 1 秒に 2 回まで、プレビューは 1 秒に 2 回まで
//! - 最小化:state は表示が大きく変わったときだけ(と 5 秒に 1 回)、プレビューは止める
//! 表示に関わる大きな変化(照合の状態、曲、レイヤーのファイルなど)は、いつでもすぐ渡す。
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static FOCUSED: AtomicBool = AtomicBool::new(true);
static MINIMIZED: AtomicBool = AtomicBool::new(false);
/// 最後の入力(起点からのミリ秒)
static LAST_INPUT_MS: AtomicU64 = AtomicU64::new(0);
/// 画面に動きのあるもの(押した印・ドラッグ)が出ている間は、時計を細かくする
static ANIMATING: AtomicBool = AtomicBool::new(false);
/// 設定のプレビューの頻度(1 秒あたり。0 = オフ)
static PREVIEW_FPS: AtomicU32 = AtomicU32::new(5);
/// 計測を比べる用:頻度の調整をしない(011 より前の動き)
static DISABLED: AtomicBool = AtomicBool::new(false);

fn origin() -> Instant {
    static O: OnceLock<Instant> = OnceLock::new();
    *O.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    origin().elapsed().as_millis() as u64
}

pub fn set_disabled(v: bool) {
    DISABLED.store(v, Ordering::Relaxed);
}

pub fn disabled() -> bool {
    DISABLED.load(Ordering::Relaxed)
}

pub fn set_focused(v: bool) {
    FOCUSED.store(v, Ordering::Relaxed);
    if v {
        input();
    }
}

pub fn set_minimized(v: bool) {
    MINIMIZED.store(v, Ordering::Relaxed);
}

pub fn focused() -> bool {
    FOCUSED.load(Ordering::Relaxed)
}

pub fn minimized() -> bool {
    MINIMIZED.load(Ordering::Relaxed)
}

pub fn set_animating(v: bool) {
    ANIMATING.store(v, Ordering::Relaxed);
}

pub fn set_preview_fps(v: u32) {
    PREVIEW_FPS.store(v.min(10), Ordering::Relaxed);
}

/// 入力があった(マウス・キー)。事件の数だけ呼ばれるので軽くしておく
pub fn input() {
    LAST_INPUT_MS.store(now_ms(), Ordering::Relaxed);
}

/// 操作中か(入力から 3 秒以内)
pub fn active() -> bool {
    now_ms().saturating_sub(LAST_INPUT_MS.load(Ordering::Relaxed)) < 3000
}

/// 表示の小さな変化(数字・メーター)を渡す最短の間隔。None = 小さな変化は渡さない
pub fn state_interval() -> Option<Duration> {
    if disabled() {
        return Some(Duration::ZERO);
    }
    if minimized() {
        return None;
    }
    Some(Duration::from_millis(if !focused() {
        500
    } else if active() {
        0
    } else {
        250
    }))
}

/// 最小化しているときも、これだけ経てば 1 回は渡す(接続が生きていることの確認と、知らせの帯のため)
pub const STATE_KEEPALIVE: Duration = Duration::from_secs(5);

/// 時計(Bg::Tick)の間隔
pub fn tick_interval() -> Duration {
    if disabled() || ANIMATING.load(Ordering::Relaxed) {
        return Duration::from_millis(100);
    }
    if minimized() {
        return Duration::from_millis(2000);
    }
    Duration::from_millis(if focused() && active() { 250 } else { 1000 })
}

/// いま受け取るプレビューの頻度(1 秒あたり。0 = 受け取らない)
pub fn preview_fps() -> u32 {
    let set = PREVIEW_FPS.load(Ordering::Relaxed);
    if disabled() {
        return 10;
    }
    if minimized() {
        return 0;
    }
    if !focused() {
        return set.min(2);
    }
    set
}
