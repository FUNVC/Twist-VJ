//! 本体(操作画面)。エンジンは別プロセスで、制御プロトコル(docs/architecture/control-protocol.md)でつなぐ。
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod beat;
mod bg;
mod config;
mod eagle;
mod engine;
mod fake;
mod pace;
mod perf;
mod preview_gpu;
mod protocol;
mod tokens;
mod tools;
mod view;
mod watch;

use bg::{Bg, Conn, LibEvent};
use config::{Clip, Config, SetFile, SetLayer};
use iced::keyboard::{self, key::Named, Key};
use iced::widget::image;
use iced::{window, Subscription, Task};
use protocol::{cmd, Incoming, State};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct Args {
    pub fake: bool,
    pub fake_state: String,
    /// 012:偽のエンジンのテンポ(auto / hold / manual / none = テンポを出さない古いエンジン)
    pub fake_tempo: String,
    pub screenshot: Option<PathBuf>,
    pub exit_after: Option<f64>,
    pub bin_dir: Option<PathBuf>,
    pub player: Option<PathBuf>,
    pub matcher: Option<PathBuf>,
    pub builder: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub library: Option<PathBuf>,
    pub size: (f32, f32),
    pub settings_open: bool,
    pub first_run: bool,
    /// 確かめる用:終わるときにエンジンも止める
    pub stop_engine_on_exit: bool,
    /// エンジンを窓で出す(保存しない)
    pub window: bool,
    pub shot_after: Option<f64>,
    /// 確かめる用:表示倍率を掛ける(Windows の拡大率 125%・150% の確認)
    pub scale: f32,
    /// 確かめる用:閉じるときの確認の帯を出した状態で始める
    pub show_close_bar: bool,
    /// 012:確かめる用。テンポの補正の帯を開いた状態で始める
    pub eagle_open: bool,
    pub tempo_open: bool,
    /// 確かめる用:ホバー中のクリップ・メニューを開いたクリップ(レイヤーID:番号)
    pub hover_clip: Option<(String, usize)>,
    pub clip_menu: Option<(String, usize)>,
    /// 011:計測の行(10 秒ごと)を書くファイル
    pub perf_log: Option<PathBuf>,
    /// 011:比べる用。描き直しを減らす工夫を切る(011 より前の動き)
    pub no_pace: bool,
    /// 011:確かめる用。2 秒ごとにクリップの起動と不透明度の変更を交互に行い、反応を測る
    pub test_ops: bool,
    /// 012:確かめる用。タップ・補正・on/off・切り替えの速さを順に試す
    pub test_tempo: bool,
}

const USAGE: &str = "使い方: app [オプション]
  (引数なしで起動すると操作画面が開き、エンジンを起動またはつなぎ直す)

  --window                エンジンを窓で出す(設定は変えない)
  --settings              設定パネルを開いた状態で始める
  --first-run             はじめて開いたときの画面にする(MV のフォルダを空として扱う)
  --size 1600x900         窓の大きさ
  --bin-dir <フォルダ>    player・matcher-live・build-library・ffmpeg の場所(macOS の ffmpeg は、なければ Homebrew の場所)
  --player / --matcher / --builder / --ffmpeg <ファイル>   それぞれの場所
  --library <フォルダ>    照合データの場所
確かめる用:
  --fake-engine           偽のエンジンにつなぐ(設定を保存しない)
  --fake-state <状態>     偽のエンジンの状態(locked など)
  --fake-tempo <種類>     偽のエンジンのテンポ(auto / hold / manual / none = 拍の切り替えを知らないエンジン)
  --screenshot <png>      画面を写して終わる(--shot-after 秒 で待つ時間)
  --exit-after <秒>       この秒数で終わる
  --scale <倍率>          表示倍率を掛ける(1.25・1.5 など)
  --show-close-bar        閉じるときの確認の帯を出した状態で始める
  --tempo-open            テンポの補正の帯を開いた状態で始める(狭い画面のとき)
  --eagle-open            Eagle のフォルダを選ぶ画面を開いた状態で始める
  --hover-clip <ID:番号>  そのクリップにホバーしている状態で始める(--clip-menu <ID:番号> で右クリックのメニュー)
  --stop-engine-on-exit   終わるときにエンジンも止める
  --perf-log <ファイル>   操作画面の計測(描画の回数など)を 10 秒ごとに書く
  --no-pace               描き直しを減らす工夫を切る(比べる用)
  --test-ops              2 秒ごとにクリップの起動と不透明度の変更を交互に行う(反応を測る用)
  --test-tempo            タップ・BPM の補正・スロットの on/off・切り替えの速さを順に試す(10 秒後から約 30 秒)
  --help                  これを出して終わる
環境変数:
  APP_DATA_DIR            設定とデータの置き場所(既定は %LOCALAPPDATA%\\vj-preview、macOS は ~/Library/Application Support/vj-preview)
  ENGINE_BIN_DIR / ENGINE_PLAYER / ENGINE_MATCHER / ENGINE_BUILDER / ENGINE_FFMPEG
  ENGINE_PLAYER_ARGS      エンジンに足す引数(確かめる用。例 --gpu low)
";

/// 窓を開かずに文字を出して終わる(GUI の実行ファイルなので、呼び出したコンソールにつなぐ)
fn print_and_exit(msg: &str, code: i32) -> ! {
    attach_console();
    use std::io::Write;
    if code == 0 {
        let _ = std::io::stdout().write_all(msg.as_bytes());
        let _ = std::io::stdout().flush();
    } else {
        let _ = std::io::stderr().write_all(msg.as_bytes());
        let _ = std::io::stderr().flush();
    }
    std::process::exit(code)
}

#[cfg(windows)]
fn attach_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn GetStdHandle(n: u32) -> isize;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // 出力がファイルや管につながっていればそのまま使う。なければ呼び出したコンソールにつなぐ
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h == 0 || h == -1 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
fn attach_console() {}

fn parse_args() -> Args {
    let mut a = Args { size: (1600.0, 900.0), fake_state: "locked".into(), scale: 1.0, ..Default::default() };
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let env_path = |k: &str| std::env::var_os(k).map(PathBuf::from);
    a.bin_dir = env_path("ENGINE_BIN_DIR");
    a.player = env_path("ENGINE_PLAYER");
    a.matcher = env_path("ENGINE_MATCHER");
    a.builder = env_path("ENGINE_BUILDER");
    a.ffmpeg = env_path("ENGINE_FFMPEG");
    while i < v.len() {
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            v.get(*i).cloned()
        };
        match v[i].as_str() {
            "--help" | "-h" | "/?" | "-?" => print_and_exit(USAGE, 0),
            "--fake-engine" => a.fake = true,
            "--fake-state" => a.fake_state = next(&mut i).unwrap_or_default(),
            "--fake-tempo" => a.fake_tempo = next(&mut i).unwrap_or_default(),
            "--screenshot" => a.screenshot = next(&mut i).map(PathBuf::from),
            "--exit-after" => a.exit_after = next(&mut i).and_then(|s| s.parse().ok()),
            "--bin-dir" => a.bin_dir = next(&mut i).map(PathBuf::from),
            "--player" => a.player = next(&mut i).map(PathBuf::from),
            "--matcher" => a.matcher = next(&mut i).map(PathBuf::from),
            "--builder" => a.builder = next(&mut i).map(PathBuf::from),
            "--ffmpeg" => a.ffmpeg = next(&mut i).map(PathBuf::from),
            "--library" => a.library = next(&mut i).map(PathBuf::from),
            "--settings" => a.settings_open = true,
            "--first-run" => a.first_run = true,
            "--stop-engine-on-exit" => a.stop_engine_on_exit = true,
            "--window" => a.window = true,
            "--shot-after" => a.shot_after = next(&mut i).and_then(|s| s.parse().ok()),
            "--scale" => a.scale = next(&mut i).and_then(|s| s.parse().ok()).filter(|x: &f32| *x > 0.0).unwrap_or(1.0),
            "--show-close-bar" => a.show_close_bar = true,
            "--tempo-open" => a.tempo_open = true,
            "--eagle-open" => a.eagle_open = true,
            "--hover-clip" => a.hover_clip = next(&mut i).as_deref().and_then(parse_clip_ref),
            "--clip-menu" => a.clip_menu = next(&mut i).as_deref().and_then(parse_clip_ref),
            "--perf-log" => a.perf_log = next(&mut i).map(PathBuf::from),
            "--no-pace" => a.no_pace = true,
            "--test-ops" => a.test_ops = true,
            "--test-tempo" => a.test_tempo = true,
            "--size" => {
                if let Some(s) = next(&mut i) {
                    if let Some((w, h)) = s.split_once('x') {
                        a.size = (w.parse().unwrap_or(1600.0), h.parse().unwrap_or(900.0));
                    }
                }
            }
            other => print_and_exit(&format!("知らない引数: {other}\n\n{USAGE}"), 2),
        }
        i += 1;
    }
    a
}

/// 「レイヤーID:番号」
fn parse_clip_ref(s: &str) -> Option<(String, usize)> {
    let (l, i) = s.rsplit_once(':')?;
    Some((l.to_string(), i.parse().ok()?))
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub player: PathBuf,
    pub matcher: PathBuf,
    pub builder: PathBuf,
    pub ffmpeg: PathBuf,
    pub library: PathBuf,
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// 同じフォルダになければ、macOS では Homebrew の場所も探す(Finder から起動すると PATH に Homebrew が入らない)
fn find_ffmpeg(dir: &Path) -> PathBuf {
    let bundled = dir.join(exe("ffmpeg"));
    if cfg!(target_os = "macos") && !bundled.is_file() {
        if let Some(p) = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].map(PathBuf::from).into_iter().find(|p| p.is_file()) {
            return p;
        }
    }
    bundled
}

/// メニューの「終了」(⌘Q)を、窓を閉じる操作に変える。そのままだと、終了の確認を通らずに操作画面だけが終わる。
/// winit がメニューを作ったあと(窓が開いたあと)に、メインスレッドで呼ぶ
#[cfg(target_os = "macos")]
fn quit_through_close() {
    use objc2::sel;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(menu) = (unsafe { NSApplication::sharedApplication(mtm).mainMenu() }) else { return };
    for top in unsafe { menu.itemArray() }.iter() {
        let Some(sub) = (unsafe { top.submenu() }) else { continue };
        for item in unsafe { sub.itemArray() }.iter() {
            if unsafe { item.action() } == Some(sel!(terminate:)) {
                unsafe { item.setAction(Some(sel!(performClose:))) };
            }
        }
    }
}

