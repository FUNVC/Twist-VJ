//! ギャラリーの中身。Figma の「09 コンポーネント一覧」と見比べるため、状態ごとに並べる。
//! 部品は実際に操作できる(フェーダー・つまみ・スイッチ・トグル・入力欄・選択・ボタン)。

use iced::widget::{column, container, row, scrollable, text::IntoFragment, Column, Space};
use iced::{Alignment, Element, Length};
use ui_kit::widget::{self as w, BadgeState, BlendMode, Confidence, KeyState, LevelState, Orientation, Side, Tone, Variant};
use ui_kit::{color, dim, icon, text};

pub const WIDTH: f32 = 1600.0;
pub const HEIGHT: f32 = 1000.0;

/// ギャラリーの見本の幅(Figma の Panel Header / Parameter Row の見本と同じ)
const SAMPLE_WIDTH: f32 = 320.0;

#[derive(Debug)]
pub struct State {
    h_fader: f32,
    v_fader: f32,
    opacity: f32,
    knob: f32,
    toggle: bool,
    link: Side,
    mode: Side,
    bpm: String,
    blend: BlendMode,
    tab: usize,
    presses: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            h_fader: 0.6,
            v_fader: 0.6,
            opacity: 0.6,
            knob: 42.0,
            toggle: true,
            link: Side::A,
            mode: Side::A,
            bpm: "174.00".into(),
            blend: BlendMode::Normal,
            tab: 0,
            presses: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    HFader(f32),
    VFader(f32),
    Opacity(f32),
    Knob(f32),
    Toggle,
    Link(Side),
    Mode(Side),
    Bpm(String),
    Blend(BlendMode),
    Tab(usize),
    Press,
}

impl State {
    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::HFader(v) => self.h_fader = v,
            Msg::VFader(v) => self.v_fader = v,
            Msg::Opacity(v) => self.opacity = v,
            Msg::Knob(v) => self.knob = v,
            Msg::Toggle => self.toggle = !self.toggle,
            Msg::Link(s) => self.link = s,
            Msg::Mode(s) => self.mode = s,
            Msg::Bpm(s) => self.bpm = s,
            Msg::Blend(b) => self.blend = b,
            Msg::Tab(i) => self.tab = i,
            Msg::Press => self.presses += 1,
        }
    }
}

fn section<'a>(title: impl IntoFragment<'a>, body: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    column![text::HEADING.colored(title, color::TEXT_PRIMARY), body.into()]
        .spacing(dim::SPACING_8)
        .into()
}

fn caption<'a>(s: impl IntoFragment<'a>) -> Element<'a, Msg> {
    text::CAPTION.colored(s, color::TEXT_TERTIARY).into()
}

fn labeled<'a>(label: &'a str, e: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    column![e.into(), caption(label)].spacing(dim::SPACING_4).into()
}

