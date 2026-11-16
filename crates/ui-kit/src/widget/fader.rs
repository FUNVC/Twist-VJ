//! Fader(横・縦)。Figma 2006:131
//!
//! - ドラッグで変える。Shift+ドラッグで微調整(`interaction::FINE_RATIO`)。微調整中は cue 色
//! - ダブルクリックで初期値に戻す
//! - ホバー中のホイールで増減(Shift で細かく)
//! - 初期値と違うときは溝に初期値の目印を出す

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{keyboard, mouse, window, Background, Border, Color, Element, Event, Length, Point, Rectangle, Shadow, Size, Theme};

use super::interaction::{DOUBLE_CLICK_MS, FINE_RATIO, WHEEL_STEP, WHEEL_STEP_FINE};
use super::{outline, rounded};
use crate::{color, comp, dim, effect};

/// 向き
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// 横(左が最小)
    Horizontal,
    /// 縦(下が最小)
    Vertical,
}

/// フェーダー。[`fader`] で作る。
pub struct Fader<'a, Message> {
    value: f32,
    range: RangeInclusive<f32>,
    default: Option<f32>,
    orientation: Orientation,
    length: Length,
    on_change: Option<Box<dyn Fn(f32) -> Message + 'a>>,
    on_release: Option<Message>,
}

/// フェーダーを作る。`on_change` を渡さないと無効になる。
pub fn fader<'a, Message>(
    range: RangeInclusive<f32>,
    value: f32,
    orientation: Orientation,
) -> Fader<'a, Message> {
    let length = match orientation {
        Orientation::Horizontal => Length::Fixed(comp::FADER_LENGTH_H),
        Orientation::Vertical => Length::Fixed(comp::FADER_LENGTH_V),
    };
    Fader { value, range, default: None, orientation, length, on_change: None, on_release: None }
}

impl<'a, Message> Fader<'a, Message> {
    /// 値が変わったとき
    pub fn on_change(mut self, f: impl Fn(f32) -> Message + 'a) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    /// ドラッグを終えたとき(Undo の区切りなどに使う)
    pub fn on_release(mut self, message: Message) -> Self {
        self.on_release = Some(message);
        self
    }

    /// 初期値(ダブルクリックで戻る値。違うときは目印を出す)
    pub fn default_value(mut self, default: f32) -> Self {
        self.default = Some(default);
        self
    }

    /// 長さ(横なら幅、縦なら高さ)
    pub fn length(mut self, length: impl Into<Length>) -> Self {
        self.length = length.into();
        self
    }

    fn span(&self) -> f32 {
        self.range.end() - self.range.start()
    }

    fn ratio(&self, v: f32) -> f32 {
        let span = self.span();
        if span <= 0.0 {
            0.0
        } else {
            ((v - self.range.start()) / span).clamp(0.0, 1.0)
        }
    }

    fn clamp(&self, v: f32) -> f32 {
        v.clamp(*self.range.start(), *self.range.end())
    }

    /// 溝の上で、つまみの中心が動ける範囲の長さ
    fn travel(&self, bounds: Rectangle) -> f32 {
        let along = match self.orientation {
            Orientation::Horizontal => bounds.width,
            Orientation::Vertical => bounds.height,
        };
        (along - comp::FADER_THUMB_SHORT).max(1.0)
    }

    /// 値の割合 → つまみの中心の座標
    fn center(&self, bounds: Rectangle, ratio: f32) -> Point {
        let half = comp::FADER_THUMB_SHORT / 2.0;
        match self.orientation {
            Orientation::Horizontal => Point::new(bounds.x + half + self.travel(bounds) * ratio, bounds.center_y()),
            Orientation::Vertical => Point::new(bounds.center_x(), bounds.y + bounds.height - half - self.travel(bounds) * ratio),
        }
    }

    /// 座標 → 値
    fn locate(&self, bounds: Rectangle, p: Point) -> f32 {
        let half = comp::FADER_THUMB_SHORT / 2.0;
        let r = match self.orientation {
            Orientation::Horizontal => (p.x - bounds.x - half) / self.travel(bounds),
            Orientation::Vertical => (bounds.y + bounds.height - half - p.y) / self.travel(bounds),
        };
        self.clamp(self.range.start() + r.clamp(0.0, 1.0) * self.span())
    }

    /// 動いた距離(px)→ 値の変化
    fn delta(&self, bounds: Rectangle, from: Point, to: Point, fine: bool) -> f32 {
        let d = match self.orientation {
            Orientation::Horizontal => to.x - from.x,
            Orientation::Vertical => from.y - to.y,
        };
        let k = if fine { FINE_RATIO } else { 1.0 };
        d / self.travel(bounds) * self.span() * k
    }
}

#[derive(Debug, Default)]
struct State {
    dragging: bool,
    last_cursor: Option<Point>,
    drag_value: f32,
    modifiers: keyboard::Modifiers,
    last_press: Option<Instant>,
    hovered: bool,
}

/// 見た目の状態(Figma の State)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Default,
    Hover,
    Active,
    Fine,
    Disabled,
}

