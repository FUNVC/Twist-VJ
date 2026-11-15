//! Knob(つまみ)。Figma 2019:147。canvas で円弧を描く。
//!
//! 縦ドラッグで増減、Shift+ドラッグで微調整(値の桁が1つ増え、cue 色)、ダブルクリックで初期値、
//! ホバー中ホイールで増減。初期値と違うときは値を text/accent にし、溝の外に初期値の点を出す。

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use iced::widget::canvas::{self, path::Arc, Frame, Geometry, Path, Stroke};
use iced::widget::Action;
use iced::{alignment, keyboard, mouse, Element, Event, Length, Pixels, Point, Radians, Rectangle, Renderer, Theme};

use super::interaction::{DOUBLE_CLICK_MS, FINE_RATIO, KNOB_DRAG_RANGE, WHEEL_STEP, WHEEL_STEP_FINE};
use crate::{color, comp, numeric, text};

/// つまみ。[`knob`] で作り、`Element` に変換して使う。
pub struct Knob<'a, Message> {
    value: f32,
    range: RangeInclusive<f32>,
    default: Option<f32>,
    unit: &'a str,
    decimals: usize,
    on_change: Option<Box<dyn Fn(f32) -> Message + 'a>>,
}

/// つまみを作る。`on_change` を渡さないと無効。
pub fn knob<'a, Message>(range: RangeInclusive<f32>, value: f32) -> Knob<'a, Message> {
    Knob { value, range, default: None, unit: "", decimals: 0, on_change: None }
}

impl<'a, Message> Knob<'a, Message> {
    /// 値が変わったとき
    pub fn on_change(mut self, f: impl Fn(f32) -> Message + 'a) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }
    /// 初期値
    pub fn default_value(mut self, v: f32) -> Self {
        self.default = Some(v);
        self
    }
    /// 単位(`ms` など)
    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = unit;
        self
    }
    /// 小数点以下の桁(微調整中はこれに1足して出す)
    pub fn decimals(mut self, d: usize) -> Self {
        self.decimals = d;
        self
    }

    fn span(&self) -> f32 {
        self.range.end() - self.range.start()
    }
    fn ratio(&self, v: f32) -> f32 {
        if self.span() <= 0.0 { 0.0 } else { ((v - self.range.start()) / self.span()).clamp(0.0, 1.0) }
    }
    fn clamp(&self, v: f32) -> f32 {
        v.clamp(*self.range.start(), *self.range.end())
    }
    fn modified(&self) -> bool {
        self.default.is_some_and(|d| (d - self.value).abs() > f32::EPSILON * self.span().abs().max(1.0))
    }
    fn label(&self, v: f32, fine: bool) -> String {
        let d = if fine { self.decimals + 1 } else { self.decimals };
        numeric::with_unit(&numeric::signed(v as f64, d), self.unit)
    }
}

/// つまみの状態
#[derive(Debug, Default)]
pub struct KnobState {
    dragging: bool,
    last: Option<Point>,
    drag_value: f32,
    modifiers: keyboard::Modifiers,
    last_press: Option<Instant>,
    hovered: bool,
}

impl<'a, Message> canvas::Program<Message> for Knob<'a, Message> {
    type State = KnobState;