pub fn view(s: &State) -> Element<'_, Msg> {
    // Button:4種 × 状態(Focus は style 関数で表す。ホバー・押下はマウスで確かめる)
    let variants = [Variant::Primary, Variant::Secondary, Variant::Ghost, Variant::Danger];
    let buttons = Column::with_children(variants.map(|v| {
        row![
            w::button("ボタン", v).on_press(Msg::Press),
            w::button("ボタン", v).on_press(Msg::Press).style(w::button_style(v, true)),
            w::button("ボタン", v),
            w::icon_button(icon::PLUS, "追加", v).on_press(Msg::Press),
        ]
        .spacing(dim::SPACING_16)
        .into()
    }))
    .spacing(dim::SPACING_12);
    let buttons = column![buttons, caption("通常 / Focus / 無効 / アイコンつき(ホバー・押下はマウスで)")].spacing(dim::SPACING_8);

    let badges = row![
        w::badge("LIVE", Tone::Live, true),
        w::badge("CUE", Tone::Cue, true),
        w::badge("SYNC", Tone::Accent, true),
        w::badge("MIDI", Tone::Success, true),
        w::badge("DROP", Tone::Warning, true),
        w::badge("4/4", Tone::Neutral, true),
    ]
    .spacing(dim::SPACING_16);

    let toggles = row![
        labeled("操作できる", w::toggle(s.toggle, Some(Msg::Toggle))),
        labeled("On 無効", w::toggle::<Msg>(true, None)),
        labeled("Off 無効", w::toggle::<Msg>(false, None)),
    ]
    .spacing(dim::SPACING_24);

    let faders = row![
        labeled("横(初期値 0.6)", w::fader(0.0..=1.0, s.h_fader, Orientation::Horizontal).default_value(0.6).on_change(Msg::HFader)),
        labeled("初期値と違う", w::fader(0.0..=1.0, 0.6, Orientation::Horizontal).default_value(1.0).on_change(Msg::HFader)),
        labeled("無効", w::fader::<Msg>(0.0..=1.0, 0.6, Orientation::Horizontal)),
        labeled("縦", w::fader(0.0..=1.0, s.v_fader, Orientation::Vertical).default_value(0.6).on_change(Msg::VFader)),
        labeled("縦・無効", w::fader::<Msg>(0.0..=1.0, 0.6, Orientation::Vertical)),
    ]
    .spacing(dim::SPACING_32)
    .align_y(Alignment::Start);
    let faders = column![faders, caption("Shift+ドラッグで微調整(cue 色)、ダブルクリックで初期値、ホバー中ホイールで増減")].spacing(dim::SPACING_8);

    let knobs = row![
        labeled("操作できる(初期値 0)", Element::from(w::knob(-200.0..=200.0, s.knob).unit("ms").default_value(0.0).on_change(Msg::Knob))),
        labeled("初期値と同じ", Element::from(w::knob(-200.0..=200.0, 0.0).unit("ms").default_value(0.0).on_change(Msg::Knob))),
        labeled("無効", Element::from(w::knob::<Msg>(-200.0..=200.0, 42.0).unit("ms"))),
    ]
    .spacing(dim::SPACING_32);

    let number_fields = row![
        w::number_field(&s.bpm, "BPM", Some(Msg::Bpm), None),
        w::number_field(&s.bpm, "BPM", None::<fn(String) -> Msg>, None),
    ]
    .spacing(dim::SPACING_16);

    let tabs = row![
        w::tab("レイヤー", s.tab == 0).on_press(Msg::Tab(0)),
        w::tab("ライブラリ", s.tab == 1).on_press(Msg::Tab(1)),
        w::tab("設定", s.tab == 2).on_press(Msg::Tab(2)),
    ];

    let header = container(w::panel_header("LAYERS", Some("4".into()), Some(("+ 追加", Msg::Press))))
        .width(Length::Fixed(SAMPLE_WIDTH));

    let param = container(w::parameter_row(
        "Opacity",
        w::fader(0.0..=1.0, s.opacity, Orientation::Horizontal).default_value(1.0).on_change(Msg::Opacity),
        ui_kit::numeric::fixed(s.opacity as f64, 2),
    ))
    .width(Length::Fixed(SAMPLE_WIDTH));

    let left = column![
        section("Button", buttons),
        section("Badge", badges),
        section("Toggle", toggles),
        section("Fader", faders),
        section("Knob", knobs),
        section("Number Field", number_fields),
        section("Tab", tabs),
    ]
    .spacing(dim::SPACING_24)
    .width(Length::FillPortion(1));

    // 右列:この製品専用の部品
    let keycaps = row![
        w::keycap("Space", KeyState::Normal),
        w::keycap("Space", KeyState::Emphasized),
        w::keycap("Space", KeyState::Pressed),
    ]
    .spacing(dim::SPACING_16);
    let hints = row![
        w::key_hint("R", "再ロック", KeyState::Normal),
        w::key_hint("Enter", "確定", KeyState::Emphasized),
        w::key_hint("Space", "再ロック", KeyState::Pressed),
    ]
    .spacing(dim::SPACING_24);
    let key_buttons = row![
        w::key_button("Space", "再ロック", KeyState::Normal).on_press(Msg::Press),
        w::key_button("Space", "再ロック", KeyState::Emphasized).on_press(Msg::Press),
        w::key_button("Space", "再ロック", KeyState::Pressed).on_press(Msg::Press),
        w::key_button("Space", "再ロック", KeyState::Normal),
    ]
    .spacing(dim::SPACING_16);
    let states = [
        BadgeState::Listening,
        BadgeState::Checking,
        BadgeState::Pending,
        BadgeState::Locked,
        BadgeState::Releasing,
        BadgeState::Unanalyzed,
        BadgeState::Analyzing,
        BadgeState::Done,
        BadgeState::Failed,
    ];
    let badges = row(states.map(w::state_badge)).spacing(dim::SPACING_12);
    let meters = column![
        w::level_meter(0.0, None, LevelState::Silent),
        w::level_meter(0.65, Some(-12.0), LevelState::Ok),
        w::level_meter(1.0, Some(0.0), LevelState::Clip),
    ]
    .spacing(dim::SPACING_12);
    let confidence = row![
        w::confidence_meter(Confidence::Low),
        w::confidence_meter(Confidence::Mid),
        w::confidence_meter(Confidence::High),
    ]
    .spacing(dim::SPACING_24);
    let segmented = column![
        row![
            w::segmented("常に表示", "MVがないときだけ", s.link, Some(Msg::Link)),
            w::segmented("自動", "確認待ち", s.mode, Some(Msg::Mode)),
        ]
        .spacing(dim::SPACING_16),
        row![
            w::segmented::<Msg>("常に表示", "MVがないときだけ", Side::A, None),
            w::segmented::<Msg>("常に表示", "MVがないときだけ", Side::B, None),
        ]
        .spacing(dim::SPACING_16),
    ]
    .spacing(dim::SPACING_12);
    let blend = w::blend_select(s.blend, Msg::Blend);
    let icon_row = |part: &[icon::Icon]| {
        row(part.iter().map(|i| {
            column![icon::view(*i, dim::SIZE_ICON_MD, color::TEXT_SECONDARY)]
                .align_x(Alignment::Center)
                .into()
        }))
        .spacing(dim::SPACING_16)
    };
    let (first, second) = icon::ALL.split_at(16);
    let icons = column![icon_row(first), icon_row(second)].spacing(dim::SPACING_16);
    let numbers = column![
        text::MONO_METER.colored("+3.0%", color::TEXT_PRIMARY),
        w::number("+40\u{00a0}ms  \u{2212}12\u{00a0}dB  174.00  0123456789", color::TEXT_SECONDARY),
    ]
    .spacing(dim::SPACING_4);

    let right = column![
        section("Keycap", keycaps),
        section("Key Hint", hints),
        section("Key Button", key_buttons),
        section("State Badge", badges),
        section("Level Meter", meters),
        section("Confidence Meter", confidence),
        section("Segmented Switch", segmented),
        section("Blend Select", blend),
        section("Icons(31)", icons),
        section("数値(等幅数字)", numbers),
        row![section("Panel Header", header), section("Parameter Row", param)].spacing(dim::SPACING_24),
        caption(format!("ボタンを押した回数:{}", s.presses)),
    ]
    .spacing(dim::SPACING_24)
    .width(Length::FillPortion(1));

    scrollable(
        container(row![left, Space::new().width(Length::Fixed(dim::SPACING_48)), right])
            .padding(dim::SPACING_32)
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}
