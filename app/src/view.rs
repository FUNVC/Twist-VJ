//! 画面。部品は ui-kit のウィジェットを使う(009 で差し替えた)。
use crate::bg::Conn;
use crate::tokens::{color as c, dim, text as ts};
use crate::{file_stem, App, Msg};
use iced::widget::{button, center, column, container, image, mouse_area, opaque, pick_list, row, scrollable, space, stack, text, text_input, tooltip};
use ui_kit::widget::{self as w, BadgeState, BlendMode, Confidence, KeyState, LevelState, Orientation, Tone, Variant};
use iced::{border, Alignment, Background, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};

pub const UI_FONT: Font = ui_kit::font::UI;
pub const MONO: Font = ui_kit::font::MONO;
const BOLD: Font = Font { weight: iced::font::Weight::Bold, ..UI_FONT };
const MONO_BOLD: Font = Font { weight: iced::font::Weight::Bold, ..MONO };

type El<'a> = Element<'a, Msg>;

/// 音声入力の一覧の先頭(選ぶと「既定の入力」= 名前を保存しない)
pub const DEFAULT_INPUT: &str = "既定の入力";

fn ellipsize(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>())
    }
}

pub fn theme() -> Theme {
    ui_kit::theme()
}

fn t<'a>(s: impl text::IntoFragment<'a>, size: f32, col: Color) -> text::Text<'a> {
    text(s).size(size).color(col)
}
fn mono<'a>(s: impl text::IntoFragment<'a>, size: f32, col: Color) -> text::Text<'a> {
    text(s).size(size).color(col).font(MONO)
}

fn boxed(bg: Color, border_col: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: border_col, width: if border_col.a > 0.0 { 1.0 } else { 0.0 }, radius: radius.into() },
        ..Default::default()
    }
}

fn glow(bg: Color, border_col: Color, radius: f32, glow_col: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: border_col, width: 2.0, radius: radius.into() },
        shadow: Shadow { color: glow_col.scale_alpha(0.5), offset: Vector::ZERO, blur_radius: 10.0 },
        ..Default::default()
    }
}

fn panel<'a>(content: impl Into<El<'a>>) -> container::Container<'a, Msg> {
    container(content).style(boxed(c::BACKGROUND_PANEL, c::BORDER_SUBTLE, dim::RADIUS_PANEL))
}

fn keycap<'a>(k: &'a str, emph: bool) -> El<'a> {
    w::keycap(k, if emph { KeyState::Emphasized } else { KeyState::Normal })
}

/// キーが見えるボタン。押した瞬間に効く。使えないときも消さずに薄く残す
fn key_button<'a>(key: &'a str, label: &'a str, msg: Option<Msg>, emph: bool, flash: bool, h: f32) -> El<'a> {
    let state = if flash { KeyState::Pressed } else if emph { KeyState::Emphasized } else { KeyState::Normal };
    w::key_button(key, label, state).height(h).on_press_maybe(msg).into()
}

fn small_button<'a>(label: impl text::IntoFragment<'a>, msg: Msg) -> El<'a> {
    w::button(label, Variant::Secondary).height(dim::SIZE_CONTROL_SM).padding([0, 10]).on_press(msg).into()
}

fn small_button_maybe<'a>(label: impl text::IntoFragment<'a>, msg: Option<Msg>, variant: Variant) -> El<'a> {
    w::button(label, variant).height(dim::SIZE_CONTROL_SM).padding([0, 10]).on_press_maybe(msg).into()
}

/// 012:押した瞬間(mouse down)に効くキーつきボタン。タップ・拍の頭は離した時刻ではなく押した時刻が大事なので、
/// iced のボタン(離したときに効く)を使わずに組む。見た目は Key Button にそろえる
fn press_key<'a>(key: &'a str, label: &'a str, msg: Option<Msg>, flash: bool, h: f32) -> El<'a> {
    let enabled = msg.is_some();
    let st = if flash { KeyState::Pressed } else { KeyState::Normal };
    let fg = if enabled { c::TEXT_PRIMARY } else { c::TEXT_DISABLED };
    let mut inner = row![].spacing(dim::SPACING_8).align_y(Alignment::Center);
    if !key.is_empty() {
        inner = inner.push(w::keycap(key, st));
    }
    inner = inner.push(t(label, ts::LABEL, fg).font(BOLD));
    let (bg, bd) = if flash { (c::ACCENT_MUTED, c::ACCENT_DEFAULT) } else if enabled { (c::BACKGROUND_RAISED, c::BORDER_DEFAULT) } else { (c::BACKGROUND_SURFACE, c::BORDER_SUBTLE) };
    let b = container(inner).padding([0.0, dim::SPACING_12]).height(h).align_y(Alignment::Center).style(boxed(bg, bd, dim::RADIUS_ELEMENT));
    let mut ma = mouse_area(b);
    if let Some(m) = msg {
        ma = ma.on_press(m).interaction(iced::mouse::Interaction::Pointer);
    }
    ma.into()
}

/// 2択・3択の切り替え。どの言葉も常に見せる
fn segmented<'a>(opts: &[(&'a str, Msg, bool)], enabled: bool) -> El<'a> {
    let labels: Vec<String> = opts.iter().map(|(l, _, _)| l.to_string()).collect();
    let sel = opts.iter().position(|(_, _, s)| *s);
    let msgs: Vec<Msg> = opts.iter().map(|(_, m, _)| m.clone()).collect();
    w::segmented_options(labels, sel, enabled.then_some(move |i: usize| msgs[i].clone()))
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn state_badge<'a>(state: &str) -> El<'a> {
    let b = match state {
        "listening" => BadgeState::Listening,
        "checking" => BadgeState::Checking,
        "pending" => BadgeState::Pending,
        "locked" => BadgeState::Locked,
        "releasing" => BadgeState::Releasing,
        _ => {
            // 未接続・不明は部品にないので文字で出す
            let label = if state.is_empty() { "— 未接続" } else { "? 不明" };
            return container(t(label, ts::LABEL, c::TEXT_DISABLED).font(BOLD)).padding([2, 8]).style(boxed(c::BACKGROUND_RAISED, c::BORDER_DEFAULT, dim::RADIUS_INNER)).into();
        }
    };
    w::state_badge(b)
}

fn bar<'a>(frac: f32, fg: Color, h: f32) -> El<'a> {
    let frac = frac.clamp(0.0, 1.0);
    let fill: El<'a> = if frac > 0.001 {
        container(space()).width(Length::FillPortion(((frac * 1000.0) as u16).max(1))).height(h).style(boxed(fg, Color::TRANSPARENT, h / 2.0)).into()
    } else {
        space().width(0).into()
    };
    let rest: El<'a> = if frac < 0.999 { space().width(Length::FillPortion((((1.0 - frac) * 1000.0) as u16).max(1))).into() } else { space().width(0).into() };
    container(row![fill, rest]).width(Length::Fill).height(h).style(boxed(c::METER_TRACK, Color::TRANSPARENT, h / 2.0)).into()
}

/// 入力レベル(ui-kit の Level Meter)。照合の側から行が来ていないときは言葉を足す
fn level_meter<'a>(db: Option<f64>, alive: bool) -> El<'a> {
    let state = match db {
        None => LevelState::Silent,
        Some(d) if d < -55.0 => LevelState::Silent,
        Some(d) if d > -1.0 => LevelState::Clip,
        _ => LevelState::Ok,
    };
    let level = db.map(|d| ((d + 60.0) / 60.0) as f32).unwrap_or(0.0);
    let shown = db.filter(|d| *d > -90.0).map(|d| d as f32);
    let mut r = row![w::level_meter(level, shown, state)].spacing(8).align_y(Alignment::Center);
    if !alive {
        r = r.push(t("照合なし", ts::CAPTION, c::DANGER_DEFAULT).font(BOLD));
    }
    r.into()
}

fn conf_meter<'a>(conf: Option<f64>) -> El<'a> {
    match conf.unwrap_or(0.0) {
        v if v >= 40.0 => w::confidence_meter(Confidence::High),
        v if v >= 25.0 => w::confidence_meter(Confidence::Mid),
        v if v > 0.0 => w::confidence_meter(Confidence::Low),
        _ => t("確信度 —", ts::CAPTION, c::TEXT_TERTIARY).into(),
    }
}

/// 011:組み立ての回数と時間を数え、描画の回数を数える部品を重ねる
pub fn view(app: &App) -> El<'_> {
    let t0 = std::time::Instant::now();
    let root = view_main(app);
    crate::perf::VIEWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    crate::perf::VIEW_US.fetch_add(t0.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    let mut layers = stack![root];
    if let Some(p) = &app.eagle_picker {
        layers = layers.push(eagle_picker(app, p));
    }
    layers.push(crate::perf::DrawCounter).into()
}

fn view_main(app: &App) -> El<'_> {
    let top = topbar(app);
    let left: El = if app.first_run() { onboarding(app) } else { layers(app) };
    let side_w = if app.win_width < 1500.0 { dim::SIZE_SIDE_COLUMN_MIN } else { dim::SIZE_SIDE_COLUMN };
    // 設定パネルは右の列に開く(画面全体を覆わない。自動照合パネルは見えたまま)
    let right = if app.settings_open {
        column![settings(app), match_panel(app)].spacing(8).width(side_w)
    } else {
        column![preview(app), match_panel(app), library(app)].spacing(8).width(side_w)
    };
    let mut main = row![container(left).width(Length::Fill).height(Length::Fill)].spacing(8);
    main = main.push(scrollable(right).height(Length::Fill));
    let bottom: El = if app.closing { close_bar() } else { keyhints(app) };
    let mut body = column![top].spacing(0);
    if let Some(b) = tempo_strip(app) {
        body = body.push(b);
    }
    if let Some(b) = alert_strip(app) {
        body = body.push(b);
    }
    body = body.push(container(main).padding(8).height(Length::Fill)).push(bottom);
    container(body).width(Length::Fill).height(Length::Fill).style(boxed(c::BACKGROUND_APP, Color::TRANSPARENT, 0.0)).into()
}

/// 012:この幅より狭いとき、トップバーを詰める(1366 幅でも収まるように)
const TOPBAR_COMPACT_WIDTH: f32 = 1700.0;
/// 012:この幅以上なら、テンポの補正のボタンをトップバーに並べる(狭いときは「補正」で開く帯に入れる)
const TEMPO_INLINE_WIDTH: f32 = 1880.0;