impl Paths {
    fn new(a: &Args) -> Self {
        let dir = a.bin_dir.clone().unwrap_or_else(|| {
            std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
        });
        Paths {
            player: a.player.clone().unwrap_or_else(|| dir.join(exe("player"))),
            matcher: a.matcher.clone().unwrap_or_else(|| dir.join(exe("matcher-live"))),
            builder: a.builder.clone().unwrap_or_else(|| dir.join(exe("build-library"))),
            ffmpeg: a.ffmpeg.clone().unwrap_or_else(|| find_ffmpeg(&dir)),
            library: a.library.clone().unwrap_or_else(|| config::data_dir().join("library")),
        }
    }
}

/// Eagle のフォルダを選ぶ画面
#[derive(Debug, Default)]
pub struct EaglePicker {
    pub library: PathBuf,
    /// None は読み込み中
    pub index: Option<Result<std::sync::Arc<eagle::Index>, String>>,
    pub folder: Option<String>,
    pub subfolders: bool,
}

/// 設定してある Eagle のフォルダを読み終えたあとにすること
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EagleThen {
    /// 前に作ったときから変わっていれば作り直す
    CheckChanged,
    Rebuild,
}

#[derive(Debug, Clone, Default)]
pub struct LibItem {
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct Library {
    pub files: Vec<PathBuf>,
    pub items: HashMap<String, LibItem>,
    pub building: bool,
    pub total: usize,
    pub message: String,
    /// Eagle のライブラリを読んでいる(files はまだ空)
    pub loading: bool,
    /// 作っている照合データの元(作っている間に動画が増減したか、選び直されたかを見分ける)
    pub building_sig: String,
    /// 作り始める前に照合できた曲
    pub before: HashSet<String>,
}

impl Library {
    pub fn done(&self) -> usize {
        self.items.values().filter(|i| i.status == "done").count()
    }
    pub fn failed(&self) -> usize {
        self.items.values().filter(|i| i.status == "failed").count()
    }
    pub fn status_of(&self, p: &Path) -> LibItem {
        let k = norm(&p.to_string_lossy());
        self.items.get(&k).cloned().unwrap_or(LibItem {
            status: if self.building { "analyzing".into() } else { "unanalyzed".into() },
            error: None,
        })
    }
}

pub fn norm(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

pub fn file_stem(s: &str) -> String {
    Path::new(s).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| s.to_string())
}

#[derive(Debug, Clone)]
pub enum Msg {
    Bg(Bg),
    Key(keyboard::Event),
    Win(window::Event),
    CloseRequested,
    // 自動照合
    Relock,
    Release,
    Nudge(i32),
    NudgeReset,
    LatencyDelta(i32),
    Reanalysis(u32),
    SetMode(String),
    Confirm,
    Reject,
    // 012:マスターテンポ
    Tap,
    BpmAdjust(f64),
    TempoScale(f64),
    BeatResync,
    TempoAuto,
    /// 補正のボタンの帯(狭い画面のとき)を開く・閉じる
    ToggleTempoPanel,
    // 画面
    ToggleSettings,
    ToggleLibrary,
    // 設定
    PickMvDir,
    /// Eagle のフォルダを選ぶ画面を開く・閉じる
    OpenEagle,
    CloseEagle,
    EagleLibrary(PathBuf),
    EagleFolder(String),
    EagleSubfolders(bool),
    UseEagleFolder,
    PickGenericDir,
    SetDevice(String),
    RefreshDevices,
    SetDisplay(usize),
    SetFullscreen(bool),
    /// 011:出力プレビューの頻度(0 = オフ / 5 / 10)
    PreviewFps(u32),
    ApplyRestart,
    RebuildLibrary,
    StopEngine,
    // レイヤーとクリップ
    HoverLayer(Option<String>),
    HoverClip(Option<(String, usize)>),
    UnhoverLayer(String),
    UnhoverClip(String, usize),
    Trigger(String, usize),
    /// 012:スロットの on/off
    ToggleSlot(String, usize),
    /// 012:切り替えの速さ(拍)
    StepBeats(String, u32),
    StopLayer(String),
    Opacity(String, f32),
    OpacityReset(String),
    Link(String, String),
    Blend(String, String),
    AddLayer,
    RemoveLayer(String),
    MoveLayer(String, i32),
    /// ドラッグで並べ替える:つまみを押した / マウスを離した
    DragLayer(String),
    DragEnd,
    PickClips(String),
    RemoveClip(String, usize),
    ToggleClipLoop(String, usize),
    /// クリップの右クリックのメニューを開く・閉じる
    ClipMenu(Option<(String, usize)>),
    // セット
    SetName(String),
    SaveSet,
    LoadSet,
    NewSet,
    // 終了
    CloseKeepEngine,
    CloseStopEngine,
    CloseCancel,
    Shot(window::Screenshot),
}

pub struct App {
    pub args: Args,
    pub cfg: Config,
    pub paths: Paths,
    pub set: SetFile,
    pub set_path: PathBuf,
    pub dirty: bool,
    pub conn: Conn,
    pub engine_fresh: bool,
    pub need_sync: bool,
    pub displays: Vec<protocol::Display>,
    pub st: Option<State>,
    pub st_at: Instant,
    pub error: Option<(String, Instant)>,
    pub notice: Option<(String, Instant)>,
    pub settings_open: bool,
    /// 012:補正のボタンの帯を開いている(狭い画面のとき)
    pub tempo_open: bool,
    pub devices: Vec<tools::Device>,
    /// 一覧を取れたか(取れなかったときは理由)
    pub devices_state: Option<Result<(), String>>,
    /// 照合の側のログから読んだ、いま使っている入力(名前、既定の入力に落ちたか)
    pub input_log: Option<(String, bool)>,
    pub engine_started_wall: std::time::SystemTime,
    pub last_poll: Instant,
    /// 入力が無音になった時刻
    pub silent_since: Option<Instant>,
    /// 照合データに入っている曲の数
    pub lib_songs: usize,
    /// 汎用素材のフォルダの動画の本数
    pub generic_count: usize,
    pub lib: Library,
    pub eagle_libraries: Vec<PathBuf>,
    pub eagle_picker: Option<EaglePicker>,
    pub eagle_then: Option<EagleThen>,
    pub hover_layer: Option<String>,
    /// 並べ替えのためにドラッグしているレイヤー
    pub dragging: Option<String>,
    pub hover_clip: Option<(String, usize)>,
    /// 右クリックのメニューを開いているクリップ
    pub clip_menu: Option<(String, usize)>,
    pub flash: Option<(String, usize, Instant)>,
    pub key_flash: Option<(&'static str, Instant)>,
    pub opacity_local: HashMap<String, (f32, Instant)>,
    pub thumbs: HashMap<String, image::Handle>,
    pub thumb_req: HashSet<String>,
    /// 画面写真(tiny-skia)のときだけ使うプレビューの画像
    pub preview: Option<image::Handle>,
    /// 011:プレビューの絵(同じテクスチャに書き換えて描く)
    pub preview_frame: Option<std::sync::Arc<preview_gpu::Frame>>,
    pub preview_ver: u64,
    /// 011:見つからないファイル(2 秒ごとに調べ直す。画面を組み立てるたびにディスクを見ない)
    pub missing: HashSet<String>,
    /// 011:照合の側のログの最後の行(2 秒ごと)
    pub matcher_last: String,
    /// 011:変更があった時刻(セットの保存をまとめる)
    pub dirty_at: Option<Instant>,
    /// 011:操作の反応(押してから state に反映されるまで)を測る
    pub pending_trigger: Option<(String, String, Instant)>,
    pub pending_opacity: Option<(String, f32, Instant)>,
    pub lat_clip: Vec<f64>,
    pub lat_opacity: Vec<f64>,
    pub test_ops_at: Instant,
    pub test_n: u32,
    /// 012:--test-tempo の進み
    pub test_tempo_step: usize,
    pub closing: bool,
    pub ffmpeg_missing: bool,
    pub started: Instant,
    pub shot_requested: bool,
    pub modifiers: keyboard::Modifiers,
    pub now: Instant,
    pub win_width: f32,
    /// 011:操作画面の計測(10 秒ごと)
    pub perf: perf::Rates,
}

const REANALYSIS_CHOICES: [u32; 3] = [0, 15, 30];

impl App {
    fn boot(args: Args) -> (Self, Task<Msg>) {
        let mut cfg = Config::load();
        let paths = Paths::new(&args);
        let ffmpeg_missing = !args.fake && !paths.ffmpeg.is_file();
        let mut set_path = cfg.last_set.clone().filter(|p| p.is_file()).unwrap_or_else(|| config::sets_dir().join("default.json"));
        let mut set = SetFile::load(&set_path).unwrap_or_default();
        if args.fake && args.screenshot.is_some() {
            demo_set(&mut set);
        }
        if args.fake {
            // 偽のエンジンのときは本物のセットを書き換えない
            set_path = std::env::temp_dir().join("fake-engine-set.json");
        }
        if args.first_run {
            cfg.mv_dir.clear();
            cfg.eagle = None;
        }
        let now = Instant::now();
        let args_show_close = args.show_close_bar;
        let fake_fresh = args.fake;
        let args_tempo_open = args.tempo_open;
        let args_hover = args.hover_clip.clone();
        let args_menu = args.clip_menu.clone();
        let mut app = App {
            settings_open: args.settings_open,
            args,
            cfg,
            paths,
            set,
            set_path,
            dirty: false,
            conn: Conn::Connecting,
            // 偽のエンジンは起動したばかりなので、セットの中身(流していたもの・on のスロット)を入れる
            engine_fresh: fake_fresh,
            need_sync: false,
            displays: vec![],
            st: None,
            st_at: now,
            error: None,
            notice: None,
            tempo_open: args_tempo_open,
            devices: vec![],
            devices_state: None,
            input_log: None,
            engine_started_wall: std::time::UNIX_EPOCH,
            last_poll: now,
            silent_since: None,
            lib_songs: 0,
            generic_count: 0,
            lib: Library::default(),
            eagle_libraries: eagle::libraries(),
            eagle_picker: None,
            eagle_then: None,
            dragging: None,
            hover_clip: args_hover.clone(),
            hover_layer: args_hover.map(|(l, _)| l),
            clip_menu: args_menu,
            flash: None,
            key_flash: None,
            opacity_local: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_req: HashSet::new(),
            preview: None,
            preview_frame: None,
            preview_ver: 0,
            missing: HashSet::new(),
            matcher_last: String::new(),
            dirty_at: None,
            pending_trigger: None,
            pending_opacity: None,
            lat_clip: vec![],
            lat_opacity: vec![],
            test_ops_at: now,
            test_n: 0,
            test_tempo_step: 0,
            closing: args_show_close,
            ffmpeg_missing,
            started: now,
            shot_requested: false,
            modifiers: keyboard::Modifiers::default(),
            now,
            win_width: 1600.0,
            perf: perf::Rates::default(),
        };
        app.refresh_library_list(EagleThen::CheckChanged);
        app.refresh_counts();
        pace::set_preview_fps(app.cfg.preview_fps);
        app.refresh_missing();
        // エンジン
        let fake_port = app.args.fake.then(|| fake::spawn(app.args.fake_state == "locked", &app.args.fake_tempo));
        let mut opts = app.engine_opts();
        opts.fake_port = fake_port;
        engine::start(opts);
        app.request_thumbs();
        if !app.args.fake {
            engine::PREVIEW_PORT.store(app.cfg.preview_port, std::sync::atomic::Ordering::Relaxed);
            tools::preview();
            watch::set(app.cfg.mv_source());
            watch::start();
        }
        if app.args.eagle_open {
            let _ = app.handle(Msg::OpenEagle);
        }
        // 偽のエンジンのときも、照合の側の実行ファイルがあれば本物の一覧を出す
        if app.paths.matcher.is_file() {
            tools::list_devices(app.paths.matcher.clone());
        } else if app.args.fake {
            app.devices = vec![tools::Device { name: "マイク (偽の入力)".into(), default: true }];
            app.devices_state = Some(Ok(()));
        }
        (app, Task::none())
    }