    fn update(&self, state: &mut KnobState, event: &Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Action<Message>> {
        let hovered = cursor.is_over(bounds);
        let mut redraw = hovered != state.hovered;
        state.hovered = hovered;
        let on_change = self.on_change.as_ref()?;
        let action = match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                redraw |= state.dragging && m.shift() != state.modifiers.shift();
                state.modifiers = *m;
                None
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if hovered => {
                let now = Instant::now();
                let double = state.last_press.is_some_and(|t| now.duration_since(t) <= Duration::from_millis(DOUBLE_CLICK_MS));
                state.last_press = Some(now);
                if double {
                    state.last_press = None;
                    self.default.map(|d| Action::publish(on_change(d)).and_capture())
                } else {
                    state.dragging = true;
                    state.last = cursor.position();
                    state.drag_value = self.value;
                    Some(Action::request_redraw().and_capture())
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                let last = state.last.unwrap_or(*position);
                let k = if state.modifiers.shift() { FINE_RATIO } else { 1.0 };
                state.drag_value = self.clamp(state.drag_value + (last.y - position.y) / KNOB_DRAG_RANGE * self.span() * k);
                state.last = Some(*position);
                Some(Action::publish(on_change(state.drag_value)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                Some(Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if hovered => {
                let n = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => y.signum(),
                };
                let step = if state.modifiers.shift() { WHEEL_STEP_FINE } else { WHEEL_STEP };
                Some(Action::publish(on_change(self.clamp(self.value + n * step * self.span()))).and_capture())
            }
            _ => None,
        };
        action.or(redraw.then(Action::request_redraw))
    }

    fn draw(&self, state: &KnobState, renderer: &Renderer, _theme: &Theme, bounds: Rectangle, _cursor: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let disabled = self.on_change.is_none();
        let fine = state.dragging && state.modifiers.shift();
        let alpha = if disabled { comp::OPACITY_DISABLED_KNOB } else { 1.0 };

        let (track, arc, pointer, value_color) = if disabled {
            (color::BACKGROUND_MUTED, color::BACKGROUND_MUTED, color::TEXT_DISABLED, color::TEXT_DISABLED)
        } else if fine {
            (color::BORDER_EMPHASIZED, color::CUE_DEFAULT, color::CONTROL_THUMB, color::CUE_DEFAULT)
        } else if state.dragging {
            (color::BORDER_EMPHASIZED, color::ACCENT_HOVER, color::CONTROL_THUMB, color::TEXT_PRIMARY)
        } else if state.hovered {
            (color::BORDER_EMPHASIZED, color::ACCENT_HOVER, color::CONTROL_THUMB, color::TEXT_PRIMARY)
        } else if self.modified() {
            (color::BACKGROUND_MUTED, color::ACCENT_DEFAULT, color::CONTROL_THUMB, color::TEXT_ACCENT)
        } else {
            (color::BACKGROUND_MUTED, color::ACCENT_DEFAULT, color::CONTROL_THUMB, color::TEXT_SECONDARY)
        };

        let center = Point::new(bounds.width / 2.0, comp::KNOB_MARKER + comp::KNOB_SIZE / 2.0);
        let r = (comp::KNOB_SIZE - comp::KNOB_RING) / 2.0;
        let sweep = comp::KNOB_SWEEP_DEG.to_radians();
        let start = std::f32::consts::FRAC_PI_2 + (std::f32::consts::TAU - sweep) / 2.0;
        let angle = |ratio: f32| start + sweep * ratio;
        let ring = |from: f32, to: f32| {
            Path::new(|b| b.arc(Arc { center, radius: r, start_angle: Radians(from), end_angle: Radians(to) }))
        };
        let stroke = |c: iced::Color| Stroke::default().with_color(c.scale_alpha(alpha)).with_width(comp::KNOB_RING);

        frame.stroke(&ring(start, start + sweep), stroke(track));
        let a = angle(self.ratio(self.value));
        if a > start {
            frame.stroke(&ring(start, a), stroke(arc));
        }
        frame.fill(&Path::circle(center, comp::KNOB_BODY / 2.0), color::BACKGROUND_RAISED.scale_alpha(alpha));
        let outer = comp::KNOB_BODY / 2.0 - comp::KNOB_POINTER_WIDTH / 2.0;
        let inner = outer - comp::KNOB_POINTER_LENGTH;
        let dir = |rad: f32| Point::new(center.x + rad * a.cos(), center.y + rad * a.sin());
        frame.stroke(
            &Path::line(dir(inner), dir(outer)),
            Stroke::default().with_color(pointer.scale_alpha(alpha)).with_width(comp::KNOB_POINTER_WIDTH),
        );
        if self.modified() && !disabled {
            let da = angle(self.ratio(self.default.unwrap_or_default()));
            let mr = comp::KNOB_SIZE / 2.0 + comp::KNOB_MARKER / 2.0;
            frame.fill(
                &Path::circle(Point::new(center.x + mr * da.cos(), center.y + mr * da.sin()), comp::KNOB_MARKER / 2.0),
                color::TEXT_TERTIARY,
            );
        }

        let mut y = comp::KNOB_MARKER + comp::KNOB_SIZE + comp::KNOB_GAP;
        let line = |content: String, style: crate::TextStyle, c: iced::Color, y: f32| canvas::Text {
            content,
            position: Point::new(center.x, y),
            color: c.scale_alpha(alpha),
            size: Pixels(style.size),
            line_height: iced::widget::text::LineHeight::Absolute(Pixels(style.line_height)),
            font: style.font,
            align_x: iced::widget::text::Alignment::Center,
            align_y: alignment::Vertical::Top,
            ..canvas::Text::default()
        };
        let shown = if state.dragging { state.drag_value } else { self.value };
        frame.fill_text(line(self.label(shown, fine), text::MONO_CAPTION, value_color, y));
        y += text::MONO_CAPTION.line_height;
        if fine {
            frame.fill_text(line("Shift 微調整".into(), text::CAPTION, color::CUE_DEFAULT, y));
        } else if self.modified() && !disabled {
            let d = self.default.unwrap_or_default();
            frame.fill_text(line(format!("初期値 {}", numeric::with_unit(&numeric::fixed(d as f64, self.decimals), self.unit)), text::CAPTION, color::TEXT_TERTIARY, y));
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(&self, state: &KnobState, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        if self.on_change.is_some() && (state.dragging || cursor.is_over(bounds)) {
            mouse::Interaction::ResizingVertically
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a, Message: 'a> From<Knob<'a, Message>> for Element<'a, Message> {
    fn from(k: Knob<'a, Message>) -> Self {
        let h = comp::KNOB_MARKER + comp::KNOB_SIZE + comp::KNOB_GAP + text::MONO_CAPTION.line_height + text::CAPTION.line_height;
        canvas::Canvas::new(k).width(Length::Fixed(comp::KNOB_WIDTH)).height(Length::Fixed(h)).into()
    }
}