fn topbar(app: &App) -> El<'_> {
    let narrow = app.win_width < TOPBAR_COMPACT_WIDTH;
    let name = text_input("セット名", &app.set.name).on_input(Msg::SetName).size(ts::HEADING).font(BOLD).width(if narrow { 130 } else { 180 }).padding([2, 6]).style(|th: &Theme, st| {
        let mut s = text_input::default(th, st);
        s.background = Background::Color(Color::TRANSPARENT);
        s.border = Border { color: Color::TRANSPARENT, width: 0.0, radius: 4.0.into() };
        s.value = c::TEXT_PRIMARY;
        s
    });
    // 012:狭いときは「保存済み」を出さない(未保存のときだけ出す)
    let saved = if app.dirty { t("● 未保存", ts::CAPTION, c::WARNING_DEFAULT) } else { t(if narrow { "" } else { "保存済み" }, ts::CAPTION, c::TEXT_TERTIARY) };
    let (meter, out): (El, El) = match &app.st {
        Some(s) => {
            let o = &s.output;
            let disp = o.display.map(|d| if narrow { format!("D{d}") } else { format!("ディスプレイ {}", d) }).unwrap_or_else(|| "出力先なし".into());
            let fps = o.fps.map(|f| format!("{:.0} fps", f)).unwrap_or_default();
            let ok = o.display.is_some() && o.width > 0;
            let badge = if ok {
                container(mono(if narrow { format!("● {fps}") } else { format!("● 出力中 {fps}") }, ts::CAPTION, c::SUCCESS_DEFAULT)).padding([2, 6]).style(boxed(c::SUCCESS_MUTED, Color::TRANSPARENT, 4.0))
            } else {
                container(mono("✕ 出力なし", ts::CAPTION, c::DANGER_DEFAULT)).padding([2, 6]).style(boxed(c::DANGER_MUTED, Color::TRANSPARENT, 4.0))
            };
            let fsw = if o.fullscreen { "全画面" } else { "窓" };
            (
                level_meter(s.matcher.level_db, s.matcher.alive),
                row![t("▭", ts::BODY, c::TEXT_SECONDARY), t(format!("{disp} · {}×{} · {fsw}", o.width, o.height), ts::CAPTION, c::TEXT_SECONDARY), badge].spacing(8).align_y(Alignment::Center).into(),
            )
        }
        None => (level_meter(None, true), t("出力: —", ts::CAPTION, c::TEXT_DISABLED).into()),
    };
    let (conn_label, conn_col) = match &app.conn {
        Conn::Connected if app.st.is_some() => (if narrow { "接続中" } else { "エンジン接続中" }, c::SUCCESS_DEFAULT),
        Conn::Connected => ("エンジン応答待ち", c::WARNING_DEFAULT),
        Conn::Starting => ("エンジン起動中…", c::WARNING_DEFAULT),
        Conn::Connecting => ("エンジンへ接続中…", c::WARNING_DEFAULT),
        Conn::Exited(_) => ("エンジン終了 → 起動し直し中", c::DANGER_DEFAULT),
        Conn::Failed(_) => ("エンジン起動できず", c::DANGER_DEFAULT),
        Conn::Stopped => ("エンジン停止中", c::TEXT_TERTIARY),
    };
    let fake = if app.args.fake { t("偽のエンジン", ts::CAPTION, c::WARNING_DEFAULT) } else { t("", ts::CAPTION, c::TEXT_TERTIARY) };
    let (input_name, input_warn) = app.input_info();
    let input_col = if input_warn.is_some() { c::WARNING_DEFAULT } else { c::TEXT_SECONDARY };
    // 狭いときは入力の名前を出さない(困ったときは知らせの帯に出る。設定パネルにもある)
    let input_chars = if app.win_width >= TEMPO_INLINE_WIDTH { 22 } else if !narrow { 34 } else if app.win_width >= 1500.0 { 16 } else { 0 };
    let input: El = if input_chars == 0 { space().width(0).into() } else { t(format!("入力: {}", ellipsize(&input_name, input_chars)), ts::CAPTION, input_col).into() };
    let bar = row![
        name,
        saved,
        sep(),
        meter,
        input,
        sep(),
        tempo_cluster(app),
        sep(),
        out,
        space().width(Length::Fill),
        load_badge(app),
        fake,
        t(format!("● {conn_label}"), ts::CAPTION, conn_col),
        key_button("F2", "設定", Some(Msg::ToggleSettings), app.settings_open, false, dim::SIZE_CONTROL_MD),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    container(bar).padding([0, 12]).height(dim::SIZE_TOPBAR).align_y(Alignment::Center).width(Length::Fill).style(boxed(c::BACKGROUND_PANEL, c::BORDER_SUBTLE, 0.0)).into()
}

// ───────── 012 マスターテンポ ─────────

/// テンポの出どころの言葉と色
fn tempo_source(src: &str) -> (&'static str, Tone, Color) {
    match src {
        "manual" => ("manual", Tone::Cue, c::CUE_DEFAULT),
        "hold" => ("hold", Tone::Warning, c::WARNING_DEFAULT),
        _ => ("auto", Tone::Accent, c::ACCENT_DEFAULT),
    }
}

/// トップバーの BPM の塊:拍の点滅・BPM・auto/hold/manual・確信度(低・中のときだけ)・TAP・補正
fn tempo_cluster(app: &App) -> El<'_> {
    let Some(tp) = app.st.as_ref().and_then(|s| s.tempo.as_ref()) else {
        // 古いエンジン(v1.1 を知らない)・未接続
        let label = if app.connected() { "BPM —(このエンジンは拍に未対応)" } else { "BPM —" };
        return t(label, ts::CAPTION, c::TEXT_DISABLED).into();
    };
    let connected = app.connected();
    let on = |m: Msg| connected.then_some(m);
    let fl = |k: &str| app.key_flash.as_ref().is_some_and(|(kk, t)| *kk == k && t.elapsed().as_millis() < 150);
    let (src, tone, lit) = tempo_source(&tp.source);
    let conf = tp.detected_conf;
    let conf_el: El = match conf {
        // 確信度が高いときは何も出さない(静かな画面)。低い・中くらいのときだけ出す
        Some(v) if tp.source != "manual" && v < crate::protocol::TEMPO_CONF_LOW => w::confidence_meter(Confidence::Low),
        Some(v) if tp.source != "manual" && v < crate::protocol::TEMPO_CONF_HIGH => w::confidence_meter(Confidence::Mid),
        _ => space().width(0).into(),
    };
    // 倍・半分を当てているとき(約束にない項目 `scale`。B のエンジンが出す)
    let scale = tp.scale.filter(|k| (k - 1.0).abs() > 0.01);
    let scale_txt = scale.map(|k| if k > 1.0 { format!("×{k:.0}") } else { format!("÷{:.0}", 1.0 / k) });
    let scale_el: El = match &scale_txt {
        Some(s) => mono(s.clone(), ts::CAPTION, c::TEXT_ACCENT).font(MONO_BOLD).into(),
        None => space().width(0).into(),
    };
    let f1 = |v: Option<f64>| v.map(|x| format!("{x:.1}")).unwrap_or("—".into());
    let detail = column![
        t("マスターテンポ", ts::CAPTION, c::TEXT_SECONDARY).font(BOLD),
        mono(format!("いま {:.1} BPM({src})・拍 {}", tp.bpm, tp.beat_count as i64), ts::CAPTION, c::TEXT_PRIMARY),
        mono(format!("解析 {} BPM・確信度 {}{}", f1(tp.detected_bpm), tp.detected_conf.map(|x| format!("{x:.2}")).unwrap_or("—".into()), scale_txt.as_deref().map(|s| format!("・解析に {s} をかけている")).unwrap_or_default()), ts::CAPTION, c::TEXT_PRIMARY),
        t(
            match tp.source.as_str() {
                "manual" => "manual:タップや補正で決めた値。解析の値では変わりません。「自動」で解析に戻します",
                "hold" => "hold:解析が取れないので、最後のテンポのまま進めています",
                _ => "auto:マイクの音の解析に合わせています",
            },
            ts::CAPTION,
            c::TEXT_SECONDARY
        ),
    ]
    .spacing(2);
    let tip = container(detail).padding(8).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_DEFAULT, dim::RADIUS_INNER));
    let readout = row![
        crate::beat::light(dim::SPACING_12, lit, c::METER_TRACK, c::TEXT_DISABLED),
        mono(format!("{:5.1}", tp.bpm), ts::TITLE, c::TEXT_PRIMARY).font(MONO_BOLD),
        t("BPM", ts::CAPTION, c::TEXT_TERTIARY),
        w::badge(src, tone, false),
        scale_el,
        conf_el,
    ]
    .spacing(dim::SPACING_6)
    .align_y(Alignment::Center);
    let mut r = row![tooltip(readout, tip, tooltip::Position::Bottom), press_key("T", "TAP", on(Msg::Tap), fl("T"), dim::SIZE_CONTROL_SM)].spacing(dim::SPACING_8).align_y(Alignment::Center);
    if app.win_width >= TEMPO_INLINE_WIDTH {
        r = r.push(tempo_adjust(app));
    } else {
        r = r.push(small_button_maybe(if app.tempo_open { "補正 ▴" } else { "補正 ▾" }, Some(Msg::ToggleTempoPanel), if app.tempo_open { Variant::Primary } else { Variant::Secondary }));
    }
    r.into()
}

/// BPM の補正のボタン(−1 / +1、÷2 / ×2、拍の頭、自動に戻す)
fn tempo_adjust(app: &App) -> El<'_> {
    let connected = app.connected() && app.engine_sequences();
    let on = |m: Msg| connected.then_some(m);
    let fl = |k: &str| app.key_flash.as_ref().is_some_and(|(kk, t)| *kk == k && t.elapsed().as_millis() < 150);
    let manual = app.st.as_ref().and_then(|s| s.tempo.as_ref()).is_some_and(|t| t.source == "manual");
    let tip = |el: El<'static>, s: &'static str| -> El<'static> {
        tooltip(el, container(t(s, ts::CAPTION, c::TEXT_PRIMARY)).padding([2, 6]).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_DEFAULT, dim::RADIUS_INNER)), tooltip::Position::Bottom).into()
    };
    row![
        small_button_maybe("−1", on(Msg::BpmAdjust(-1.0)), Variant::Secondary),
        small_button_maybe("+1", on(Msg::BpmAdjust(1.0)), Variant::Secondary),
        tip(small_button_maybe("÷2", on(Msg::TempoScale(0.5)), Variant::Secondary), "解析が倍のテンポを拾ったとき(auto のまま)"),
        tip(small_button_maybe("×2", on(Msg::TempoScale(2.0)), Variant::Secondary), "解析が半分のテンポを拾ったとき(auto のまま)"),
        tip(press_key("", "拍の頭", on(Msg::BeatResync), fl("beat"), dim::SIZE_CONTROL_SM), "押した瞬間を拍の頭にする(BPM は変えない)"),
        tip(small_button_maybe("自動", on(Msg::TempoAuto), if manual { Variant::Primary } else { Variant::Secondary }), "解析の値に戻す(倍・半分も元に戻す)"),
    ]
    .spacing(dim::SPACING_4)
    .align_y(Alignment::Center)
    .into()
}