    /// 計測の行に足す(エンジンの数、操作の反応)
    fn perf_extra(&self) -> String {
        let med = |v: &[f64]| -> String {
            if v.is_empty() {
                return "—".into();
            }
            let mut v = v.to_vec();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            format!("中央 {:.0} ms・最大 {:.0} ms({} 件)", v[v.len() / 2], v[v.len() - 1], v.len())
        };
        let eng = match self.st.as_ref().map(|s| &s.output) {
            Some(o) => format!(
                " / エンジン {:.0} fps・間隔 95% {} ms・間に合わない {}・デコード待ち {}",
                o.fps.unwrap_or(0.0),
                o.frame_ms_p95.map(|x| format!("{x:.1}")).unwrap_or("—".into()),
                o.late_frames_10s.map(|x| x.to_string()).unwrap_or("—".into()),
                o.decode_stalls_10s.map(|x| x.to_string()).unwrap_or("—".into())
            ),
            None => String::new(),
        };
        format!(
            "{eng} / 反応 クリップ {} / 不透明度 {} / プレビュー 書き換え {}・テクスチャ作成 {} / 拍の点滅の描き直し 計 {} / 前面 {}・最小化 {}・操作中 {}",
            med(&self.lat_clip),
            med(&self.lat_opacity),
            preview_gpu::UPLOADS.load(std::sync::atomic::Ordering::Relaxed),
            preview_gpu::TEXTURES.load(std::sync::atomic::Ordering::Relaxed),
            beat::REQUESTS.load(std::sync::atomic::Ordering::Relaxed),
            pace::focused(),
            pace::minimized(),
            pace::active()
        )
    }