impl<'a, Message: Clone, Renderer: renderer::Renderer> Widget<Message, Theme, Renderer> for Fader<'a, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        match self.orientation {
            Orientation::Horizontal => Size::new(self.length, Length::Fixed(comp::FADER_THUMB_LONG)),
            Orientation::Vertical => Size::new(Length::Fixed(comp::FADER_THUMB_LONG), self.length),
        }
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let s = <Self as Widget<Message, Theme, Renderer>>::size(self);
        layout::atomic(limits, s.width, s.height)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let hovered = cursor.is_over(bounds);
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        let Some(on_change) = &self.on_change else {
            return;
        };

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                if state.modifiers.shift() != m.shift() && state.dragging {
                    shell.request_redraw();
                }
                state.modifiers = *m;
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(p) = cursor.position_over(bounds) {
                    let now = Instant::now();
                    let double = state
                        .last_press
                        .is_some_and(|t| now.duration_since(t) <= Duration::from_millis(DOUBLE_CLICK_MS));
                    state.last_press = Some(now);
                    if double {
                        if let Some(d) = self.default {
                            shell.publish(on_change(d));
                        }
                        state.last_press = None;
                        shell.capture_event();
                        return;
                    }
                    state.dragging = true;
                    state.last_cursor = Some(p);
                    // Shift のときは飛ばずに今の値から動かす。通常は押した位置へ飛ぶ
                    let thumb = self.center(bounds, self.ratio(self.value));
                    let on_thumb = match self.orientation {
                        Orientation::Horizontal => (p.x - thumb.x).abs() <= comp::FADER_THUMB_SHORT,
                        Orientation::Vertical => (p.y - thumb.y).abs() <= comp::FADER_THUMB_SHORT,
                    };
                    state.drag_value = if state.modifiers.shift() || on_thumb {
                        self.value
                    } else {
                        let v = self.locate(bounds, p);
                        shell.publish(on_change(v));
                        v
                    };
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                if let Some(last) = state.last_cursor {
                    let d = self.delta(bounds, last, *position, state.modifiers.shift());
                    state.drag_value = self.clamp(state.drag_value + d);
                    state.last_cursor = Some(*position);
                    shell.publish(on_change(state.drag_value));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                state.last_cursor = None;
                if let Some(m) = self.on_release.clone() {
                    shell.publish(m);
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if hovered => {
                // Shift+ホイールを横の送りとして届ける環境があるので、縦が 0 なら横を使う
                let notches = match delta {
                    mouse::ScrollDelta::Lines { x, y } => {
                        if *y != 0.0 {
                            *y
                        } else {
                            *x
                        }
                    }
                    mouse::ScrollDelta::Pixels { x, y } => {
                        if *y != 0.0 {
                            y.signum()
                        } else {
                            x.signum()
                        }
                    }
                };
                let step = if state.modifiers.shift() { WHEEL_STEP_FINE } else { WHEEL_STEP };
                let v = self.clamp(self.value + notches * step * self.span());
                shell.publish(on_change(v));
                shell.capture_event();
            }
            Event::Window(window::Event::RedrawRequested(_)) => {}
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let look = if self.on_change.is_none() {
            Look::Disabled
        } else if state.dragging && state.modifiers.shift() {
            Look::Fine
        } else if state.dragging {
            Look::Active
        } else if state.hovered {
            Look::Hover
        } else {
            Look::Default
        };

        let fill_color = match look {
            Look::Default | Look::Hover => color::ACCENT_DEFAULT,
            Look::Active => color::ACCENT_HOVER,
            Look::Fine => color::CUE_DEFAULT,
            Look::Disabled => color::BORDER_EMPHASIZED,
        };
        let (thumb_color, thumb_border, thumb_shadow) = match look {
            Look::Default => (color::CONTROL_THUMB, rounded(dim::RADIUS_INNER), Shadow::default()),
            Look::Hover => (color::CONTROL_THUMB, outline(color::BORDER_FOCUS, dim::BORDER_WIDTH, dim::RADIUS_INNER), Shadow::default()),
            Look::Active => (color::CONTROL_THUMB, rounded(dim::RADIUS_INNER), effect::GLOW_ACCENT),
            Look::Fine => (color::CUE_DEFAULT, rounded(dim::RADIUS_INNER), effect::GLOW_CUE),
            Look::Disabled => (color::BACKGROUND_MUTED, rounded(dim::RADIUS_INNER), Shadow::default()),
        };

        let t = comp::FADER_TRACK;
        let c = self.center(bounds, self.ratio(self.value));
        let (track, fill, thumb) = match self.orientation {
            Orientation::Horizontal => (
                Rectangle::new(Point::new(bounds.x, bounds.center_y() - t / 2.0), Size::new(bounds.width, t)),
                Rectangle::new(Point::new(bounds.x, bounds.center_y() - t / 2.0), Size::new(c.x - bounds.x, t)),
                Rectangle::new(
                    Point::new(c.x - comp::FADER_THUMB_SHORT / 2.0, c.y - comp::FADER_THUMB_LONG / 2.0),
                    Size::new(comp::FADER_THUMB_SHORT, comp::FADER_THUMB_LONG),
                ),
            ),
            Orientation::Vertical => (
                Rectangle::new(Point::new(bounds.center_x() - t / 2.0, bounds.y), Size::new(t, bounds.height)),
                Rectangle::new(Point::new(bounds.center_x() - t / 2.0, c.y), Size::new(t, bounds.y + bounds.height - c.y)),
                Rectangle::new(
                    Point::new(c.x - comp::FADER_THUMB_LONG / 2.0, c.y - comp::FADER_THUMB_SHORT / 2.0),
                    Size::new(comp::FADER_THUMB_LONG, comp::FADER_THUMB_SHORT),
                ),
            ),
        };

        quad(renderer, track, rounded(comp::FADER_TRACK_RADIUS), Shadow::default(), color::BACKGROUND_MUTED);
        quad(renderer, fill, rounded(comp::FADER_TRACK_RADIUS), Shadow::default(), fill_color);

        if let Some(d) = self.default {
            if (d - self.value).abs() > f32::EPSILON * self.span().abs().max(1.0) {
                let m = self.center(bounds, self.ratio(d));
                let marker = match self.orientation {
                    Orientation::Horizontal => Rectangle::new(
                        Point::new(m.x - comp::FADER_MARKER_SHORT / 2.0, m.y - comp::FADER_MARKER_LONG / 2.0),
                        Size::new(comp::FADER_MARKER_SHORT, comp::FADER_MARKER_LONG),
                    ),
                    Orientation::Vertical => Rectangle::new(
                        Point::new(m.x - comp::FADER_MARKER_LONG / 2.0, m.y - comp::FADER_MARKER_SHORT / 2.0),
                        Size::new(comp::FADER_MARKER_LONG, comp::FADER_MARKER_SHORT),
                    ),
                };
                quad(renderer, marker, Border::default(), Shadow::default(), color::TEXT_TERTIARY);
            }
        }

        quad(renderer, thumb, thumb_border, thumb_shadow, thumb_color);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if self.on_change.is_none() {
            mouse::Interaction::default()
        } else if state.dragging || cursor.is_over(layout.bounds()) {
            match self.orientation {
                Orientation::Horizontal => mouse::Interaction::ResizingHorizontally,
                Orientation::Vertical => mouse::Interaction::ResizingVertically,
            }
        } else {
            mouse::Interaction::default()
        }
    }
}

fn quad<R: renderer::Renderer>(r: &mut R, bounds: Rectangle, border: Border, shadow: Shadow, c: Color) {
    r.fill_quad(renderer::Quad { bounds, border, shadow, ..renderer::Quad::default() }, Background::Color(c));
}

impl<'a, Message: Clone + 'a, Renderer: renderer::Renderer + 'a> From<Fader<'a, Message>>
    for Element<'a, Message, Theme, Renderer>
{
    fn from(f: Fader<'a, Message>) -> Self {
        Element::new(f)
    }
}