/// 狭い画面で「補正」を押したときの帯(トップバーのすぐ下。画面を覆わない)
fn tempo_strip(app: &App) -> Option<El<'_>> {
    if !app.tempo_open || app.win_width >= TEMPO_INLINE_WIDTH {
        return None;
    }
    let tp = app.st.as_ref().and_then(|s| s.tempo.as_ref())?;
    let info = format!(
        "解析 {} BPM・確信度 {}",
        tp.detected_bpm.map(|x| format!("{x:.1}")).unwrap_or("—".into()),
        tp.detected_conf.map(|x| format!("{x:.2}")).unwrap_or("—".into())
    );
    let r = row![
        t("テンポの補正", ts::CAPTION, c::TEXT_SECONDARY).font(BOLD),
        tempo_adjust(app),
        mono(info, ts::CAPTION, c::TEXT_TERTIARY),
        space().width(Length::Fill),
        small_button("閉じる ▴", Msg::ToggleTempoPanel),
    ]
    .spacing(dim::SPACING_12)
    .align_y(Alignment::Center);
    Some(container(r).padding([4, 12]).width(Length::Fill).style(boxed(c::BACKGROUND_PANEL, c::BORDER_SUBTLE, 0.0)).into())
}

/// 011:負荷。エンジンのフレームが間に合っているか、デコードが追いついているか。正常なら目立たせない。
/// 乗せると数字(フレームの間隔・処理時間・遅れの回数、操作画面の描き直しの回数)を出す
fn load_badge(app: &App) -> El<'_> {
    use crate::protocol::Load;
    let Some(o) = app.st.as_ref().map(|s| &s.output) else { return space().width(0).into() };
    let late = o.late_frames_10s.unwrap_or(0);
    let stalls = o.decode_stalls_10s.unwrap_or(0);
    let (label, fg, bg) = match o.load() {
        Load::Unknown => return space().width(0).into(),
        // 012:狭いときは、正常なら出さない(トップバーに BPM を入れるため)
        Load::Ok if app.win_width < TOPBAR_COMPACT_WIDTH => return space().width(0).into(),
        Load::Ok => (format!("負荷 {:.1}ms", o.work_ms_p95.unwrap_or(0.0)), c::TEXT_TERTIARY, Color::TRANSPARENT),
        Load::Warn => (format!("⚠ 負荷 遅れ {late}・デコード待ち {stalls}/10秒"), c::WARNING_DEFAULT, c::WARNING_MUTED),
        Load::Bad => (format!("✕ 負荷 遅れ {late}・デコード待ち {stalls}/10秒"), c::DANGER_DEFAULT, c::DANGER_MUTED),
    };
    let f1 = |v: Option<f64>| v.map(|x| format!("{x:.1}")).unwrap_or("—".into());
    let p = &app.perf;
    let detail = column![
        t("出力(エンジン)の直近 10 秒", ts::CAPTION, c::TEXT_SECONDARY).font(BOLD),
        mono(format!("フレームの間隔  中央 {} / 95% {} / 最大 {} ms", f1(o.frame_ms_p50), f1(o.frame_ms_p95), f1(o.frame_ms_max)), ts::CAPTION, c::TEXT_PRIMARY),
        mono(format!("1 フレームの処理 中央 {} / 95% {} / 最大 {} ms", f1(o.work_ms_p50), f1(o.work_ms_p95), f1(o.work_ms_max)), ts::CAPTION, c::TEXT_PRIMARY),
        mono(format!("間に合わない {late} 回(起動から {})", o.late_frames.unwrap_or(0)), ts::CAPTION, c::TEXT_PRIMARY),
        mono(format!("デコード待ち(同じ絵) {stalls} 回(起動から {})", o.decode_stalls.unwrap_or(0)), ts::CAPTION, c::TEXT_PRIMARY),
        mono(format!("画面 {} Hz・出力の窓 {}", o.refresh_hz.map(|x| format!("{x:.0}")).unwrap_or("—".into()), match (o.focused, o.minimized) { (_, Some(true)) => "最小化", (Some(true), _) => "前面", _ => "前面でない" }), ts::CAPTION, c::TEXT_SECONDARY),
        t("操作画面", ts::CAPTION, c::TEXT_SECONDARY).font(BOLD),
        mono(format!("描き直し {:.1} 回/秒(state {:.1}・プレビュー {:.1})", p.draws, p.states, p.previews), ts::CAPTION, c::TEXT_PRIMARY),
    ]
    .spacing(2);
    let tip = container(detail).padding(8).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_DEFAULT, dim::RADIUS_INNER));
    let badge = container(mono(label, ts::CAPTION, fg)).padding([2, 6]).style(boxed(bg, Color::TRANSPARENT, 4.0));
    tooltip(badge, tip, tooltip::Position::Bottom).into()
}

fn sep<'a>() -> El<'a> {
    container(space()).width(1).height(18).style(boxed(c::BORDER_DEFAULT, Color::TRANSPARENT, 0.0)).into()
}

fn alert_strip(app: &App) -> Option<El<'_>> {
    let mut items: Vec<(String, Color, Color)> = vec![];
    if let Some((e, _)) = &app.error {
        items.push((format!("⚠ {e}"), c::DANGER_DEFAULT, c::DANGER_MUTED));
    }
    if app.ffmpeg_missing {
        let msg = if cfg!(target_os = "macos") {
            "✕ FFmpeg が見つかりません。ターミナルで brew install ffmpeg を実行してから、このアプリを開き直してください".to_string()
        } else {
            format!("✕ FFmpeg が見つかりません: {}", app.paths.ffmpeg.display())
        };
        items.push((msg, c::DANGER_DEFAULT, c::DANGER_MUTED));
    }
    let (input_name, input_warn) = app.input_info();
    if let Some(w) = input_warn {
        items.push((w, c::WARNING_DEFAULT, c::WARNING_MUTED));
    }
    let lib_empty = !app.args.fake && !app.lib.building && !app.lib.loading && app.lib_songs == 0 && app.cfg.has_mv();
    if lib_empty {
        let why = if app.lib.files.is_empty() {
            format!("MV のフォルダ「{}」に動画が見つかりません。F2 → MV のフォルダ で動画の入ったフォルダを選んでください", app.cfg.mv_label())
        } else {
            format!("MV のフォルダに動画が {} 本あります。F2 → 「照合データを作り直す」を押してください", app.lib.files.len())
        };
        items.push((format!("✕ 照合データが 0 曲です(曲を当てられません)。{why}"), c::DANGER_DEFAULT, c::DANGER_MUTED));
    }
    if let Some(s) = &app.st {
        if !s.matcher.alive {
            let why = if lib_empty {
                "照合データが 0 曲です".to_string()
            } else {
                let last = &app.matcher_last;
                if last.is_empty() { "照合の側のログ(matcher.log)を確かめてください".into() } else { format!("照合の側の最後のログ: {}", ellipsize(&last, 120)) }
            };
            items.push((format!("⚠ 照合の側から行が届いていません。映像は汎用素材で続きます。{why}。直らなければ F2 → 「適用して起動し直す」"), c::DANGER_DEFAULT, c::DANGER_MUTED));
        } else if let Some(t0) = app.silent_since.filter(|t| t.elapsed().as_secs() >= 5) {
            items.push((
                format!(
                    "⚠ 入力「{}」から音が入っていません({} 秒)。ミキサーの出力・ケーブル・オーディオインターフェースのゲインを確かめる。{}別の入力なら F2 → 音声入力 で選び、「適用して起動し直す」",
                    ellipsize(&input_name, 40),
                    t0.elapsed().as_secs(),
                    // macOS はマイクが許可されていなくてもエラーにせず、無音を渡す
                    if cfg!(target_os = "macos") { "システム設定 → プライバシーとセキュリティ → マイク で許可されているかも確かめる。" } else { "" }
                ),
                c::WARNING_DEFAULT,
                c::WARNING_MUTED,
            ));
        }
        if s.output.display.is_none() {
            items.push(("▭ 出力先のディスプレイがありません(F2 → 出力先を選ぶ)".into(), c::DANGER_DEFAULT, c::DANGER_MUTED));
        }
        if let Some(f) = &s.mat.file {
            if app.is_missing(f) {
                items.push((format!("✕ MV のファイルが見つかりません: {f}"), c::DANGER_DEFAULT, c::DANGER_MUTED));
            }
        }
    }
    if app.lib.building {
        items.push((format!("⟳ 照合データを作っています {} / {}(映像はそのまま)", app.lib.done(), app.lib.total), c::CUE_DEFAULT, c::CUE_MUTED));
    }
    if let Some((n, _)) = &app.notice {
        items.push((n.clone(), c::TEXT_ACCENT, c::ACCENT_SUBTLE));
    }
    if items.is_empty() {
        return None;
    }
    let mut col = column![].spacing(2);
    for (s, fg, bg) in items {
        col = col.push(container(t(s, ts::LABEL, fg)).padding([4, 12]).width(Length::Fill).style(boxed(bg, Color::TRANSPARENT, 0.0)));
    }
    Some(col.into())
}