    /// 012:確かめる用(--test-tempo)。タップは時刻が大事なので別のスレッドから 0.5 秒おきに 4 回送る(= 120 BPM)。
    /// ほかは時計で順に。手動レイヤーで、クリップが 2 つ以上あるものを使う
    fn test_tempo(&mut self) {
        const STEPS: [f64; 10] = [8.0, 14.0, 17.0, 20.0, 23.0, 26.0, 29.0, 32.0, 35.0, 38.0];
        let el = self.started.elapsed().as_secs_f64();
        let Some(&at) = STEPS.get(self.test_tempo_step) else { return };
        pace::input();
        if el < at || !self.connected() {
            return;
        }
        let n = self.test_tempo_step;
        self.test_tempo_step += 1;
        let layer = self.set.layers.iter().find(|l| l.id != "auto" && l.clips.len() >= 2).map(|l| l.id.clone()).unwrap_or_default();
        let msg = match n {
            0 => {
                std::thread::spawn(|| {
                    for _ in 0..4 {
                        engine::send(cmd::tap());
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                });
                eprintln!("試す: タップ 4 回(0.5 秒おき)");
                return;
            }
            1 => Msg::BpmAdjust(1.0),
            2 => Msg::TempoAuto,
            3 => Msg::TempoScale(2.0),
            4 => Msg::TempoScale(0.5),
            5 => Msg::BeatResync,
            6 => Msg::ToggleSlot(layer.clone(), 0),
            7 => Msg::StepBeats(layer.clone(), 2),
            8 => Msg::Trigger(layer.clone(), 1),
            _ => Msg::StopLayer(layer.clone()),
        };
        eprintln!("試す: {msg:?}");
        let _ = self.handle(msg);
    }

    /// 011:確かめる用の操作(クリップの起動と不透明度を交互に)。操作中として扱う
    fn test_op(&mut self) {
        let Some(l) = self.set.layers.iter().find(|l| l.id != "auto" && l.clips.len() >= 2).map(|l| l.id.clone()) else { return };
        pace::input();
        let n = self.test_n;
        self.test_n += 1;
        if n % 2 == 0 {
            self.trigger(&l, ((n / 2) % 2) as usize);
        } else {
            let v = if (n / 2) % 2 == 0 { 0.3 } else { 0.6 };
            let _ = self.handle(Msg::Opacity(l, v));
        }
    }

    /// 012:切り替えの番号・テンポの出どころの変化を書く(確かめる用)
    fn log_sequence(&self, s: &State) {
        let prev = self.st.as_ref();
        for l in &s.layers {
            let Some(q) = &l.sequence else { continue };
            let old = prev.and_then(|p| p.layers.iter().find(|x| x.id == l.id)).and_then(|x| x.sequence.as_ref()).map(|x| (x.index(), x.files.len()));
            if old != Some((q.index(), q.files.len())) {
                let beat = s.tempo.as_ref().map(|t| format!("拍 {} + {:.2}・{:.1} BPM", t.beat_count as i64, t.beat_phase, t.bpm)).unwrap_or_default();
                eprintln!("切り替え: {} → {}/{}({})step {} / {}", l.id, q.index() + 1, q.files.len(), file_stem(l.file.as_deref().unwrap_or("")), q.step_beats, beat);
            }
        }
        let src = |x: Option<&State>| x.and_then(|s| s.tempo.as_ref()).map(|t| (t.source.clone(), (t.bpm * 10.0).round() as i64, t.scale.map(|k| (k * 100.0).round() as i64)));
        if src(prev) != src(Some(s)) {
            eprintln!("テンポ: {:?} → {:?}({:?})", src(prev), src(Some(s)), s.tempo.as_ref().map(|t| (t.bpm, t.detected_bpm, t.detected_conf)));
        }
    }

    /// 011:押してから state に反映されるまで(クリップの起動・不透明度)
    fn measure_reaction(&mut self, s: &State) {
        if let Some((l, f, t)) = &self.pending_trigger {
            if s.layers.iter().any(|x| x.id == *l && x.file.as_deref().map(norm).as_deref() == Some(f.as_str())) {
                self.lat_clip.push(t.elapsed().as_secs_f64() * 1000.0);
                self.pending_trigger = None;
            } else if t.elapsed().as_secs() > 5 {
                self.pending_trigger = None;
            }
        }
        if let Some((l, v, t)) = &self.pending_opacity {
            if s.layers.iter().any(|x| x.id == *l && (x.opacity - v).abs() < 0.005) {
                self.lat_opacity.push(t.elapsed().as_secs_f64() * 1000.0);
                self.pending_opacity = None;
            } else if t.elapsed().as_secs() > 5 {
                self.pending_opacity = None;
            }
        }
        for v in [&mut self.lat_clip, &mut self.lat_opacity] {
            if v.len() > 200 {
                v.drain(..100);
            }
        }
    }

    fn engine_opts(&self) -> engine::Opts {
        let lib_ok = self.paths.library.join("songs.json").is_file();
        engine::Opts {
            fake_port: None,
            player: self.paths.player.clone(),
            matcher: self.paths.matcher.clone(),
            ffmpeg: self.paths.ffmpeg.clone(),
            library: self.paths.library.clone(),
            generic_dir: PathBuf::from(&self.cfg.generic_dir),
            device: self.cfg.device.clone(),
            display: self.cfg.display,
            fullscreen: self.cfg.fullscreen && !self.args.window,
            latency_ms: self.cfg.latency_ms,
            reanalysis_sec: self.cfg.reanalysis_sec,
            port: self.cfg.engine_port,
            hold: !lib_ok,
        }
    }

    fn restart_engine(&mut self) {
        if self.args.fake {
            self.notice("偽のエンジンでは起動し直しません");
            return;
        }
        engine::control(engine::Ctl::Restart(self.engine_opts()));
    }

    fn refresh_counts(&mut self) {
        self.lib_songs = tools::library_files(&self.paths.library).len();
        self.generic_count = if self.cfg.generic_dir.is_empty() { 0 } else { config::list_videos(&self.cfg.generic_dir).len() };
    }

    /// いま使っている(使うはずの)音声入力の名前と、困ったときの知らせ
    pub fn input_info(&self) -> (String, Option<String>) {
        let def = self.devices.iter().find(|d| d.default).map(|d| d.name.clone());
        let def_label = def.clone().map(|n| format!("既定の入力({n})")).unwrap_or_else(|| "既定の入力".into());
        let legacy = self.cfg.legacy_device.as_ref().map(|n| {
            format!("⚠ 古い設定の音声入力の番号「{n}」は使えないため、既定の入力を使っています。F2 → 音声入力 で機器を選び、「適用して起動し直す」を押してください")
        });
        let missing = |using: &str| {
            format!("⚠ 保存されていた音声入力「{}」が見つからないため、既定の入力「{using}」を使っています。機器をつなぎ直すか、F2 → 音声入力 で選び直して「適用して起動し直す」", self.cfg.device)
        };
        if let Some((n, fell)) = &self.input_log {
            let warn = if *fell && !self.cfg.device.is_empty() { Some(missing(n)) } else { legacy };
            return (n.clone(), warn);
        }
        if self.cfg.device.is_empty() {
            return (def_label, legacy);
        }
        let known = self.devices.iter().any(|d| d.name == self.cfg.device);
        if matches!(self.devices_state, Some(Ok(()))) && !known {
            return (def_label.clone(), Some(missing(def.as_deref().unwrap_or("既定の入力"))));
        }
        (self.cfg.device.clone(), None)
    }

    /// 2 秒ごと:照合の側のログ、照合データの曲数、無音の続き
    fn poll(&mut self) {
        if self.last_poll.elapsed().as_secs_f64() >= 2.0 {
            self.last_poll = Instant::now();
            if !self.args.fake && self.st.is_some() {
                self.input_log = tools::input_from_log(&config::data_dir().join("matcher.log"), self.engine_started_wall);
            }
            if !self.lib.building {
                self.lib_songs = tools::library_files(&self.paths.library).len();
            }
            self.refresh_missing();
        }
        let silent = self.st.as_ref().is_some_and(|s| s.matcher.alive && s.matcher.level_db.is_some_and(|d| d < -55.0));
        if !silent {
            self.silent_since = None;
        } else if self.silent_since.is_none() {
            self.silent_since = Some(Instant::now());
        }
    }

    /// 011:クリップ・MV のファイルがあるか、照合の側のログの最後の行(画面を組み立てるときにディスクを見ないため)
    fn refresh_missing(&mut self) {
        if self.args.fake {
            return;
        }
        let mut files: Vec<&str> = self.set.layers.iter().flat_map(|l| l.clips.iter().map(|c| c.file.as_str())).collect();
        if let Some(f) = self.st.as_ref().and_then(|s| s.mat.file.as_deref()) {
            files.push(f);
        }
        self.missing = files.into_iter().filter(|f| !Path::new(f).is_file()).map(|f| f.to_string()).collect();
        if self.st.as_ref().is_some_and(|s| !s.matcher.alive) {
            let log = config::data_dir().join("matcher.log");
            self.matcher_last = std::fs::read(&log).ok().map(|b| String::from_utf8_lossy(&b).lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string()).unwrap_or_default();
        }
    }

    pub fn is_missing(&self, f: &str) -> bool {
        self.missing.contains(f)
    }

    pub fn first_run(&self) -> bool {
        !self.cfg.has_mv()
    }

    fn notice(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }

    /// Eagle のフォルダのときは裏で読み、読み終えてから then をする(on_eagle)
    fn refresh_library_list(&mut self, then: EagleThen) {
        if let Some(e) = &self.cfg.eagle {
            self.lib.files.clear();
            self.lib.loading = true;
            self.eagle_then = Some(then);
            eagle::load(e.library.clone());
        } else {
            self.lib.loading = false;
            self.eagle_then = None;
            self.lib.files = config::list_videos(&self.cfg.mv_dir);
        }
        self.refresh_library_items();
    }

    fn refresh_library_items(&mut self) {
        if !self.lib.building {
            self.lib.items.clear();
            for f in tools::library_files(&self.paths.library) {
                self.lib.items.insert(norm(&f), LibItem { status: "done".into(), error: None });
            }
        }
    }

    fn library_sig(&self) -> String {
        let mut s = String::new();
        for f in &self.lib.files {
            let m = std::fs::metadata(f).ok();
            let len = m.as_ref().map(|m| m.len()).unwrap_or(0);
            let t = m
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            s.push_str(&format!("{}|{len}|{t}\n", f.display()));
        }
        s.push_str(&match &self.cfg.eagle {
            Some(e) => format!("eagle|{}|{}|{}", e.library.display(), e.folder, e.subfolders),
            None => self.cfg.mv_dir.clone(),
        });
        s
    }

    fn on_eagle(&mut self, library: PathBuf, r: Result<std::sync::Arc<eagle::Index>, String>) {
        if let Some(p) = self.eagle_picker.as_mut().filter(|p| p.library == library) {
            p.index = Some(r.clone());
        }
        let Some(src) = self.cfg.eagle.clone().filter(|e| e.library == library) else { return };
        let Some(then) = self.eagle_then.take() else { return };
        self.lib.loading = false;
        let files = r.and_then(|ix| match ix.folder(&src.folder) {
            Some(f) => Ok(ix.files(f, src.subfolders)),
            None => Err(format!("Eagle にフォルダ「{}」が見つかりません", src.label)),
        });
        match files {
            Ok(files) => {
                self.lib.files = files;
                self.refresh_library_items();
                match then {
                    // 読んでいる間に届いた Bg::Files は捨てているので、もう一度知らせてもらう
                    EagleThen::CheckChanged => watch::rescan(),
                    EagleThen::Rebuild => self.rebuild_library(true),
                }
            }
            // 前に作った照合データはそのまま使う
            Err(e) => {
                self.lib.message = e.clone();
                self.error = Some((e, Instant::now()));
            }
        }
    }

    fn use_eagle_folder(&mut self) {
        let Some(p) = &self.eagle_picker else { return };
        let (Some(Ok(ix)), Some(id)) = (&p.index, &p.folder) else { return };
        let Some(f) = ix.folder(id) else { return };
        if !(1..=eagle::MAX_VIDEOS).contains(&f.count(p.subfolders)) {
            return;
        }
        let src = eagle::Source { library: ix.library.clone(), folder: f.id.clone(), label: f.path.clone(), subfolders: p.subfolders };
        let files = ix.files(f, p.subfolders);
        self.eagle_picker = None;
        if self.cfg.eagle.as_ref() == Some(&src) {
            return;
        }
        self.cfg.eagle = Some(src);
        self.cfg.save();
        watch::set(self.cfg.mv_source());
        self.eagle_then = None;
        self.lib.loading = false;
        self.lib.files = files;
        self.refresh_library_items();
        self.refresh_counts();
        self.lib.message = format!("動画が {} 本見つかりました", self.lib.files.len());
        self.rebuild_library(false);
    }

    fn sig_path() -> PathBuf {
        config::data_dir().join("ui-library.sig")
    }

    /// 前に作ったときから動画が変わっていたら、照合データを作り直す。
    /// コピーの途中のファイルを解析しないよう、一覧が落ち着いて Bg::Files が届いたときだけ呼ぶ
    fn check_library(&mut self) {
        if !self.cfg.has_mv() || self.lib.loading {
            return;
        }
        let sig = self.library_sig();
        let old = std::fs::read_to_string(Self::sig_path()).ok();
        let lib_ok = self.paths.library.join("songs.json").is_file();
        match old {
            Some(o) if o == sig && lib_ok => {}
            // 試作版で作った照合データがあれば、それを使う(作り直しは設定パネルから)
            None if lib_ok => {
                let _ = std::fs::write(Self::sig_path(), &sig);
            }
            _ => self.rebuild_library(false),
        }
    }

    /// full は、変わっていない MV も解析し直す
    fn rebuild_library(&mut self, full: bool) {
        if !self.cfg.has_mv() || self.lib.building || self.lib.loading {
            return;
        }
        if self.lib.files.is_empty() {
            self.lib.message = format!("このフォルダに動画が見つかりません: {}", self.cfg.mv_label());
            self.error = Some((self.lib.message.clone(), Instant::now()));
            return;
        }
        let list = config::data_dir().join("library-files.txt");
        let body: String = self.lib.files.iter().map(|f| format!("{}\n", f.display())).collect();
        if let Err(e) = std::fs::write(&list, body) {
            self.error = Some((format!("照合データを作れませんでした: {e}"), Instant::now()));
            return;
        }
        let reuse = (!full && self.paths.library.join("songs.json").is_file()).then(|| self.paths.library.clone());
        self.lib.building = true;
        self.lib.building_sig = self.library_sig();
        self.lib.before = self.lib.items.drain().filter(|(_, i)| i.status == "done").map(|(f, _)| f).collect();
        self.lib.message = "照合データを作っています".into();
        let tmp = config::data_dir().join("library.new");
        // 偽のエンジンのときは本物の照合データを書き換えない
        let install = (!self.args.fake).then(|| self.paths.library.clone());
        tools::build_library(self.paths.builder.clone(), self.paths.ffmpeg.clone(), list, self.lib.files.len(), reuse, tmp, install);
    }

    fn on_library_built(&mut self) {
        self.lib.items.retain(|_, v| v.status != "analyzing");
        if self.args.fake {
            self.lib.message = "照合データを作りました(偽のエンジンでは使いません)".into();
            return;
        }
        let _ = std::fs::write(Self::sig_path(), &self.lib.building_sig);
        if self.lib.items.is_empty() {
            // --json を知らない版:作り終えたら songs.json から読む
            self.refresh_library_items();
        }
        let added: Vec<String> = self
            .lib
            .files
            .iter()
            .map(|f| f.to_string_lossy())
            .filter(|f| {
                let k = norm(f);
                !self.lib.before.contains(&k) && self.lib.items.get(&k).is_some_and(|i| i.status == "done")
            })
            .map(|f| file_stem(&f))
            .collect();
        self.lib.message = if self.lib.before.is_empty() {
            "照合データを作りました".into()
        } else if added.is_empty() {
            "照合データを更新しました".into()
        } else {
            let rest = if added.len() > 3 { " ほか" } else { "" };
            let m = format!("MV を {} 曲追加しました: {}{rest}", added.len(), added[..added.len().min(3)].join("、"));
            // 「起動し直す」の案内などが出ていれば消さない(曲名はライブラリの欄に出る)
            if self.notice.is_none() {
                self.notice(m.clone());
            }
            m
        };
        self.refresh_counts();
        engine::control(engine::Ctl::LibraryReady(self.engine_opts()));
    }

    pub fn layer_state(&self, id: &str) -> Option<&protocol::Layer> {
        self.st.as_ref().and_then(|s| s.layers.iter().find(|l| l.id == id))
    }

    pub fn set_layer(&self, id: &str) -> Option<&SetLayer> {
        self.set.layers.iter().find(|l| l.id == id)
    }

    fn set_layer_mut(&mut self, id: &str) -> Option<&mut SetLayer> {
        self.set.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn opacity(&self, id: &str) -> f32 {
        if let Some((v, t)) = self.opacity_local.get(id) {
            if t.elapsed().as_millis() < 600 {
                return *v;
            }
        }
        self.layer_state(id).map(|l| l.opacity).or_else(|| self.set_layer(id).map(|l| l.opacity)).unwrap_or(1.0)
    }

    pub fn connected(&self) -> bool {
        self.conn == Conn::Connected && self.st.is_some()
    }

    pub fn match_state(&self) -> &str {
        self.st.as_ref().map(|s| s.mat.state.as_str()).unwrap_or("")
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.dirty_at.get_or_insert_with(Instant::now);
    }

    fn save_set(&mut self) {
        match self.set.save(&self.set_path) {
            Ok(_) => {
                self.dirty = false;
                self.cfg.last_set = Some(self.set_path.clone());
                self.cfg.save();
                self.notice(format!("セットを保存しました: {}", self.set_path.display()));
            }
            Err(e) => self.error = Some((format!("セットを保存できません: {e}"), Instant::now())),
        }
    }

    fn auto_save(&mut self, force: bool) {
        // 本番中に失わないよう、変更はすぐ書く(未保存の印は「名前をつけて保存」していないことではなく、書けなかったときだけ)。
        // 011:フェーダーを動かしている間に毎回ディスクに書かないよう、最初の変更から 1 秒まとめて書く
        let due = force || pace::disabled() || self.dirty_at.is_some_and(|t| t.elapsed().as_millis() >= 1000);
        if self.dirty && due {
            self.dirty_at = None;
            if self.set.save(&self.set_path).is_ok() {
                self.dirty = false;
                if self.cfg.last_set.as_ref() != Some(&self.set_path) {
                    self.cfg.last_set = Some(self.set_path.clone());
                    self.cfg.save();
                }
            }
        }
    }

    /// エンジンの状態に合わせてセットのレイヤーをそろえる
    fn adopt_layers(&mut self) {
        let Some(st) = self.st.as_ref() else { return };
        let mut changed = false;
        for l in &st.layers {
            if !self.set.layers.iter().any(|s| s.id == l.id) {
                let color = self.set.layers.len() % 8;
                self.set.layers.push(SetLayer {
                    id: l.id.clone(),
                    name: l.name.clone(),
                    color: if l.kind == "auto" { 0 } else { color },
                    link: l.link.clone(),
                    opacity: l.opacity,
                    blend: l.blend.clone(),
                    clips: vec![],
                    playing: None,
                    step_beats: 1,
                });
                changed = true;
            }
        }
        // 並び(重ね順)はエンジンに合わせる。エンジンにないレイヤーは後ろに残す
        let order: Vec<String> = st.layers.iter().map(|l| l.id.clone()).collect();
        let before: Vec<String> = self.set.layers.iter().map(|l| l.id.clone()).collect();
        self.set.layers.sort_by_key(|l| order.iter().position(|o| *o == l.id).unwrap_or(usize::MAX));
        let after: Vec<String> = self.set.layers.iter().map(|l| l.id.clone()).collect();
        // 値(不透明度など)も写しておく(保存用)
        for l in &st.layers {
            if let Some(s) = self.set.layers.iter_mut().find(|s| s.id == l.id) {
                if s.opacity != l.opacity || s.link != l.link || s.blend != l.blend {
                    s.opacity = l.opacity;
                    s.link = l.link.clone();
                    s.blend = l.blend.clone();
                    changed = true;
                }
            }
        }
        if changed || before != after {
            self.mark_dirty();
        }
    }

    /// 接続直後:セットのレイヤーをエンジンに入れる。起動し直したエンジンには値も入れる
    fn sync_to_engine(&mut self) {
        let Some(st) = self.st.clone() else { return };
        let fresh = self.engine_fresh;
        for (idx, l) in self.set.layers.iter().enumerate() {
            let exists = st.layers.iter().any(|x| x.id == l.id);
            if !exists && l.id != "auto" {
                engine::send(cmd::add_layer(&l.id, &l.name, idx));
            }
            if !exists || fresh {
                if l.id != "auto" {
                    engine::send(cmd::set_link(&l.id, &l.link));
                }
                engine::send(cmd::set_opacity(&l.id, l.opacity));
                if l.blend != "normal" {
                    engine::send(cmd::set_blend(&l.id, &l.blend));
                }
            }
        }
        if fresh {
            for (idx, l) in self.set.layers.iter().enumerate() {
                engine::send(cmd::move_layer(&l.id, idx));
            }
            // 流していたクリップ・on のスロットを入れ直す(汎用素材の行にクリップがなければ、エンジンのフォルダ順送りのまま)
            let ids: Vec<String> = self.set.layers.iter().filter(|l| l.id != "auto").map(|l| l.id.clone()).collect();
            for id in ids {
                let on = self.set_layer(&id).map(|l| l.on_indices().len()).unwrap_or(0);
                if on > 0 {
                    self.apply_slots(&id, 0, false);
                } else if let Some(c) = self.set_layer(&id).and_then(|l| l.playing.and_then(|i| l.clips.get(i))) {
                    engine::send(cmd::trigger_clip(&id, &c.file, c.looped, c.speed));
                }
            }
            engine::send(cmd::set_latency(self.cfg.latency_ms));
            engine::send(cmd::set_reanalysis(self.cfg.reanalysis_sec));
            if self.cfg.mode != "auto" {
                engine::send(cmd::set_mode(&self.cfg.mode));
            }
        }
        self.engine_fresh = false;
    }

    fn request_thumbs(&mut self) {
        let mut want: Vec<String> = vec![];
        for l in &self.set.layers {
            for c in &l.clips {
                want.push(c.file.clone());
            }
        }
        if let Some(st) = &self.st {
            if let Some(f) = &st.mat.file {
                want.push(f.clone());
            }
            if let Some(s) = &st.mat.song {
                if st.mat.file.is_none() {
                    let _ = s;
                }
            }
        }
        for f in want {
            if !self.thumb_req.contains(&f) && Path::new(&f).is_file() && self.paths.ffmpeg.is_file() {
                self.thumb_req.insert(f.clone());
                tools::thumbnail(self.paths.ffmpeg.clone(), f);
            }
        }
    }

    fn trigger(&mut self, layer: &str, idx: usize) {
        let Some(c) = self.set_layer(layer).and_then(|l| l.clips.get(idx)).cloned() else { return };
        // 押した瞬間に出す(trigger_clip は切り替えもやめる)。そのスロットだけを on にする
        engine::send(cmd::trigger_clip(layer, &c.file, c.looped, c.speed));
        self.pending_trigger = Some((layer.to_string(), norm(&c.file), Instant::now()));
        self.flash = Some((layer.to_string(), idx, Instant::now()));
        if let Some(l) = self.set_layer_mut(layer) {
            l.playing = Some(idx);
            for (j, c) in l.clips.iter_mut().enumerate() {
                c.on = j == idx;
            }
        }
        self.mark_dirty();
    }

    /// 012:エンジンが拍ごとの切り替え(v1.1)を知っているか。state に tempo があれば知っている
    pub fn engine_sequences(&self) -> bool {
        self.st.as_ref().is_some_and(|s| s.tempo.is_some())
    }

    /// 012:on のスロットをエンジンに送る。`before` は変える前の on の数。
    /// 0 個 → 停止。0 個から 1 個 → すぐ出す(trigger_clip)。それ以外 → set_sequence
    /// (残るものを最初からやり直さない)。古いエンジンでは 2 個以上でも最初の 1 つを出す
    fn apply_slots(&mut self, layer: &str, before: usize, warn: bool) {
        let Some(l) = self.set_layer(layer) else { return };
        let on = l.on_indices();
        let items: Vec<(String, bool, f32, bool)> = on.iter().map(|&i| &l.clips[i]).map(|c| (c.file.clone(), c.looped, c.speed, config::is_image(&c.file))).collect();
        let step = l.step();
        let seq_ok = self.engine_sequences();
        match items.len() {
            0 => engine::send(cmd::stop_layer(layer)),
            1 if before == 0 || !seq_ok => {
                let (f, lp, sp, _) = &items[0];
                engine::send(cmd::trigger_clip(layer, f, *lp, *sp));
                self.pending_trigger = Some((layer.to_string(), norm(f), Instant::now()));
            }
            _ if seq_ok => engine::send(cmd::set_sequence(layer, &items, step)),
            _ => {
                let (f, lp, sp, _) = &items[0];
                engine::send(cmd::trigger_clip(layer, f, *lp, *sp));
                if warn {
                    self.notice("このエンジンは拍ごとの切り替えに対応していません。on のうち最初の 1 つだけを出しています");
                }
            }
        }
        let playing = if on.len() == 1 { Some(on[0]) } else { None };
        if let Some(l) = self.set_layer_mut(layer) {
            l.playing = playing;
        }
        self.mark_dirty();
    }

    fn add_clips(&mut self, layer: &str, paths: Vec<PathBuf>) {
        let vids: Vec<PathBuf> = paths
            .into_iter()
            // フォルダは動画だけ拾う。ファイルは動画と静止画を受け付ける
            .flat_map(|p| if p.is_dir() { config::list_videos(&p.to_string_lossy()) } else { vec![p] })
            .filter(|p| config::is_video(p) || config::is_image(p))
            .collect();
        if vids.is_empty() {
            return;
        }
        if let Some(l) = self.set_layer_mut(layer) {
            for p in vids {
                l.clips.push(Clip { file: p.to_string_lossy().into_owned(), ..Default::default() });
            }
        }
        self.mark_dirty();
        self.request_thumbs();
    }

    fn new_layer_id(&self) -> String {
        (1..).map(|i| format!("layer{i}")).find(|id| self.set_layer(id).is_none()).unwrap()
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        perf::UPDATES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !matches!(msg, Msg::Bg(_) | Msg::Win(_) | Msg::Shot(_)) {
            pace::input();
        }
        match &msg {
            Msg::Bg(Bg::Tick) => perf::MSG_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            Msg::Bg(Bg::Line(Incoming::State(_))) => perf::MSG_STATE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            Msg::Bg(Bg::Preview { .. }) => perf::MSG_PREVIEW.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            _ => 0,
        };
        let t = self.handle(msg);
        self.auto_save(false);
        // 押した印・ドラッグなど、短い動きが画面にある間は時計を細かくする
        let anim = self.dragging.is_some()
            || self.flash.as_ref().is_some_and(|(_, _, t)| t.elapsed().as_millis() < 300)
            || self.key_flash.as_ref().is_some_and(|(_, t)| t.elapsed().as_millis() < 300)
            || self.opacity_local.values().any(|(_, t)| t.elapsed().as_millis() < 800)
            || self.args.screenshot.is_some()
            || self.args.exit_after.is_some_and(|x| self.started.elapsed().as_secs_f64() > x - 1.0);
        pace::set_animating(anim);
        t
    }

    fn handle(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Bg(ev) => return self.on_bg(ev),
            Msg::Key(ev) => return self.on_key(ev),
            Msg::Win(ev) => match ev {
                window::Event::Resized(sz) => {
                    // 最小化すると大きさが 0 で届く(011:最小化中はプレビューを受け取らない・描き直しを減らす)
                    let min = sz.width < 1.0 || sz.height < 1.0;
                    pace::set_minimized(min);
                    if !min {
                        self.win_width = sz.width;
                    }
                }
                window::Event::Focused => pace::set_focused(true),
                window::Event::Unfocused => pace::set_focused(false),
                window::Event::Opened { size, .. } => {
                    self.win_width = size.width;
                    #[cfg(target_os = "macos")]
                    quit_through_close();
                }
                window::Event::FileDropped(p) => {
                    let target = self
                        .hover_layer
                        .clone()
                        .filter(|id| id != "auto")
                        .or_else(|| self.set.layers.iter().rev().find(|l| l.id != "auto").map(|l| l.id.clone()));
                    match target {
                        Some(id) => self.add_clips(&id, vec![p]),
                        None => self.notice("手動レイヤーがありません。先にレイヤーを追加してください"),
                    }
                }
                _ => {}
            },
            Msg::CloseRequested => {
                if self.args.fake {
                    return iced::exit();
                }
                self.closing = true;
            }
            Msg::CloseKeepEngine => {
                self.auto_save(true);
                if !self.args.fake {
                    self.cfg.save();
                }
                return iced::exit();
            }
            Msg::CloseStopEngine => {
                self.auto_save(true);
                engine::control(engine::Ctl::Stop);
                self.cfg.save();
                // 止めるのを待ってから閉じる(quit を送り、3 秒で強制終了)
                std::thread::sleep(std::time::Duration::from_millis(300));
                return iced::exit();
            }
            Msg::CloseCancel => self.closing = false,
            Msg::Relock => {
                self.key_flash = Some(("R", Instant::now()));
                engine::send(cmd::relock());
            }
            Msg::Release => {
                self.key_flash = Some(("Del", Instant::now()));
                engine::send(cmd::release());
            }
            Msg::Nudge(ms) => {
                self.key_flash = Some((if ms < 0 { "[" } else { "]" }, Instant::now()));
                engine::send(cmd::nudge(ms));
            }
            Msg::NudgeReset => engine::send(cmd::nudge_reset()),
            Msg::LatencyDelta(d) => {
                let cur = self.st.as_ref().and_then(|s| s.mat.latency_ms).map(|v| v.round() as i32).unwrap_or(self.cfg.latency_ms);
                self.cfg.latency_ms = (cur + d).clamp(-500, 1000);
                engine::send(cmd::set_latency(self.cfg.latency_ms));
                self.cfg.save();
            }
            Msg::Reanalysis(sec) => {
                self.cfg.reanalysis_sec = sec;
                engine::send(cmd::set_reanalysis(sec));
                self.cfg.save();
            }
            Msg::SetMode(m) => {
                self.cfg.mode = m.clone();
                engine::send(cmd::set_mode(&m));
                self.cfg.save();
            }
            Msg::Confirm => engine::send(cmd::confirm()),
            Msg::Reject => engine::send(cmd::reject()),
            Msg::Tap => {
                self.key_flash = Some(("T", Instant::now()));
                engine::send(cmd::tap());
            }
            Msg::BpmAdjust(d) => engine::send(cmd::bpm_adjust(d)),
            Msg::TempoScale(f) => engine::send(cmd::tempo_scale(f)),
            Msg::BeatResync => {
                self.key_flash = Some(("beat", Instant::now()));
                engine::send(cmd::beat_resync());
            }
            Msg::TempoAuto => engine::send(cmd::tempo_auto()),
            Msg::ToggleTempoPanel => self.tempo_open = !self.tempo_open,
            Msg::ToggleSettings => {
                self.settings_open = !self.settings_open;
                if self.settings_open && !self.args.fake {
                    tools::list_devices(self.paths.matcher.clone());
                }
            }
            Msg::ToggleLibrary => {
                self.cfg.library_open = !self.cfg.library_open;
                self.cfg.save();
            }
            Msg::PickMvDir => tools::pick("mv_dir", true, &self.cfg.mv_dir),
            Msg::OpenEagle => {
                let cur = self.cfg.eagle.as_ref().filter(|e| self.eagle_libraries.contains(&e.library));
                let Some(library) = cur.map(|e| e.library.clone()).or_else(|| self.eagle_libraries.first().cloned()) else { return Task::none() };
                eagle::load(library.clone());
                self.eagle_picker = Some(EaglePicker { library, index: None, folder: cur.map(|e| e.folder.clone()), subfolders: cur.is_none_or(|e| e.subfolders) });
            }
            Msg::CloseEagle => self.eagle_picker = None,
            Msg::EagleLibrary(library) => {
                if let Some(p) = &mut self.eagle_picker {
                    eagle::load(library.clone());
                    *p = EaglePicker { library, index: None, folder: None, subfolders: p.subfolders };
                }
            }
            Msg::EagleFolder(id) => {
                if let Some(p) = &mut self.eagle_picker {
                    p.folder = Some(id);
                }
            }
            Msg::EagleSubfolders(on) => {
                if let Some(p) = &mut self.eagle_picker {
                    p.subfolders = on;
                }
            }
            Msg::UseEagleFolder => self.use_eagle_folder(),
            Msg::PickGenericDir => tools::pick("generic_dir", true, &self.cfg.generic_dir),
            Msg::SetDevice(d) => {
                // 一覧の文字はそのまま機器の名前(先頭の「既定の入力」だけは空 = 既定)
                self.cfg.device = if d.starts_with(view::DEFAULT_INPUT) { String::new() } else { d };
                self.cfg.legacy_device = None;
                self.cfg.save();
                self.notice("音声入力を変えました。「適用して起動し直す」で反映します");
            }
            Msg::RefreshDevices => tools::list_devices(self.paths.matcher.clone()),
            Msg::SetDisplay(i) => {
                self.cfg.display = i;
                self.cfg.save();
                engine::send(cmd::set_output(i, self.cfg.fullscreen));
            }
            Msg::SetFullscreen(f) => {
                self.cfg.fullscreen = f;
                self.cfg.save();
                engine::send(cmd::set_output(self.cfg.display, f));
            }
            Msg::PreviewFps(f) => {
                self.cfg.preview_fps = f;
                self.cfg.save();
                pace::set_preview_fps(f);
                if f == 0 {
                    self.preview_frame = None;
                    self.preview = None;
                }
            }
            Msg::ApplyRestart => {
                self.cfg.save();
                self.restart_engine();
            }
            Msg::RebuildLibrary => {
                self.refresh_library_list(EagleThen::Rebuild);
                self.rebuild_library(true);
            }
            Msg::StopEngine => engine::control(engine::Ctl::Stop),
            Msg::HoverLayer(l) => self.hover_layer = l,
            Msg::HoverClip(c) => {
                if let Some((l, _)) = &c {
                    self.hover_layer = Some(l.clone());
                }
                self.hover_clip = c;
            }
            Msg::UnhoverLayer(l) => {
                if self.hover_layer.as_deref() == Some(l.as_str()) {
                    self.hover_layer = None;
                }
            }
            Msg::UnhoverClip(l, i) => {
                let k = (l, i);
                if self.hover_clip.as_ref() == Some(&k) {
                    self.hover_clip = None;
                }
                if self.clip_menu.as_ref() == Some(&k) {
                    self.clip_menu = None;
                }
            }
            Msg::ClipMenu(m) => self.clip_menu = m,
            Msg::Trigger(l, i) => self.trigger(&l, i),
            Msg::ToggleSlot(l, i) => {
                let before = self.set_layer(&l).map(|x| x.on_indices().len()).unwrap_or(0);
                let Some(c) = self.set_layer_mut(&l).and_then(|x| x.clips.get_mut(i)) else { return Task::none() };
                c.on = !c.on;
                self.key_flash = Some(("O", Instant::now()));
                self.apply_slots(&l, before, true);
            }
            Msg::StepBeats(l, n) => {
                let Some(s) = self.set_layer_mut(&l) else { return Task::none() };
                s.step_beats = n;
                let on = s.on_indices().len();
                self.mark_dirty();
                if on >= 2 && self.engine_sequences() {
                    self.apply_slots(&l, on, false);
                }
            }
            Msg::StopLayer(l) => {
                self.key_flash = Some(("S", Instant::now()));
                engine::send(cmd::stop_layer(&l));
                if let Some(s) = self.set_layer_mut(&l) {
                    s.playing = None;
                    // 012:停止はすべて off
                    for c in &mut s.clips {
                        c.on = false;
                    }
                }
                self.mark_dirty();
            }
            Msg::Opacity(l, v) => {
                self.opacity_local.insert(l.clone(), (v, Instant::now()));
                // 最後に動かしてから、エンジンの state に反映されるまでを測る
                self.pending_opacity = Some((l.clone(), v, Instant::now()));
                engine::send(cmd::set_opacity(&l, v));
                if let Some(s) = self.set_layer_mut(&l) {
                    s.opacity = v;
                }
                self.mark_dirty();
            }
            Msg::OpacityReset(l) => return self.handle(Msg::Opacity(l, 1.0)),
            Msg::Link(l, v) => {
                engine::send(cmd::set_link(&l, &v));
                if let Some(s) = self.set_layer_mut(&l) {
                    s.link = v;
                }
                self.mark_dirty();
            }
            Msg::Blend(l, v) => {
                engine::send(cmd::set_blend(&l, &v));
                if let Some(s) = self.set_layer_mut(&l) {
                    s.blend = v;
                }
                self.mark_dirty();
            }
            Msg::AddLayer => {
                let id = self.new_layer_id();
                let n = self.set.layers.len();
                let name = format!("レイヤー {}", n);
                self.set.layers.push(SetLayer { id: id.clone(), name: name.clone(), color: (n + 2) % 8, ..Default::default() });
                engine::send(cmd::add_layer(&id, &name, n));
                self.mark_dirty();
            }
            Msg::RemoveLayer(l) => {
                if l != "auto" {
                    engine::send(cmd::remove_layer(&l));
                    self.set.layers.retain(|x| x.id != l);
                    self.mark_dirty();
                }
            }
            Msg::MoveLayer(l, d) => {
                if let Some(i) = self.set.layers.iter().position(|x| x.id == l) {
                    let j = (i as i32 + d).clamp(0, self.set.layers.len() as i32 - 1) as usize;
                    if i != j {
                        let x = self.set.layers.remove(i);
                        self.set.layers.insert(j, x);
                        engine::send(cmd::move_layer(&l, j));
                        self.mark_dirty();
                    }
                }
            }
            Msg::DragLayer(l) => self.dragging = Some(l),
            Msg::DragEnd => {
                if let (Some(src), Some(dst)) = (self.dragging.take(), self.hover_layer.clone()) {
                    let i = self.set.layers.iter().position(|x| x.id == src);
                    let j = self.set.layers.iter().position(|x| x.id == dst);
                    if let (Some(i), Some(j)) = (i, j) {
                        if i != j {
                            let x = self.set.layers.remove(i);
                            self.set.layers.insert(j, x);
                            engine::send(cmd::move_layer(&src, j));
                            self.mark_dirty();
                        }
                    }
                }
            }
            Msg::PickClips(l) => {
                let start = self.set_layer(&l).and_then(|x| x.clips.last()).and_then(|c| Path::new(&c.file).parent().map(|p| p.to_string_lossy().into_owned())).unwrap_or_else(|| self.cfg.generic_dir.clone());
                tools::pick(&format!("clips:{l}"), false, &start);
            }
            Msg::RemoveClip(l, i) => {
                // 再生中のクリップを外したら、そのレイヤーは空にする
                let live = self.layer_state(&l).and_then(|x| x.file.as_deref()).map(norm);
                let mut stop = false;
                let mut resend = None;
                if let Some(s) = self.set_layer_mut(&l) {
                    if i < s.clips.len() {
                        let before = s.on_indices().len();
                        let c = s.clips.remove(i);
                        // 012:on のスロットを外したら、残りの on で切り替えを送り直す
                        if c.on && before >= 2 {
                            resend = Some(before);
                        }
                        stop = s.playing == Some(i) || live.as_deref() == Some(norm(&c.file).as_str());
                        s.playing = match s.playing {
                            Some(p) if p == i => None,
                            Some(p) if p > i => Some(p - 1),
                            p => p,
                        };
                        if stop {
                            s.playing = None;
                        }
                    }
                }
                if let Some(before) = resend {
                    self.apply_slots(&l, before, false);
                } else if stop {
                    engine::send(cmd::stop_layer(&l));
                }
                self.hover_clip = None;
                self.clip_menu = None;
                self.mark_dirty();
            }
            Msg::ToggleClipLoop(l, i) => {
                let mut resend = None;
                if let Some(s) = self.set_layer_mut(&l) {
                    let on = s.on_indices().len();
                    if let Some(c) = s.clips.get_mut(i) {
                        c.looped = !c.looped;
                        // 012:切り替え中のスロットなら、ループの指定を送り直す
                        if c.on && on >= 2 {
                            resend = Some(on);
                        }
                    }
                }
                if let Some(before) = resend.filter(|_| self.engine_sequences()) {
                    self.apply_slots(&l, before, false);
                }
                self.clip_menu = None;
                self.mark_dirty();
            }
            Msg::SetName(n) => {
                self.set.name = n;
                self.mark_dirty();
            }
            Msg::SaveSet => self.save_set(),
            Msg::LoadSet => tools::pick("set", false, &config::sets_dir().to_string_lossy()),
            Msg::NewSet => {
                let base = config::sets_dir();
                let p = (1..).map(|i| base.join(format!("set{i}.json"))).find(|p| !p.exists()).unwrap();
                self.set_path = p;
                self.set.name = file_stem(&self.set_path.to_string_lossy());
                self.save_set();
            }
            Msg::Shot(s) => {
                if let Some(p) = &self.args.screenshot {
                    match write_png(p, &s) {
                        Ok(_) => eprintln!("画面を書きました: {}", p.display()),
                        Err(e) => eprintln!("画面を書けません: {e}"),
                    }
                }
                return self.test_exit();
            }
        }
        Task::none()
    }

    /// 確かめる用の終わり方(--screenshot / --exit-after)
    fn test_exit(&mut self) -> Task<Msg> {
        self.auto_save(true);
        if self.args.stop_engine_on_exit {
            let (tx, rx) = std::sync::mpsc::channel();
            engine::control(engine::Ctl::StopAndNotify(tx));
            let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        }
        iced::exit()
    }

    fn on_bg(&mut self, ev: Bg) -> Task<Msg> {
        match ev {
            Bg::Tick => {
                self.now = Instant::now();
                self.poll();
                self.perf = perf::snapshot(|| self.perf_extra());
                if self.args.test_tempo {
                    self.test_tempo();
                }
                if self.args.test_ops && self.connected() && self.test_ops_at.elapsed().as_secs_f64() >= 2.0 {
                    self.test_ops_at = Instant::now();
                    self.test_op();
                }
                if let Some((_, t)) = &self.error {
                    if t.elapsed().as_secs() > 15 {
                        self.error = None;
                    }
                }
                if let Some((_, t)) = &self.notice {
                    if t.elapsed().as_secs() > 6 {
                        self.notice = None;
                    }
                }
                if let Some(p) = self.args.screenshot.clone() {
                    let after = self.args.shot_after.unwrap_or(2.5);
                    let ready = self.st.is_some() && self.started.elapsed().as_secs_f64() > after;
                    if !self.shot_requested && (ready || self.started.elapsed().as_secs_f64() > after + 10.0) {
                        self.shot_requested = true;
                        let _ = p;
                        return window::latest().and_then(window::screenshot).map(Msg::Shot);
                    }
                }
                if let Some(x) = self.args.exit_after {
                    if self.started.elapsed().as_secs_f64() > x {
                        return self.test_exit();
                    }
                }
            }
            Bg::Conn(c) => {
                if c == Conn::Starting {
                    self.engine_fresh = true;
                    self.engine_started_wall = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
                    self.input_log = None;
                }
                if c != Conn::Connected {
                    self.st = None;
                    beat::clear();
                }
                if let Conn::Exited(m) | Conn::Failed(m) = &c {
                    self.error = Some((m.clone(), Instant::now()));
                }
                self.conn = c;
            }
            Bg::EnginePort(p, pp) => {
                self.cfg.engine_port = p;
                self.cfg.preview_port = pp;
                if !self.args.fake {
                    self.cfg.save();
                }
            }
            Bg::Line(m) => match m {
                Incoming::Hello { displays, .. } => {
                    self.displays = displays;
                    self.need_sync = true;
                }
                Incoming::State(s) => {
                    let first_file = s.mat.file.clone();
                    self.measure_reaction(&s);
                    // 012:確かめる用(--perf-log のとき):切り替えの番号が変わったら標準エラーに書く
                    if self.args.perf_log.is_some() {
                        self.log_sequence(&s);
                    }
                    self.st = Some(*s);
                    self.st_at = Instant::now();
                    if self.need_sync {
                        self.need_sync = false;
                        self.sync_to_engine();
                    }
                    self.adopt_layers();
                    if let Some(f) = first_file {
                        if !self.thumb_req.contains(&f) {
                            self.request_thumbs();
                        }
                    }
                }
                Incoming::Error(e) => self.error = Some((e, Instant::now())),
            },
            Bg::Library(e) => match e {
                LibEvent::Started { total } => {
                    self.lib.building = true;
                    self.lib.total = total;
                }
                LibEvent::Item { file, status, error } => {
                    self.lib.items.insert(norm(&file), LibItem { status, error });
                }
                LibEvent::Finished { ok, missing, message } => {
                    self.lib.building = false;
                    // 作っている間に動画が増減したか、選び直されたか、見つからなくなった。
                    // 一覧が落ち着いたら Bg::Files が届いて作り直す(いまできた分は使い回せる)
                    if missing || self.lib.building_sig != self.library_sig() {
                        watch::rescan();
                    }
                    if missing {
                        self.refresh_library_items();
                        self.lib.message = "MV が見つからないので、照合データを更新しませんでした。ドライブをつなぎ直すと、自動で作り直します".into();
                        self.error = Some((self.lib.message.clone(), Instant::now()));
                    } else if ok {
                        self.on_library_built();
                    } else {
                        self.lib.message = format!("照合データを作れませんでした: {message}");
                        self.error = Some((self.lib.message.clone(), Instant::now()));
                    }
                }
            },
            Bg::Devices(d) => match d {
                Ok(v) => {
                    self.devices = v;
                    self.devices_state = Some(Ok(()));
                }
                Err(e) => self.devices_state = Some(Err(e)),
            },
            Bg::Eagle(library, r) => self.on_eagle(library, r),
            Bg::Files(source, files) => {
                // 選び直す前のフォルダの一覧が、遅れて届くことがある
                if self.cfg.mv_source() == Some(source) && !self.lib.loading {
                    self.lib.files = files;
                    // 作っている間に届いた分は、作り終えたあとにもう一度届く
                    if !self.lib.building {
                        self.lib.message.clear();
                        self.check_library();
                    }
                }
            }
            Bg::Picked { purpose, paths } => {
                let first = paths.first().cloned();
                match purpose.as_str() {
                    "mv_dir" => {
                        if let Some(p) = first {
                            let s = p.to_string_lossy().into_owned();
                            if s != self.cfg.mv_dir || self.cfg.eagle.is_some() {
                                self.cfg.mv_dir = s;
                                self.cfg.eagle = None;
                                let set_generic = self.cfg.generic_dir.is_empty();
                                if set_generic {
                                    self.cfg.generic_dir = self.cfg.mv_dir.clone();
                                }
                                self.cfg.save();
                                watch::set(self.cfg.mv_source());
                                self.refresh_library_list(EagleThen::Rebuild);
                                self.refresh_counts();
                                if self.lib.files.is_empty() {
                                    self.lib.message = "このフォルダに動画が見つかりません".into();
                                    self.error = Some((format!("このフォルダに動画が見つかりません: {}", self.cfg.mv_dir), Instant::now()));
                                } else {
                                    self.lib.message = format!("動画が {} 本見つかりました", self.lib.files.len());
                                    // 照合データがまだなければ、できたときにエンジンが起動して反映される
                                    if set_generic && !self.engine_opts().hold {
                                        self.notice(format!("汎用素材も同じフォルダにしました(動画 {} 本)。「適用して起動し直す」で反映します", self.generic_count));
                                    }
                                    self.rebuild_library(false);
                                }
                            }
                        }
                    }
                    "generic_dir" => {
                        if let Some(p) = first {
                            self.cfg.generic_dir = p.to_string_lossy().into_owned();
                            self.cfg.save();
                            self.refresh_counts();
                            if self.generic_count == 0 {
                                self.error = Some((format!("このフォルダに動画が見つかりません: {}(MV がないときは黒になります)", self.cfg.generic_dir), Instant::now()));
                            } else {
                                self.notice(format!("汎用素材のフォルダを変えました(動画 {} 本)。「適用して起動し直す」で反映します", self.generic_count));
                            }
                        }
                    }
                    "set" => {
                        if let Some(p) = first {
                            match SetFile::load(&p) {
                                Some(s) => {
                                    // 前のセットの手動レイヤーをエンジンから外し、新しいものを入れる
                                    for l in &self.set.layers {
                                        if l.id != "auto" && !s.layers.iter().any(|x| x.id == l.id) {
                                            engine::send(cmd::remove_layer(&l.id));
                                        }
                                    }
                                    self.set = s;
                                    self.set_path = p;
                                    self.engine_fresh = true;
                                    self.sync_to_engine();
                                    self.cfg.last_set = Some(self.set_path.clone());
                                    self.cfg.save();
                                    self.request_thumbs();
                                }
                                None => self.error = Some(("セットを読めません".into(), Instant::now())),
                            }
                        }
                    }
                    p if p.starts_with("clips:") => {
                        let l = p.trim_start_matches("clips:").to_string();
                        self.add_clips(&l, paths);
                    }
                    _ => {}
                }
            }
            Bg::Thumb { file, w, h, rgba } => {
                self.thumbs.insert(file, image::Handle::from_rgba(w, h, rgba));
            }
            Bg::Preview { w, h, rgba } => {
                if self.args.screenshot.is_some() {
                    // 画面写真は tiny-skia で描くので、画像の部品を使う
                    self.preview = Some(image::Handle::from_rgba(w, h, rgba));
                } else {
                    self.preview_ver += 1;
                    self.preview_frame = Some(std::sync::Arc::new(preview_gpu::Frame { version: self.preview_ver, w, h, rgba }));
                }
            }
        }
        Task::none()
    }

    fn on_key(&mut self, ev: keyboard::Event) -> Task<Msg> {
        let keyboard::Event::KeyPressed { key, modifiers, repeat, .. } = ev else {
            if let keyboard::Event::ModifiersChanged(m) = ev {
                self.modifiers = m;
            }
            return Task::none();
        };
        let pending = self.match_state() == "pending";
        let fine = modifiers.shift();
        let m = match key.as_ref() {
            Key::Named(Named::F2) => Some(Msg::ToggleSettings),
            // Mac のノートでは F2 に fn が要るので、macOS で設定を開く ⌘, でも開く
            Key::Character(",") if cfg!(target_os = "macos") && modifiers.command() => Some(Msg::ToggleSettings),
            Key::Named(Named::Escape) if self.closing => Some(Msg::CloseCancel),
            Key::Named(Named::Enter) if self.closing => Some(Msg::CloseKeepEngine),
            Key::Named(Named::Escape) if self.eagle_picker.is_some() => Some(Msg::CloseEagle),
            Key::Named(Named::Enter) if pending => Some(Msg::Confirm),
            Key::Named(Named::Escape) if pending => Some(Msg::Reject),
            Key::Named(Named::Escape) if self.clip_menu.is_some() => Some(Msg::ClipMenu(None)),
            Key::Named(Named::Escape) if self.settings_open => Some(Msg::ToggleSettings),
            Key::Named(Named::Delete) if !repeat => Some(Msg::Release),
            // Mac のキーボードの delete は Backspace として届く
            Key::Named(Named::Backspace) if cfg!(target_os = "macos") && !repeat => Some(Msg::Release),
            Key::Named(Named::ArrowUp) => Some(Msg::LatencyDelta(if fine { 1 } else { 5 })),
            Key::Named(Named::ArrowDown) => Some(Msg::LatencyDelta(if fine { -1 } else { -5 })),
            Key::Named(Named::Space) if !repeat => self.hover_clip.clone().map(|(l, i)| Msg::Trigger(l, i)),
            Key::Character(c) => match c.to_lowercase().as_str() {
                "s" if modifiers.command() => Some(Msg::SaveSet),
                // 012:タップ(押した時刻を 1 拍として数える)。ホバー中のクリップの on/off
                "t" if !repeat => Some(Msg::Tap),
                "o" if !repeat => self.hover_clip.clone().map(|(l, i)| Msg::ToggleSlot(l, i)),
                "r" if !repeat => Some(Msg::Relock),
                "[" | "{" => Some(Msg::Nudge(if fine { -1 } else { -10 })),
                "]" | "}" => Some(Msg::Nudge(if fine { 1 } else { 10 })),
                "\\" | "_" => Some(Msg::NudgeReset),
                "m" if !repeat => {
                    let cur = self.st.as_ref().and_then(|s| s.mat.mode.clone()).unwrap_or(self.cfg.mode.clone());
                    Some(Msg::SetMode(if cur == "confirm" { "auto".into() } else { "confirm".into() }))
                }
                "i" if !repeat => {
                    let cur = self.cfg.reanalysis_sec;
                    let i = REANALYSIS_CHOICES.iter().position(|x| *x == cur).unwrap_or(0);
                    Some(Msg::Reanalysis(REANALYSIS_CHOICES[(i + 1) % 3]))
                }
                "l" if !repeat => Some(Msg::ToggleLibrary),
                "s" if !repeat => self.hover_layer.clone().filter(|l| l != "auto").map(Msg::StopLayer),
                // ホバー中のクリップをスロットから外す(Delete は「MVを下げる」)
                "x" if !repeat && !modifiers.command() => self.hover_clip.clone().map(|(l, i)| Msg::RemoveClip(l, i)),
                _ => None,
            },
            _ => None,
        };
        match m {
            Some(m) => self.handle(m),
            None => Task::none(),
        }
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            bg::subscription().map(Msg::Bg),
            keyboard::listen().map(Msg::Key),
            window::events().map(|(_, e)| Msg::Win(e)),
            window::close_requests().map(|_| Msg::CloseRequested),
            iced::event::listen_with(|e, _, _| match e {
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                    pace::input();
                    Some(Msg::DragEnd)
                }
                // 011:入力の時刻だけ覚える(知らせは出さないので描き直しは起きない)
                iced::Event::Mouse(_) | iced::Event::Keyboard(_) | iced::Event::Touch(_) => {
                    pace::input();
                    None
                }
                _ => None,
            }),
        ])
    }
}

