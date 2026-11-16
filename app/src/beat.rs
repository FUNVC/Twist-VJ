//! 012:拍の点滅。state を待たずに、届いた `bpm` と `beat_count`+`beat_phase` から手元で拍を進める。
//! 011 の方針(変わらなければ描き直さない)を守るため、点滅は画面の組み立て(view)も update も起こさない。
//! 小さな部品(`light`)が、次に「点く」「消える」時刻にだけ描き直しを頼む(拍に 2 回)。
use crate::protocol::Tempo;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{self, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{mouse, window, Border, Color, Element, Event, Length, Rectangle, Size};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 拍のうち点いている割合
const DUTY: f64 = 0.3;
/// これより古い拍の位置は使わない(接続が切れた・state が届かない)
const STALE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy)]
struct Anchor {
    at: Instant,
    /// beat_count + beat_phase(受け取った時刻での拍の通し位置)
    beats: f64,
    bpm: f64,
}

static ANCHOR: Mutex<Option<Anchor>> = Mutex::new(None);
/// 点滅のために頼んだ描き直しの数(計測用)
pub static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// 届いた state ごとに呼ぶ(画面に渡さない state でも呼ぶ)。テンポがなければ止める
pub fn update(t: Option<&Tempo>) {
    let a = t.filter(|t| t.bpm.is_finite() && t.bpm > 1.0).map(|t| Anchor { at: Instant::now(), beats: t.beat_count + t.beat_phase.clamp(0.0, 1.0), bpm: t.bpm });
    *ANCHOR.lock().unwrap() = a;
}

pub fn clear() {
    *ANCHOR.lock().unwrap() = None;
}

/// その時刻の拍の通し位置と BPM
fn position(now: Instant) -> Option<(f64, f64)> {
    let a = (*ANCHOR.lock().unwrap())?;
    let dt = now.checked_duration_since(a.at).unwrap_or_default();
    if dt > STALE {
        return None;
    }
    Some((a.beats + dt.as_secs_f64() * a.bpm / 60.0, a.bpm))
}

/// いま点いているか(None = 拍がわからない)
pub fn lit(now: Instant) -> Option<bool> {
    position(now).map(|(b, _)| b.rem_euclid(1.0) < DUTY)
}

/// 拍の点滅の印(丸)
pub struct Light {
    size: f32,
    on: Color,
    off: Color,
    unknown: Color,
}

pub fn light(size: f32, on: Color, off: Color, unknown: Color) -> Light {
    Light { size, on, off, unknown }
}

impl<Message, Theme, Renderer: renderer::Renderer> Widget<Message, Theme, Renderer> for Light {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _tree: &mut widget::Tree, _renderer: &Renderer, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(self.size, self.size))
    }

    fn update(
        &mut self,
        _tree: &mut widget::Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        // 描くたびに、次の「点く」「消える」の時刻にだけ描き直しを頼む。最小化中は頼まない(戻したときの描き直しで再開する)
        let Event::Window(window::Event::RedrawRequested(now)) = event else { return };
        if crate::pace::minimized() {
            return;
        }
        let Some((b, bpm)) = position(*now) else { return };
        let frac = b.rem_euclid(1.0);
        let to_edge = if frac < DUTY { DUTY - frac } else { 1.0 - frac };
        // 境目のすぐ後に描く(手前で描くと同じ絵をもう一度描くことになる)
        let at = *now + Duration::from_secs_f64(to_edge * 60.0 / bpm) + Duration::from_millis(2);
        shell.request_redraw_at(at);
        REQUESTS.fetch_add(1, Ordering::Relaxed);
    }

    fn draw(&self, _tree: &widget::Tree, renderer: &mut Renderer, _theme: &Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let color = match lit(Instant::now()) {
            Some(true) => self.on,
            Some(false) => self.off,
            None => self.unknown,
        };
        renderer.fill_quad(
            renderer::Quad { bounds: layout.bounds(), border: Border { radius: (self.size / 2.0).into(), ..Default::default() }, ..Default::default() },
            color,
        );
    }
}

impl<'a, Message: 'a, Theme: 'a, Renderer: renderer::Renderer + 'a> From<Light> for Element<'a, Message, Theme, Renderer> {
    fn from(w: Light) -> Self {
        Element::new(w)
    }
}