fn keyhints(app: &App) -> El<'_> {
    let pending = app.match_state() == "pending";
    let fl = |k: &str| app.key_flash.as_ref().is_some_and(|(kk, t)| *kk == k && t.elapsed().as_millis() < 200);
    let hint = |k: &'static str, label: &'static str, emph: bool| -> El<'static> { w::key_hint(k, label, if emph { KeyState::Emphasized } else { KeyState::Normal }) };
    let mut r = row![].spacing(16).align_y(Alignment::Center);
    if pending {
        r = r.push(hint("Enter", "確定", true)).push(hint("Esc", "却下", true));
    }
    // 012:T(タップ)・O(on/off)を足した。狭いときは言葉を短くする
    let short = app.win_width < 1700.0;
    let l = |long: &'static str, brief: &'static str| if short { brief } else { long };
    r = r
        .push(hint("Space", l("クリップを起動", "起動"), false))
        .push(hint("O", "on/off", fl("O")))
        .push(hint("X", l("クリップを外す", "外す"), false))
        .push(hint("S", l("レイヤーを停止", "停止"), fl("S")))
        .push(hint("T", "タップ", fl("T")))
        .push(hint("R", "再ロック", fl("R")))
        .push(hint("[ ]", l("ナッジ −/+(Shift で 1ms)", "ナッジ"), fl("[") || fl("]")))
        .push(hint("\\", l("ナッジを 0 に", "ナッジ 0"), false))
        .push(hint("Del", "MVを下げる", fl("Del")))
        .push(hint("↑ ↓", "遅延補正", false))
        .push(hint("I", l("再解析の間隔", "再解析"), false))
        .push(hint("M", l("切り替えモード", "モード"), false))
        .push(hint("F2", "設定", false));
    let target = match (&app.hover_layer, &app.hover_clip) {
        (_, Some((l, i))) => {
            let ln = app.set_layer(l).map(|x| x.name.clone()).unwrap_or_default();
            let cn = app.set_layer(l).and_then(|x| x.clips.get(*i)).map(|c| file_stem(&c.file)).unwrap_or_default();
            format!("{ln} › {cn}")
        }
        (Some(l), None) => app.set_layer(l).map(|x| x.name.clone()).unwrap_or_default(),
        _ => "—".into(),
    };
    r = r.push(space().width(Length::Fill)).push(t(if short { "対象:" } else { "キーの対象(ホバー中):" }, ts::CAPTION, c::TEXT_TERTIARY)).push(t(target, ts::CAPTION, c::FOCUS_HOVER_TARGET).font(BOLD));
    container(r).padding([0, 12]).height(dim::SIZE_KEYHINT_BAR).align_y(Alignment::Center).width(Length::Fill).style(boxed(c::BACKGROUND_PANEL, c::BORDER_SUBTLE, 0.0)).into()
}

fn close_bar<'a>() -> El<'a> {
    let r = row![
        t("画面を閉じます。映像(エンジン)はどうしますか?", ts::BODY, c::TEXT_PRIMARY).font(BOLD),
        space().width(Length::Fill),
        key_button("Enter", "映像を続けたまま閉じる", Some(Msg::CloseKeepEngine), true, false, dim::SIZE_CONTROL_MD),
        w::button("映像も止めて閉じる", Variant::Secondary).on_press(Msg::CloseStopEngine),
        key_button("Esc", "やめる", Some(Msg::CloseCancel), false, false, dim::SIZE_CONTROL_MD),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    container(r).padding([0, 12]).height(48).align_y(Alignment::Center).width(Length::Fill).style(glow(c::WARNING_MUTED, c::WARNING_DEFAULT, 0.0, c::WARNING_DEFAULT)).into()
}

// ───────── C 出力プレビュー ─────────

fn preview(app: &App) -> El<'_> {
    let header = row![
        t("出力プレビュー", ts::OVERLINE, c::TEXT_SECONDARY).font(BOLD),
        space().width(Length::Fill),
        mono(app.st.as_ref().map(|s| format!("{}×{} · {}", s.output.width, s.output.height, s.output.fps.map(|f| format!("{f:.0} fps")).unwrap_or("—".into()))).unwrap_or_default(), ts::CAPTION, c::TEXT_TERTIARY)
    ];
    let w = (if app.win_width < 1500.0 { dim::SIZE_SIDE_COLUMN_MIN } else { dim::SIZE_SIDE_COLUMN }) - 26.0;
    let h = w * 9.0 / 16.0;
    let inner: El = if let Some(f) = &app.preview_frame {
        // 011:同じテクスチャを書き換えて描く(届くたびに画像を作り直さない)
        iced::widget::Shader::new(crate::preview_gpu::Program { frame: f.clone() }).width(w).height(h).into()
    } else if let Some(p) = &app.preview {
        image(p.clone()).width(w).height(h).into()
    } else if app.cfg.preview_fps == 0 && app.st.is_some() {
        container(t("プレビューはオフ(F2 → 出力プレビュー)", ts::CAPTION, c::TEXT_DISABLED)).center(Length::Fill).into()
    } else {
        // プレビューの口(段階3)がまだないときは、いま出ているはずのものを文字とサムネで示す
        let st = app.match_state();
        let auto_thumb = app.st.as_ref().and_then(|s| s.mat.file.as_ref()).and_then(|f| app.thumbs.get(f));
        let msg = match (&app.st, st) {
            (None, _) => "エンジン未接続".to_string(),
            (Some(s), "locked") | (Some(s), "releasing") => format!("MV: {}", s.mat.song.clone().unwrap_or_default()),
            (Some(s), _) => {
                let g: Vec<String> = s.layers.iter().filter(|l| l.kind != "auto" && l.file.is_some() && l.link_factor > 0.0 && l.opacity > 0.0).map(|l| format!("{}: {}", l.name, file_stem(l.file.as_deref().unwrap_or("")))).collect();
                if g.is_empty() { "黒(何も出ていない)".into() } else { g.join(" / ") }
            }
        };
        let label = column![t(msg, ts::BODY, c::TEXT_SECONDARY), t("プレビュー映像を待っています", ts::CAPTION, c::TEXT_DISABLED)].spacing(4).align_x(Alignment::Center);
        match auto_thumb {
            Some(th) => stack![image(th.clone()).width(w).height(h).opacity(0.85_f32), container(label).center(Length::Fill)].into(),
            None => container(label).center(Length::Fill).into(),
        }
    };
    panel(column![header, container(inner).width(w).height(h).style(boxed(c::BACKGROUND_MONITOR, c::BORDER_DEFAULT, 4.0))].spacing(8)).padding(12).into()
}

// ───────── D 自動照合パネル ─────────