/// 画面写真用:クリップがそれらしく並んだセット
fn demo_set(set: &mut SetFile) {
    let mk = |n: &str| Clip { file: format!("C:\\v\\{n}.mp4"), looped: true, speed: 1.0, on: false };
    *set = SetFile {
        name: "金曜クラブ".into(),
        layers: vec![
            SetLayer {
                id: "generic".into(),
                name: "汎用素材".into(),
                color: 1,
                link: "when_no_match".into(),
                clips: ["water_loop_03", "wave_slow", "ink_bloom", "rain_glass", "bubbles_up"].iter().enumerate().map(|(i, n)| Clip { on: matches!(i, 0 | 2 | 3), ..mk(n) }).collect(),
                step_beats: 2,
                ..Default::default()
            },
            SetLayer { id: "auto".into(), name: "自動(MV)".into(), color: 0, ..Default::default() },
            SetLayer {
                id: "logo".into(),
                name: "ロゴ".into(),
                color: 2,
                clips: ["logo_white", "logo_outline", "logo_glitch"].iter().map(|n| mk(n)).chain([Clip { file: "C:\\v\\logo_still.png".into(), looped: true, speed: 1.0, on: true }]).collect(),
                ..Default::default()
            },
        ],
    };
}

fn write_png(p: &Path, s: &window::Screenshot) -> Result<(), String> {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let f = std::fs::File::create(p).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), s.size.width, s.size.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    // 窓の写真は透明度が 0 のことがあるので不透明にする
    let mut px = s.rgba.to_vec();
    for a in px.iter_mut().skip(3).step_by(4) {
        *a = 255;
    }
    w.write_image_data(&px).map_err(|e| e.to_string())
}


