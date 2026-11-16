//! 011:操作画面の計測。画面を組み立てた回数(view)、描いた回数(draw)、届いた知らせの数を数える。
//! 10 秒ごとに標準エラー(と `--perf-log` のファイル)へ 1 行書く。数は `snapshot()` で画面にも出す。
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{self, Widget};
use iced::{mouse, Element, Length, Rectangle, Size};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub static VIEWS: AtomicU64 = AtomicU64::new(0);
pub static DRAWS: AtomicU64 = AtomicU64::new(0);
/// view にかかった時間の合計(マイクロ秒)
pub static VIEW_US: AtomicU64 = AtomicU64::new(0);
pub static UPDATES: AtomicU64 = AtomicU64::new(0);
pub static MSG_TICK: AtomicU64 = AtomicU64::new(0);
pub static MSG_STATE: AtomicU64 = AtomicU64::new(0);
pub static MSG_PREVIEW: AtomicU64 = AtomicU64::new(0);
/// 届いたが、表示が変わらないので UI に渡さなかった state
pub static STATE_SKIPPED: AtomicU64 = AtomicU64::new(0);
pub static PREVIEW_SKIPPED: AtomicU64 = AtomicU64::new(0);

/// 直近 10 秒の 1 秒あたりの数
#[derive(Debug, Clone, Copy, Default)]
pub struct Rates {
    pub draws: f64,
    pub views: f64,
    pub updates: f64,
    pub view_ms: f64,
    pub states: f64,
    pub previews: f64,
    pub ticks: f64,
}

struct Window {
    at: Instant,
    base: [u64; 7],
    last: Rates,
    log: Option<PathBuf>,
}

static WIN: Mutex<Option<Window>> = Mutex::new(None);

fn counts() -> [u64; 7] {
    [
        DRAWS.load(Ordering::Relaxed),
        VIEWS.load(Ordering::Relaxed),
        UPDATES.load(Ordering::Relaxed),
        VIEW_US.load(Ordering::Relaxed),
        MSG_STATE.load(Ordering::Relaxed),
        MSG_PREVIEW.load(Ordering::Relaxed),
        MSG_TICK.load(Ordering::Relaxed),
    ]
}

pub fn init(log: Option<PathBuf>) {
    *WIN.lock().unwrap() = Some(Window { at: Instant::now(), base: counts(), last: Rates::default(), log });
}

/// 直近の 1 秒あたりの数(10 秒ごとに更新)。`extra` はログの行に足す文字
pub fn snapshot(extra: impl FnOnce() -> String) -> Rates {
    let mut g = WIN.lock().unwrap();
    let Some(w) = g.as_mut() else { return Rates::default() };
    let dt = w.at.elapsed().as_secs_f64();
    if dt < 10.0 {
        return w.last;
    }
    let c = counts();
    let d: Vec<f64> = c.iter().zip(w.base.iter()).map(|(a, b)| (a - b) as f64).collect();
    let r = Rates {
        draws: d[0] / dt,
        views: d[1] / dt,
        updates: d[2] / dt,
        view_ms: if d[1] > 0.0 { d[3] / d[1] / 1000.0 } else { 0.0 },
        states: d[4] / dt,
        previews: d[5] / dt,
        ticks: d[6] / dt,
    };
    let line = format!(
        "UI 計測(直近{:.0}秒): 描画 {:.1} 回/秒・組み立て(view) {:.1} 回/秒(1 回 {:.2} ms)・update {:.1} 回/秒・届いた state {:.1} / プレビュー {:.1} / 時計 {:.1} 回/秒・渡さなかった state 計 {}・プレビュー 計 {}{}",
        dt,
        r.draws,
        r.views,
        r.view_ms,
        r.updates,
        r.states,
        r.previews,
        r.ticks,
        STATE_SKIPPED.load(Ordering::Relaxed),
        PREVIEW_SKIPPED.load(Ordering::Relaxed),
        extra()
    );
    eprintln!("{line}");
    if let Some(p) = &w.log {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }
    w.at = Instant::now();
    w.base = c;
    w.last = r;
    r
}

/// 描かれた回数を数えるだけの 1×1 の部品(画面の左上に重ねる。見えない)
pub struct DrawCounter;

impl<Message, Theme, Renderer: iced::advanced::Renderer> Widget<Message, Theme, Renderer> for DrawCounter {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(1.0), Length::Fixed(1.0))
    }

    fn layout(&mut self, _tree: &mut widget::Tree, _renderer: &Renderer, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(1.0, 1.0))
    }

    fn draw(&self, _tree: &widget::Tree, _renderer: &mut Renderer, _theme: &Theme, _style: &renderer::Style, _layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        DRAWS.fetch_add(1, Ordering::Relaxed);
    }
}

impl<'a, Message: 'a, Theme: 'a, Renderer: iced::advanced::Renderer + 'a> From<DrawCounter> for Element<'a, Message, Theme, Renderer> {
    fn from(w: DrawCounter) -> Self {
        Element::new(w)
    }
}