fn match_panel(app: &App) -> El<'_> {
    let st = app.st.as_ref();
    let m = st.map(|s| &s.mat);
    let state = app.match_state().to_string();
    let mode = m.and_then(|m| m.mode.clone()).unwrap_or_else(|| app.cfg.mode.clone());
    let connected = app.connected();
    let header = row![
        t("自動照合", ts::OVERLINE, c::TEXT_SECONDARY).font(BOLD),
        space().width(Length::Fill),
        keycap("M", false),
        segmented(&[("自動", Msg::SetMode("auto".into()), mode != "confirm"), ("確認待ち", Msg::SetMode("confirm".into()), mode == "confirm")], connected),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let song = m.and_then(|m| m.song.clone());
    let (title, sub) = match state.as_str() {
        "locked" => (song.clone().unwrap_or_default(), "MVを音に合わせて再生中".to_string()),
        "checking" => (song.clone().unwrap_or_else(|| "…".into()), "見つけた曲を確かめています".into()),
        "pending" => (song.clone().unwrap_or_default(), "確定(Enter)で出す / 却下(Esc)".into()),
        "releasing" => (song.clone().unwrap_or_default(), format!("汎用素材に戻っています{}", m.and_then(|m| m.fade_left).map(|f| format!("(あと {f:.1} 秒)")).unwrap_or_default())),
        "listening" => ("聴いています".into(), "ライブラリの曲は鳴っていません。汎用素材を流しています".into()),
        _ => ("エンジン未接続".into(), match &app.conn { Conn::Exited(e) | Conn::Failed(e) => e.clone(), _ => "接続を待っています(映像側は動き続けます)".into() }),
    };
    let thumb_w = 192.0;
    let thumb: El = match m.and_then(|m| m.file.as_ref()).and_then(|f| app.thumbs.get(f)) {
        Some(h) => image(h.clone()).width(thumb_w).height(108).opacity(if state == "releasing" { 0.4_f32 } else { 1.0 }).into(),
        None => {
            // 011:待機中の明滅はやめた(描き直しを続けないため)
            let pulse = if state == "listening" { 0.5 } else { 1.0 };
            let col = match state.as_str() { "locked" => c::STATE_LOCKED, "pending" => c::STATE_PENDING, _ => c::STATE_LISTENING };
            container(t(match state.as_str() { "locked" => "♪", "listening" => "◌", "pending" => "◆", "releasing" => "◐", _ => "—" }, 36.0, col.scale_alpha(0.4 + 0.6 * pulse)))
                .center(Length::Fixed(thumb_w))
                .height(108)
                .style(boxed(c::BACKGROUND_SURFACE, c::BORDER_DEFAULT, 6.0))
                .into()
        }
    };
    let hero = row![thumb, column![state_badge(&state), t(title, ts::TITLE, c::TEXT_PRIMARY).font(BOLD), t(sub, ts::CAPTION, c::TEXT_SECONDARY)].spacing(6)].spacing(12);

    let mut body = column![header, hero].spacing(12);

    if let Some(m) = m.filter(|_| matches!(state.as_str(), "locked" | "releasing" | "pending" | "checking")) {
        let pos = m.pos.unwrap_or(0.0);
        let dur = m.duration.unwrap_or(0.0);
        let left = (dur - pos).max(0.0);
        if dur > 0.0 && state != "pending" {
            let warn = left < 20.0;
            body = body.push(bar((pos / dur) as f32, if state == "releasing" { c::STATE_RELEASING } else { c::ACCENT_DEFAULT }, dim::SIZE_METER_HEIGHT));
            body = body.push(
                row![
                    mono(format!("{} / {}", fmt_time(pos), fmt_time(dur)), ts::MONO_VALUE, c::TEXT_SECONDARY),
                    space().width(Length::Fill),
                    t("MV残り", ts::CAPTION, c::TEXT_SECONDARY),
                    mono(fmt_time(left), ts::MONO_METER, if warn { c::WARNING_DEFAULT } else { c::TEXT_PRIMARY }).font(MONO_BOLD)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let speed = m.speed.map(|s| format!("{:+.1}%", (s - 1.0) * 100.0)).unwrap_or("—".into());
        let nudge = m.nudge_ms.unwrap_or(0.0);
        let stat = |label: &'static str, v: El<'static>| -> El<'static> { column![t(label, ts::CAPTION, c::TEXT_TERTIARY), v].spacing(2).into() };
        let mut details = row![
            stat("速度", mono(speed, ts::MONO_VALUE, c::TEXT_PRIMARY).into()),
            stat("確信度", conf_meter(m.conf)),
            stat("合わせ直し", mono(m.refined_ago.map(|x| format!("{x:.0}秒前")).unwrap_or("—".into()), ts::MONO_VALUE, c::TEXT_PRIMARY).into()),
            stat("次の再解析", mono(m.next_refine_in.map(|x| format!("{x:.0}秒後")).unwrap_or("オフ".into()), ts::MONO_VALUE, c::TEXT_PRIMARY).into()),
            stat("ナッジ", mono(format!("{:+.0} ms", nudge), ts::MONO_VALUE, if nudge.abs() < 0.5 { c::TEXT_DISABLED } else { c::TEXT_ACCENT }).into()),
        ]
        .spacing(20);
        if let Some(k) = m.key_shift.filter(|k| k.abs() > 0.01) {
            details = details.push(stat("Key Shift", mono(format!("{k:+.0}"), ts::MONO_VALUE, c::TEXT_PRIMARY).into()));
        }
        body = body.push(details);
        if m.correcting == Some(true) {
            body = body.push(t("⟳ ズレを直しています(速度を少し変えて追いついています)", ts::CAPTION, c::TEXT_TERTIARY));
        }
    }

    let fl = |k: &str| app.key_flash.as_ref().is_some_and(|(kk, t)| *kk == k && t.elapsed().as_millis() < 200);
    let on = |m: Msg| if connected { Some(m) } else { None };
    let mut ops = column![].spacing(8);
    if state == "pending" {
        ops = ops.push(row![key_button("Enter", "確定", on(Msg::Confirm), true, false, 48.0), key_button("Esc", "却下", on(Msg::Reject), false, false, 48.0)].spacing(8));
    }
    ops = ops.push(
        row![
            key_button("R", "再ロック", on(Msg::Relock).filter(|_| state == "locked"), false, fl("R"), dim::SIZE_CONTROL_MD),
            key_button("[", "ナッジ −", on(Msg::Nudge(-10)), false, fl("["), dim::SIZE_CONTROL_MD),
            key_button("]", "ナッジ +", on(Msg::Nudge(10)), false, fl("]"), dim::SIZE_CONTROL_MD),
            key_button("Del", "MVを下げる", on(Msg::Release).filter(|_| matches!(state.as_str(), "locked" | "checking" | "pending")), false, fl("Del"), dim::SIZE_CONTROL_MD),
        ]
        .spacing(8)
        .wrap()
        .vertical_spacing(8),
    );
    let lat = m.and_then(|m| m.latency_ms).map(|v| v.round() as i32).unwrap_or(app.cfg.latency_ms);
    let re = m.and_then(|m| m.reanalysis_sec).map(|v| v.round() as u32).unwrap_or(app.cfg.reanalysis_sec);
    ops = ops.push(
        row![
            t("遅延補正", ts::CAPTION, c::TEXT_TERTIARY),
            small_button("−", Msg::LatencyDelta(-5)),
            mono(format!("{lat:+} ms"), ts::MONO_VALUE, c::TEXT_PRIMARY),
            small_button("+", Msg::LatencyDelta(5)),
            keycap("↑↓", false),
            space().width(16),
            t("再解析", ts::CAPTION, c::TEXT_TERTIARY),
            segmented(
                &[("オフ", Msg::Reanalysis(0), re == 0), ("15秒", Msg::Reanalysis(15), re == 15), ("30秒", Msg::Reanalysis(30), re == 30)],
                connected
            ),
            keycap("I", false),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(6),
    );
    body = body.push(container(space()).height(1).width(Length::Fill).style(boxed(c::BORDER_SUBTLE, Color::TRANSPARENT, 0.0))).push(ops);

    let style: Box<dyn Fn(&Theme) -> container::Style> = match state.as_str() {
        "pending" => Box::new(glow(c::STATE_PENDING_MUTED, c::STATE_PENDING, dim::RADIUS_PANEL, c::STATE_PENDING)),
        "locked" => Box::new(boxed(c::BACKGROUND_PANEL, c::STATE_LOCKED.scale_alpha(0.35), dim::RADIUS_PANEL)),
        _ => Box::new(boxed(c::BACKGROUND_PANEL, c::BORDER_SUBTLE, dim::RADIUS_PANEL)),
    };
    container(body).padding(12).width(Length::Fill).style(move |th| style(th)).into()
}

// ───────── E ライブラリ ─────────

fn library(app: &App) -> El<'_> {
    let lib = &app.lib;
    let total = lib.files.len();
    let header = mouse_area(
        row![
            t(if app.cfg.library_open { "▾" } else { "▸" }, ts::BODY, c::TEXT_SECONDARY),
            t("ライブラリ", ts::OVERLINE, c::TEXT_SECONDARY).font(BOLD),
            keycap("L", false),
            space().width(Length::Fill),
            mono(format!("{} / {} 済み", lib.done(), total.max(lib.done())), ts::CAPTION, c::TEXT_SECONDARY),
            if lib.failed() > 0 { t(format!("失敗 {}", lib.failed()), ts::CAPTION, c::DANGER_DEFAULT) } else { t("", ts::CAPTION, c::DANGER_DEFAULT) },
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .on_press(Msg::ToggleLibrary)
    .interaction(iced::mouse::Interaction::Pointer);
    let mut col = column![header].spacing(6);
    if app.cfg.library_open {
        col = col.push(t(if app.cfg.has_mv() { format!("📁 {}", app.cfg.mv_label()) } else { "MV のフォルダが未設定(F2 → MV のフォルダ)".to_string() }, ts::CAPTION, c::TEXT_TERTIARY));
        if lib.loading {
            col = col.push(t(EAGLE_LOADING, ts::CAPTION, c::TEXT_TERTIARY));
        } else if app.cfg.has_mv() && total == 0 {
            col = col.push(t("✕ このフォルダに動画が見つかりません", ts::CAPTION, c::DANGER_DEFAULT).font(BOLD));
        }
        if lib.building {
            let frac = if lib.total > 0 { lib.items.len() as f32 / lib.total as f32 } else { 0.0 };
            col = col.push(bar(frac, c::CUE_DEFAULT, 4.0));
        }
        if !lib.message.is_empty() {
            col = col.push(t(lib.message.clone(), ts::CAPTION, c::TEXT_SECONDARY));
        }
        let locked_file = app.st.as_ref().filter(|s| s.mat.state == "locked").and_then(|s| s.mat.file.clone()).map(|f| crate::norm(&f));
        let mut list = column![].spacing(2);
        for f in lib.files.iter().take(400) {
            let it = lib.status_of(f);
            let is_locked = locked_file.as_deref() == Some(crate::norm(&f.to_string_lossy()).as_str());
            let (badge, col_b) = if is_locked {
                ("● ロック中", c::STATE_LOCKED)
            } else {
                match it.status.as_str() {
                    "done" => ("✓ 済み", c::SUCCESS_DEFAULT),
                    "failed" => ("✕ 失敗", c::DANGER_DEFAULT),
                    "analyzing" => ("⟳ 解析中", c::CUE_DEFAULT),
                    _ => ("◌ 未解析", c::TEXT_TERTIARY),
                }
            };
            let mut r = row![t(file_stem(&f.to_string_lossy()), ts::CAPTION, c::TEXT_PRIMARY).width(Length::Fill), t(badge, ts::CAPTION, col_b).font(BOLD)].spacing(8).align_y(Alignment::Center);
            if let Some(e) = &it.error {
                r = r.push(t(e.clone(), ts::CAPTION, c::DANGER_DEFAULT));
            }
            list = list.push(container(r).padding([4, 8]).style(boxed(if is_locked { c::STATE_LOCKED_MUTED } else { Color::TRANSPARENT }, Color::TRANSPARENT, 4.0)));
        }
        col = col.push(scrollable(list).height(Length::Fixed(220.0)));
    }
    panel(col).padding(12).width(Length::Fill).into()
}

// ───────── 設定パネル ─────────

fn settings(app: &App) -> El<'_> {
    let field = |label: &'static str, v: El<'static>| -> El<'static> { column![t(label, ts::LABEL, c::TEXT_SECONDARY).font(BOLD), v].spacing(6).into() };
    let path_text = |s: &str| -> El<'static> { t(if s.is_empty() { "(未設定)".to_string() } else { s.to_string() }, ts::CAPTION, c::TEXT_PRIMARY).into() };

    let displays: Vec<String> = if app.displays.is_empty() {
        (0..4).map(|i| format!("{i}: ディスプレイ {i}")).collect()
    } else {
        app.displays.iter().map(|d| format!("{}: {} ({}×{})", d.index, d.name.trim_start_matches("\\\\.\\"), d.width, d.height)).collect()
    };
    let sel_disp = displays.iter().find(|d| d.starts_with(&format!("{}:", app.cfg.display))).cloned();
    let def_name = app.devices.iter().find(|d| d.default).map(|d| d.name.clone());
    let def_label = match &def_name {
        Some(n) => format!("{DEFAULT_INPUT}({n})"),
        None => DEFAULT_INPUT.to_string(),
    };
    let mut devs = vec![def_label.clone()];
    devs.extend(app.devices.iter().map(|d| d.name.clone()));
    let sel_dev = if app.cfg.device.is_empty() { Some(def_label) } else { devs.iter().find(|d| **d == app.cfg.device).cloned().or(Some(format!("{}(見つかりません)", app.cfg.device))) };
    let (input_name, input_warn) = app.input_info();
    let dev_note: El = match (&app.devices_state, input_warn) {
        (Some(Err(e)), _) => t(format!("一覧を取れません: {e}"), ts::CAPTION, c::DANGER_DEFAULT).into(),
        (None, _) => t("一覧を取っています…", ts::CAPTION, c::TEXT_TERTIARY).into(),
        (_, Some(w)) => t(w, ts::CAPTION, c::WARNING_DEFAULT).into(),
        _ => t(format!("使用中: {input_name}"), ts::CAPTION, c::TEXT_TERTIARY).into(),
    };
    let lib = &app.lib;
    let n_files = lib.files.len();
    let mv_note: El = if !app.cfg.has_mv() {
        t("MV の入ったフォルダを選んでください(下の階層も探します)", ts::CAPTION, c::TEXT_TERTIARY).into()
    } else if lib.loading {
        t(EAGLE_LOADING, ts::CAPTION, c::TEXT_TERTIARY).into()
    } else if n_files == 0 {
        t("✕ このフォルダに動画が見つかりません", ts::CAPTION, c::DANGER_DEFAULT).font(BOLD).into()
    } else if lib.building {
        let done = lib.items.values().filter(|i| i.status != "analyzing").count();
        let total = if lib.total > 0 { lib.total } else { n_files };
        column![
            t(format!("動画 {n_files} 本 · 解析中 {done} / {total}"), ts::CAPTION, c::CUE_DEFAULT),
            bar(done as f32 / total.max(1) as f32, c::CUE_DEFAULT, 4.0)
        ]
        .spacing(4)
        .into()
    } else {
        let col = if app.lib_songs == 0 { c::DANGER_DEFAULT } else { c::TEXT_SECONDARY };
        t(format!("動画 {n_files} 本 · 照合データ {} 曲{}", app.lib_songs, if lib.failed() > 0 { format!(" · 失敗 {}", lib.failed()) } else { String::new() }), ts::CAPTION, col).into()
    };
    let gen_note: El = if app.cfg.generic_dir.is_empty() {
        t("未設定(MV がないときは黒)", ts::CAPTION, c::TEXT_TERTIARY).into()
    } else if app.generic_count == 0 {
        t("✕ このフォルダに動画が見つかりません(MV がないときは黒)", ts::CAPTION, c::DANGER_DEFAULT).font(BOLD).into()
    } else {
        t(format!("動画 {} 本", app.generic_count), ts::CAPTION, c::TEXT_SECONDARY).into()
    };

    let col = column![
        row![t("設定", ts::HEADING, c::TEXT_PRIMARY).font(BOLD), space().width(Length::Fill), key_button("F2", "閉じる", Some(Msg::ToggleSettings), false, false, dim::SIZE_CONTROL_SM)].align_y(Alignment::Center),
        field("出力先のディスプレイ", pick_list(displays, sel_disp, |s: String| Msg::SetDisplay(s.split(':').next().and_then(|x| x.trim().parse().ok()).unwrap_or(0))).text_size(ts::LABEL).width(Length::Fill).into()),
        segmented(&[("全画面", Msg::SetFullscreen(true), app.cfg.fullscreen), ("窓", Msg::SetFullscreen(false), !app.cfg.fullscreen)], true),
        field("音声入力", column![pick_list(devs, sel_dev, Msg::SetDevice).text_size(ts::LABEL).width(Length::Fill), dev_note, small_button("一覧を取り直す", Msg::RefreshDevices)].spacing(4).into()),
        field("MV のフォルダ(照合する動画)", column![path_text(&app.cfg.mv_label()), mv_note, mv_buttons(app).push(small_button("照合データを作り直す", Msg::RebuildLibrary))].spacing(4).into()),
        field("汎用素材のフォルダ(MV がないときに流す)", column![path_text(&app.cfg.generic_dir), gen_note, small_button("フォルダを選ぶ…", Msg::PickGenericDir)].spacing(4).into()),
        field("出力プレビュー(1 秒あたり)", column![
            segmented(&[("オフ", Msg::PreviewFps(0), app.cfg.preview_fps == 0), ("5", Msg::PreviewFps(5), app.cfg.preview_fps == 5), ("10", Msg::PreviewFps(10), app.cfg.preview_fps >= 10)], true),
            t("少ないほど操作画面が軽くなります(操作画面が前面でないときは 2、最小化中は止めます)", ts::CAPTION, c::TEXT_TERTIARY),
        ].spacing(4).into()),
        field("遅延補正", row![small_button("−5", Msg::LatencyDelta(-5)), mono(format!("{:+} ms", app.cfg.latency_ms), ts::MONO_VALUE, c::TEXT_PRIMARY), small_button("+5", Msg::LatencyDelta(5)), t("映像を前倒しする量", ts::CAPTION, c::TEXT_TERTIARY)].spacing(6).align_y(Alignment::Center).into()),
        field("セット", column![
            t(app.set_path.display().to_string(), ts::CAPTION, c::TEXT_TERTIARY),
            row![small_button(if cfg!(target_os = "macos") { "保存 (⌘S)" } else { "保存 (Ctrl+S)" }, Msg::SaveSet), small_button("読み込む…", Msg::LoadSet), small_button("別名で新しく", Msg::NewSet)].spacing(6)
        ].spacing(4).into()),
        container(space()).height(1).width(Length::Fill).style(boxed(c::BORDER_SUBTLE, Color::TRANSPARENT, 0.0)),
        field("エンジン", column![
            t("音声入力・汎用素材のフォルダは、起動し直すと反映されます", ts::CAPTION, c::TEXT_TERTIARY),
            row![small_button("適用して起動し直す", Msg::ApplyRestart), small_button("エンジンを止める", Msg::StopEngine)].spacing(6),
            t(format!("エンジン: {}", app.paths.player.display()), ts::CAPTION, if app.paths.player.is_file() { c::TEXT_TERTIARY } else { c::DANGER_DEFAULT }),
            t(format!("ログ: {}", crate::config::data_dir().display()), ts::CAPTION, c::TEXT_TERTIARY),
        ].spacing(4).into()),
    ]
    .spacing(16);
    container(col).padding(16).width(Length::Fill).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_EMPHASIZED, dim::RADIUS_PANEL)).into()
}

/// MV のフォルダの選び方。Eagle のライブラリが見つからなければ、Eagle のボタンは出さない
fn mv_buttons(app: &App) -> iced::widget::Row<'static, Msg> {
    let r = row![small_button("フォルダを選ぶ…", Msg::PickMvDir)].spacing(6);
    if app.eagle_libraries.is_empty() {
        r
    } else {
        r.push(small_button("Eagle から選ぶ…", Msg::OpenEagle))
    }
}

// ───────── Eagle のフォルダを選ぶ ─────────

const EAGLE_LOADING: &str = "Eagle のライブラリを読み込んでいます…";

fn eagle_picker<'a>(app: &'a App, p: &'a crate::EaglePicker) -> El<'a> {
    let mut selectable = false;
    let body: El = match &p.index {
        None => t(EAGLE_LOADING, ts::BODY, c::TEXT_SECONDARY).into(),
        Some(Err(e)) => t(e.clone(), ts::BODY, c::DANGER_DEFAULT).into(),
        Some(Ok(ix)) => {
            let mut list = column![].spacing(2);
            // 直接入っている動画がなくても、下の階層にあれば親として出す
            for f in ix.folders.iter().filter(|f| f.count(true) > 0) {
                let n = f.count(p.subfolders);
                let on = p.folder.as_deref() == Some(f.id.as_str());
                let ok = (1..=crate::eagle::MAX_VIDEOS).contains(&n);
                selectable |= on && ok;
                let fg = if ok { c::TEXT_PRIMARY } else { c::TEXT_TERTIARY };
                let mut r = row![space().width(f.depth as f32 * 16.0), t(f.name.as_str(), ts::BODY, fg).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
                if n > crate::eagle::MAX_VIDEOS {
                    r = r.push(t(format!("上限 {} 本を超えています", crate::eagle::MAX_VIDEOS), ts::CAPTION, c::WARNING_DEFAULT));
                }
                r = r.push(mono(format!("{n} 本"), ts::CAPTION, c::TEXT_SECONDARY));
                list = list.push(button(r).width(Length::Fill).padding([5, 8]).on_press_maybe(ok.then(|| Msg::EagleFolder(f.id.clone()))).style(move |_, st| button::Style {
                    background: Some(Background::Color(match st {
                        _ if on && ok => c::CUE_MUTED,
                        button::Status::Hovered | button::Status::Pressed => c::BACKGROUND_PANEL,
                        _ => Color::TRANSPARENT,
                    })),
                    border: Border { color: if on && ok { c::CUE_DEFAULT } else { Color::TRANSPARENT }, width: 1.0, radius: 4.0.into() },
                    ..Default::default()
                }));
            }
            scrollable(container(list).padding(Padding::ZERO.right(14))).height(Length::Fill).into()
        }
    };
    // 開き直したとき、選んであるフォルダが一覧の見えている範囲にないことがある
    let selected = match (&p.index, &p.folder) {
        (Some(Ok(ix)), Some(id)) => ix.folder(id).map(|f| format!("選択中: {}", f.path)).unwrap_or_default(),
        _ => String::new(),
    };
    let name = |l: &std::path::Path| file_stem(&l.to_string_lossy());
    let library: El = if app.eagle_libraries.len() > 1 {
        let names: Vec<String> = app.eagle_libraries.iter().map(|l| name(l)).collect();
        let libs = app.eagle_libraries.clone();
        let all = names.clone();
        pick_list(names, Some(name(&p.library)), move |s: String| Msg::EagleLibrary(libs[all.iter().position(|n| *n == s).unwrap_or(0)].clone())).text_size(ts::LABEL).into()
    } else {
        t(name(&p.library), ts::LABEL, c::TEXT_SECONDARY).into()
    };
    let content = column![
        row![t("Eagle のフォルダを選ぶ", ts::HEADING, c::TEXT_PRIMARY).font(BOLD), space().width(Length::Fill), library].spacing(8).align_y(Alignment::Center),
        container(body).height(Length::Fill),
        t(selected, ts::CAPTION, c::TEXT_SECONDARY),
        row![
            w::toggle(p.subfolders, Some(Msg::EagleSubfolders(!p.subfolders))),
            t("サブフォルダを含む", ts::LABEL, c::TEXT_PRIMARY),
            space().width(Length::Fill),
            small_button("キャンセル", Msg::CloseEagle),
            small_button_maybe("このフォルダを使う", selectable.then_some(Msg::UseEagleFolder), Variant::Primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(12);
    let dialog = container(opaque(container(content).padding(16).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_EMPHASIZED, dim::RADIUS_PANEL)))).max_width(640).max_height(720);
    opaque(mouse_area(center(dialog).padding(24).style(boxed(Color::BLACK.scale_alpha(0.6), Color::TRANSPARENT, 0.0))).on_press(Msg::CloseEagle))
}

// ───────── はじめて ─────────

fn onboarding(app: &App) -> El<'_> {
    let step = |n: &'static str, title: &'static str, desc: &'static str, action: El<'static>| -> El<'static> {
        row![
            container(mono(n, ts::HEADING, c::CUE_DEFAULT).font(MONO_BOLD)).center(32).style(boxed(c::CUE_MUTED, c::CUE_DEFAULT, 16.0)),
            column![t(title, ts::HEADING, c::TEXT_PRIMARY).font(BOLD), t(desc, ts::CAPTION, c::TEXT_SECONDARY), action].spacing(6)
        ]
        .spacing(12)
        .into()
    };
    let col = column![
        t("はじめに", ts::TITLE, c::TEXT_PRIMARY).font(BOLD),
        t("MV のフォルダを選ぶと、照合データを作って自動で動き始めます。", ts::BODY, c::TEXT_SECONDARY),
        step("1", "MV のフォルダを選ぶ", "ライブラリの曲の MV が入ったフォルダ。照合データを作ります(1 本あたり数秒)", mv_buttons(app).into()),
        step("2", "汎用素材のフォルダを選ぶ(任意)", "MV がない曲の間に流す動画。選ばなければ MV のフォルダを使います(Eagle から選んだときは黒)", small_button("フォルダを選ぶ…", Msg::PickGenericDir)),
        step("3", "出力先と音声入力を選ぶ", "F2 の設定パネルで。あとから変えられます", key_button("F2", "設定を開く", Some(Msg::ToggleSettings), false, false, dim::SIZE_CONTROL_MD)),
    ]
    .spacing(20)
    .max_width(640);
    panel(container(col).center(Length::Fill)).width(Length::Fill).height(Length::Fill).into()
}

// ───────── B レイヤースタック ─────────

fn layers(app: &App) -> El<'_> {
    let header = row![
        t("レイヤー", ts::OVERLINE, c::TEXT_SECONDARY).font(BOLD),
        t(if app.dragging.is_some() { "並べ替え中:置きたい行の上で離す" } else { "上の行ほど手前に重なる。左端のつまみをドラッグして並べ替え" }, ts::CAPTION, if app.dragging.is_some() { c::CUE_DEFAULT } else { c::TEXT_TERTIARY }),
        space().width(Length::Fill),
        small_button("+ レイヤーを追加", Msg::AddLayer),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let mut rows = column![].spacing(8);
    // 重ね順の逆(上の行が手前)
    let n = app.set.layers.len();
    for (i, l) in app.set.layers.iter().enumerate().rev() {
        rows = rows.push(layer_row(app, l, i, n));
    }
    let hint = t("動画・画像のファイルを行にドロップするとクリップになります。サムネイルを押すとそれだけを出します。下の ON/OFF で選んだものは拍ごとに順に出します(ホバー中は O)。右クリックでループの切り替え・外す(X)", ts::CAPTION, c::TEXT_TERTIARY);
    panel(column![header, scrollable(rows).height(Length::Fill), hint].spacing(12)).padding(12).width(Length::Fill).height(Length::Fill).into()
}

fn layer_row<'a>(app: &'a App, l: &'a crate::config::SetLayer, idx: usize, n: usize) -> El<'a> {
    let live = app.layer_state(&l.id);
    let is_auto = l.id == "auto";
    let col = c::CLIP_LABELS[l.color % 8];
    let hovered = app.hover_layer.as_deref() == Some(l.id.as_str());
    let opacity = app.opacity(&l.id);
    let link = live.map(|x| x.link.clone()).unwrap_or(l.link.clone());
    let hidden_by_link = live.is_some_and(|x| x.link_factor < 0.5 && x.kind != "auto" && x.file.is_some());
    let connected = app.connected();
    let blend = live.map(|x| x.blend.clone()).unwrap_or(l.blend.clone());

    let thumb_file = live.and_then(|x| x.file.clone());
    let thumb: El = match thumb_file.as_ref().and_then(|f| app.thumbs.get(f)) {
        Some(h) => image(h.clone()).width(64).height(36).opacity(if hidden_by_link { 0.3_f32 } else { 1.0 }).into(),
        None => container(t(if hidden_by_link { "⊘" } else if thumb_file.is_some() { "▶" } else { "空" }, ts::CAPTION, c::TEXT_TERTIARY)).center(Length::Fixed(64.0)).height(36).style(boxed(c::BACKGROUND_SURFACE, c::BORDER_DEFAULT, 4.0)).into(),
    };
    // エンジンが対応している合成だけ出す(制御プロトコルの set_blend)
    const BLENDS: [BlendMode; 4] = [BlendMode::Normal, BlendMode::Add, BlendMode::Screen, BlendMode::Multiply];
    let id = l.id.clone();
    let blend_pick = w::blend_select_of(&BLENDS, BlendMode::from_id(&blend).unwrap_or(BlendMode::Normal), move |b| Msg::Blend(id.clone(), b.id().to_string()));
    let id = l.id.clone();
    // ホイールで増減・Shift で微調整・ダブルクリックで 100%(ui-kit の Fader)
    let fader: El = w::fader(0.0..=1.0, opacity, Orientation::Horizontal).default_value(1.0).on_change(move |v| Msg::Opacity(id.clone(), v)).length(Length::Fill).into();
    let mut strip = column![
        row![
            thumb,
            column![
                t(l.name.clone(), ts::HEADING, c::TEXT_PRIMARY).font(BOLD),
                t(
                    if is_auto { "照合エンジンが入れる(選べません)".to_string() } else if hidden_by_link { "連動で非表示(MV再生中)".into() } else { thumb_file.as_deref().map(file_stem).unwrap_or("何も入っていない".into()) },
                    ts::CAPTION,
                    if hidden_by_link { c::STATE_LOCKED } else { c::TEXT_TERTIARY }
                )
            ]
            .spacing(2)
            .width(Length::Fill),
            blend_pick,
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(6);
    if !is_auto {
        let a = l.id.clone();
        let b = l.id.clone();
        strip = strip.push(
            row![
                segmented(&[("常に表示", Msg::Link(a, "always".into()), link == "always"), ("MVがないときだけ", Msg::Link(b, "when_no_match".into()), link == "when_no_match")], true),
                space().width(Length::Fill),
                small_button("■ 停止", Msg::StopLayer(l.id.clone())),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        // 012:切り替えの速さ。on が 2 つ以上のときだけ意味があるので、それ以外は控えめ(無効の見た目)にする
        let n_on = l.clips.iter().filter(|c| c.on).count();
        let active = n_on >= 2;
        let step = l.step();
        let opts: Vec<(&str, Msg, bool)> = crate::config::STEP_CHOICES
            .iter()
            .map(|&n| (match n { 1 => "1拍", 2 => "2拍", 4 => "4拍", _ => "8拍" }, Msg::StepBeats(l.id.clone(), n), step == n))
            .collect();
        // 拍の切り替えを知らない古いエンジンでは、on の最初の 1 つだけを出している
        let unsupported = active && app.connected() && !app.engine_sequences();
        let (note, note_col) = if unsupported {
            ("エンジンが未対応(最初の 1 つだけ)".to_string(), c::WARNING_DEFAULT)
        } else if active {
            (format!("on {n_on} 個を順に"), c::TEXT_TERTIARY)
        } else {
            ("on 2 つ以上で働く".into(), c::TEXT_DISABLED)
        };
        strip = strip.push(
            row![
                t("切り替え", ts::CAPTION, if active { c::TEXT_SECONDARY } else { c::TEXT_DISABLED }),
                segmented(&opts, active && !unsupported),
                t(note, ts::CAPTION, note_col),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    let mut ctl = row![t("不透明度", ts::CAPTION, c::TEXT_TERTIARY), fader, mono(format!("{:>3.0}%", opacity * 100.0), ts::CAPTION, if (opacity - 1.0).abs() > 0.001 { c::TEXT_ACCENT } else { c::TEXT_SECONDARY })].spacing(8).align_y(Alignment::Center);
    if idx + 1 < n {
        ctl = ctl.push(small_button("▲", Msg::MoveLayer(l.id.clone(), 1)));
    }
    if idx > 0 {
        ctl = ctl.push(small_button("▼", Msg::MoveLayer(l.id.clone(), -1)));
    }
    if !is_auto {
        ctl = ctl.push(small_button("✕", Msg::RemoveLayer(l.id.clone())));
    }
    strip = strip.push(ctl);

    let dragging_me = app.dragging.as_deref() == Some(l.id.as_str());
    let drop_target = app.dragging.is_some() && !dragging_me && hovered;
    // つまみ(点 2 列 × 3 段。アイコンは小さすぎて見えにくいので箱で描く)
    let dot_col = if dragging_me { c::CUE_DEFAULT } else { c::TEXT_TERTIARY };
    let dot = move || container(space()).width(3).height(3).style(boxed(dot_col, Color::TRANSPARENT, 1.5));
    let dots = column![row![dot(), dot()].spacing(3), row![dot(), dot()].spacing(3), row![dot(), dot()].spacing(3)].spacing(3);
    let grip = mouse_area(container(dots).padding([8, 6]))
        .on_press(Msg::DragLayer(l.id.clone()))
        .interaction(if app.dragging.is_some() { iced::mouse::Interaction::Grabbing } else { iced::mouse::Interaction::Grab });
    let strip_el = row![
        container(space()).width(4).height(Length::Fill).style(boxed(col, Color::TRANSPARENT, 2.0)),
        grip,
        container(strip).padding([8, 10]).width(Length::Fill),
    ];
    let strip_box = container(strip_el)
        .width(dim::SIZE_LAYER_STRIP)
        .height(Length::Shrink)
        .style(move |th| {
            if drop_target {
                glow(c::CUE_MUTED, c::CUE_DEFAULT, dim::RADIUS_CONTAINER, c::CUE_DEFAULT)(th)
            } else if dragging_me {
                boxed(c::BACKGROUND_RAISED, c::CUE_DEFAULT, dim::RADIUS_CONTAINER)(th)
            } else if hovered {
                boxed(c::BACKGROUND_RAISED, c::FOCUS_HOVER_TARGET, dim::RADIUS_CONTAINER)(th)
            } else {
                boxed(c::BACKGROUND_SURFACE, c::BORDER_SUBTLE, dim::RADIUS_CONTAINER)(th)
            }
        });

    let right: El = if is_auto { auto_summary(app) } else { clip_grid(app, l, connected, col, hidden_by_link) };
    let r = row![strip_box, right].spacing(8).height(Length::Shrink);
    mouse_area(r).on_enter(Msg::HoverLayer(Some(l.id.clone()))).on_exit(Msg::UnhoverLayer(l.id.clone())).into()
}

fn auto_summary(app: &App) -> El<'_> {
    let st = app.match_state();
    let m = app.st.as_ref().map(|s| &s.mat);
    let song = m.and_then(|m| m.song.clone()).unwrap_or_else(|| match st {
        "listening" => "聴いています".into(),
        "" => "エンジン未接続".into(),
        _ => "…".into(),
    });
    let mut col = column![row![state_badge(st), t(song, ts::HEADING, c::TEXT_PRIMARY).font(BOLD)].spacing(10).align_y(Alignment::Center)].spacing(8);
    if let Some(m) = m {
        if let (Some(p), Some(d)) = (m.pos, m.duration) {
            if d > 0.0 {
                col = col.push(bar((p / d) as f32, c::ACCENT_DEFAULT, 4.0));
                col = col.push(mono(format!("{} / {}   残り {}   {}", fmt_time(p), fmt_time(d), fmt_time(d - p), m.speed.map(|s| format!("{:+.1}%", (s - 1.0) * 100.0)).unwrap_or_default()), ts::CAPTION, c::TEXT_SECONDARY));
            }
        }
    }
    let thumb: El = match m.and_then(|m| m.file.as_ref()).and_then(|f| app.thumbs.get(f)) {
        Some(h) => image(h.clone()).width(144).height(81).into(),
        None => container(space()).width(144).height(81).style(boxed(c::BACKGROUND_SURFACE, c::BORDER_DEFAULT, 6.0)).into(),
    };
    let style = match st {
        "pending" => glow(c::STATE_PENDING_MUTED, c::STATE_PENDING, dim::RADIUS_CONTAINER, c::STATE_PENDING),
        _ => glow(c::BACKGROUND_SURFACE, if st == "locked" { c::STATE_LOCKED.scale_alpha(0.3) } else { c::BORDER_SUBTLE }, dim::RADIUS_CONTAINER, Color::TRANSPARENT),
    };
    container(row![thumb, col.width(Length::Fill)].spacing(16).align_y(Alignment::Center)).padding(10).width(Length::Fill).height(dim::SIZE_LAYER_ROW).style(style).into()
}

/// クリップの右クリックのメニュー(タイルの上に重ねる)
fn clip_menu<'a>(layer: &str, i: usize, looped: bool, is_img: bool) -> El<'a> {
    let item = |label: String, msg: Msg, variant: Variant| -> El<'a> { w::button(label, variant).width(Length::Fill).height(dim::SIZE_CONTROL_SM).padding([0, 8]).on_press(msg).into() };
    let mut col = column![].spacing(2);
    if !is_img {
        col = col.push(item(if looped { "⟲ ループをやめる".into() } else { "⟲ ループする".into() }, Msg::ToggleClipLoop(layer.to_string(), i), Variant::Ghost));
    }
    col = col.push(item("✕ 外す(X)".into(), Msg::RemoveClip(layer.to_string(), i), Variant::Ghost));
    container(container(col).padding(4).width(Length::Fill).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_EMPHASIZED, dim::RADIUS_ELEMENT)))
        .padding(4)
        .width(Length::Fill)
        .height(dim::SIZE_CLIP_HEIGHT)
        .align_y(Alignment::Center)
        .into()
}

/// 012:スロットの on/off のブロックの高さ
const SLOT_BLOCK_HEIGHT: f32 = dim::SIZE_CONTROL_SM;

/// 012:サムネイルの下の、横幅いっぱいの on/off のブロック(押した瞬間に切り替わる)。
/// 色だけで伝えないよう、印と言葉を変える:off「○ OFF」(枠だけ)/ on「● ON」(薄い塗り)/ いま出している「▶ ON」(濃い塗り)。
/// on が 2 つ以上なら、切り替えの順番(k/n)も出す
fn slot_block<'a>(layer: &str, i: usize, on: bool, current: bool, order: Option<usize>, n_on: usize) -> El<'a> {
    let seq = |mark: &str| match order {
        Some(k) if n_on >= 2 => format!("{mark} ON {}/{n_on}", k + 1),
        _ => format!("{mark} ON"),
    };
    let (label, fg, bg, bd) = match (on, current) {
        (true, true) => (seq("▶"), c::TEXT_ON_ACCENT, c::ACCENT_DEFAULT, c::ACCENT_DEFAULT),
        (true, false) => (seq("●"), c::TEXT_ACCENT, c::ACCENT_SUBTLE, c::ACCENT_DEFAULT),
        (false, _) => ("○ OFF".to_string(), c::TEXT_TERTIARY, Color::TRANSPARENT, c::BORDER_DEFAULT),
    };
    let b = container(t(label, ts::LABEL, fg).font(if on { BOLD } else { UI_FONT }))
        .center_x(Length::Fill)
        .height(SLOT_BLOCK_HEIGHT)
        .align_y(Alignment::Center)
        .style(boxed(bg, bd, dim::RADIUS_INNER));
    let tip = container(t("押すと on/off(ホバー中は O)。on のものを拍ごとに順に出す", ts::CAPTION, c::TEXT_PRIMARY)).padding([2, 6]).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_DEFAULT, dim::RADIUS_INNER));
    let ma = mouse_area(container(b).padding([2, 2])).on_press(Msg::ToggleSlot(layer.to_string(), i)).interaction(iced::mouse::Interaction::Pointer);
    tooltip(ma, tip, tooltip::Position::Top).delay(std::time::Duration::from_millis(600)).into()
}

fn clip_grid<'a>(app: &'a App, l: &'a crate::config::SetLayer, connected: bool, label: Color, dimmed: bool) -> El<'a> {
    let live_file = app.layer_state(&l.id).and_then(|x| x.file.clone()).map(|f| crate::norm(&f));
    let live_pos = app.layer_state(&l.id).and_then(|x| Some((x.pos?, x.duration?)));
    // 012:on のスロット(並び順)と、切り替え中ならいま出しているスロット(sequence.index)
    let on_order = l.on_indices();
    let n_on = on_order.len();
    let current: Option<usize> = app.layer_state(&l.id).and_then(|x| x.sequence.as_ref()).and_then(|q| {
        let f = q.files.get(q.index()).map(|f| crate::norm(f))?;
        let same = |ci: &usize| l.clips.get(*ci).is_some_and(|c| crate::norm(&c.file) == f);
        on_order.get(q.index()).copied().filter(same).or_else(|| on_order.iter().copied().find(same))
    });
    let mut r = row![].spacing(8);
    for (i, clip) in l.clips.iter().enumerate() {
        let playing = match current {
            Some(ci) => ci == i,
            None => live_file.as_deref() == Some(crate::norm(&clip.file).as_str()),
        };
        let hovered = app.hover_clip.as_ref() == Some(&(l.id.clone(), i));
        let flash = app.flash.as_ref().is_some_and(|(fl, fi, t)| *fl == l.id && *fi == i && t.elapsed().as_millis() < 150);
        let missing = app.is_missing(&clip.file);
        let is_img = crate::config::is_image(&clip.file);
        let menu_open = app.clip_menu.as_ref() == Some(&(l.id.clone(), i));
        let thumb: El = match app.thumbs.get(&clip.file) {
            Some(h) => image(h.clone()).width(dim::SIZE_CLIP_WIDTH).height(dim::SIZE_CLIP_HEIGHT).opacity(if dimmed { 0.4_f32 } else { 1.0 }).into(),
            None => container(t(if missing { "✕ ファイルがない" } else { "" }, ts::CAPTION, c::DANGER_DEFAULT)).center(Length::Fixed(dim::SIZE_CLIP_WIDTH)).height(dim::SIZE_CLIP_HEIGHT).style(boxed(c::BACKGROUND_RAISED, Color::TRANSPARENT, 4.0)).into(),
        };
        let mut top = row![
            if playing { container(t("▶ 再生中", ts::OVERLINE, c::TEXT_ON_ACCENT).font(BOLD)).padding([1, 4]).style(boxed(c::ACCENT_DEFAULT, Color::TRANSPARENT, 3.0)) } else { container(space()) },
            space().width(Length::Fill),
        ]
        .spacing(4)
        .align_y(Alignment::Start);
        // ループと速度の印は動画だけ(静止画にはない)
        if !is_img {
            top = top.push(container(mono(format!("{}{:.1}×", if clip.looped { "⟲ " } else { "→ " }, clip.speed), ts::OVERLINE, c::TEXT_PRIMARY)).padding([1, 4]).style(boxed(Color::BLACK.scale_alpha(0.6), Color::TRANSPARENT, 3.0)));
        }
        // ホバー中だけ出る「外す」ボタン
        if hovered && !menu_open {
            let x = w::button("✕", Variant::Danger).height(dim::SIZE_CONTROL_SM).padding([0, 7]).on_press(Msg::RemoveClip(l.id.clone(), i));
            let tip = container(t("スロットから外す(X)", ts::CAPTION, c::TEXT_PRIMARY)).padding([2, 6]).style(boxed(c::BACKGROUND_OVERLAY, c::BORDER_DEFAULT, dim::RADIUS_INNER));
            top = top.push(tooltip(x, tip, tooltip::Position::Bottom));
        }
        let mut over = column![top].padding(4).height(dim::SIZE_CLIP_HEIGHT);
        if playing {
            if let Some((p, d)) = live_pos {
                over = over.push(space().height(Length::Fill)).push(bar((p / d.max(0.1)) as f32, c::CUE_DEFAULT, 3.0));
            }
        }
        let mut layers_of_tile = stack![thumb, over];
        if menu_open {
            layers_of_tile = layers_of_tile.push(clip_menu(&l.id, i, clip.looped, is_img));
        }
        let tile = column![
            layers_of_tile,
            slot_block(&l.id, i, clip.on, playing, on_order.iter().position(|x| *x == i), n_on),
            row![
                container(space()).width(3).height(12).style(boxed(label, Color::TRANSPARENT, 1.0)),
                t(file_stem(&clip.file), ts::CAPTION, c::TEXT_PRIMARY).width(Length::Fill),
            ]
            .spacing(6)
            .padding([3, 6])
            .align_y(Alignment::Center)
        ];
        let (bg, bd, w) = if flash {
            (c::CUE_MUTED, c::CUE_DEFAULT, 2.0)
        } else if playing {
            (c::ACCENT_SUBTLE, c::ACCENT_DEFAULT, 2.0)
        } else if hovered {
            (c::BACKGROUND_RAISED, c::FOCUS_HOVER_TARGET, 2.0)
        } else {
            (c::BACKGROUND_SURFACE, c::BORDER_SUBTLE, 1.0)
        };
        let boxed_tile = container(tile).width(dim::SIZE_CLIP_WIDTH + 4.0).padding(1).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: bd, width: w, radius: dim::RADIUS_ELEMENT.into() },
            shadow: if flash { Shadow { color: c::CUE_DEFAULT.scale_alpha(0.5), offset: Vector::ZERO, blur_radius: 10.0 } } else { Shadow::default() },
            ..Default::default()
        });
        let lid = l.id.clone();
        let mut ma = mouse_area(boxed_tile)
            .on_enter(Msg::HoverClip(Some((l.id.clone(), i))))
            .on_exit(Msg::UnhoverClip(l.id.clone(), i))
            .on_right_press(Msg::ClipMenu(if menu_open { None } else { Some((lid.clone(), i)) }))
            .on_middle_press(Msg::RemoveClip(lid.clone(), i))
            .interaction(iced::mouse::Interaction::Pointer);
        if connected {
            ma = ma.on_press(Msg::Trigger(l.id.clone(), i));
        }
        r = r.push(ma);
    }
    // 空きスロット(押すとファイルを選ぶ。ドロップでも追加)
    let drop = container(column![t("+", ts::TITLE, c::TEXT_TERTIARY), t("空きスロット", ts::CAPTION, c::TEXT_TERTIARY)].align_x(Alignment::Center).spacing(2))
        .center(Length::Fixed(dim::SIZE_CLIP_WIDTH))
        .height(dim::SIZE_CLIP_HEIGHT + 22.0 + SLOT_BLOCK_HEIGHT + 2.0)
        .style(boxed(Color::TRANSPARENT, c::BORDER_DEFAULT, dim::RADIUS_ELEMENT));
    r = r.push(mouse_area(drop).on_press(Msg::PickClips(l.id.clone())).interaction(iced::mouse::Interaction::Pointer));
    container(scrollable(r).direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(4).scroller_width(4))))
        .width(Length::Fill)
        .padding(Padding::from([4, 0]))
        .into()
}

#[allow(dead_code)]
fn _unused(_: border::Radius) {}