fn main() -> iced::Result {
    let args = parse_args();
    if args.screenshot.is_some() && std::env::var_os("ICED_BACKEND").is_none() {
        // wgpu の窓の写真では文字が抜けることがある(画面の表示は正常)。写真のときだけ CPU 描画にする
        std::env::set_var("ICED_BACKEND", "tiny-skia");
    }
    if args.fake {
        config::NO_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    bg::init();
    perf::init(args.perf_log.clone());
    pace::set_disabled(args.no_pace);
    let no_pace = args.no_pace;
    let size = args.size;
    let scale = args.scale;
    let a2 = args.clone();
    let app = iced::application(move || App::boot(a2.clone()), App::update, view::view)
        .title(|a: &App| {
            let name = if a.set.name.is_empty() { "新しいセット".to_string() } else { a.set.name.clone() };
            format!("VJ Preview — {name}")
        })
        .subscription(App::subscription)
        .theme(|_: &App| view::theme())
        .style(|_, th| ui_kit::theme::base_style(th))
        .window_size(iced::Size::new(size.0, size.1))
        .exit_on_close_request(false)
        .scale_factor(move |_: &App| scale)
        // 011:MSAA は使わない(使っている部品がなく、内蔵 GPU のメモリ帯域を食うだけ)。--no-pace のときは 011 より前のまま
        .antialiasing(no_pace);
    ui_kit::setup(app).run()
}
