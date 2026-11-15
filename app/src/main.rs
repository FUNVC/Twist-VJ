//! 本体(操作画面)。エンジンは別プロセスで、制御プロトコル(docs/architecture/control-protocol.md)でつなぐ。
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod bg;
mod config;
mod engine;
mod fake;
mod protocol;
mod tokens;
mod tools;
mod view;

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
}

fn parse_args() -> Args {
    let mut a = Args { size: (1600.0, 900.0), fake_state: "locked".into(), ..Default::default() };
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
            "--fake-engine" => a.fake = true,
            "--fake-state" => a.fake_state = next(&mut i).unwrap_or_default(),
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
            "--size" => {
                if let Some(s) = next(&mut i) {
                    if let Some((w, h)) = s.split_once('x') {
                        a.size = (w.parse().unwrap_or(1600.0), h.parse().unwrap_or(900.0));
                    }
                }
            }
            other => eprintln!("知らない引数: {other}"),
        }
        i += 1;
    }
    a
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub player: PathBuf,
    pub matcher: PathBuf,
    pub builder: PathBuf,
    pub ffmpeg: PathBuf,
    pub library: PathBuf,
}

impl Paths {
    fn new(a: &Args) -> Self {
        let dir = a.bin_dir.clone().unwrap_or_else(|| {
            std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
        });
        Paths {
            player: a.player.clone().unwrap_or_else(|| dir.join("player.exe")),
            matcher: a.matcher.clone().unwrap_or_else(|| dir.join("matcher-live.exe")),
            builder: a.builder.clone().unwrap_or_else(|| dir.join("build-library.exe")),
            ffmpeg: a.ffmpeg.clone().unwrap_or_else(|| dir.join("ffmpeg.exe")),
            library: a.library.clone().unwrap_or_else(|| config::data_dir().join("library")),
        }
    }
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
    // 画面
    ToggleSettings,
    ToggleLibrary,
    // 設定
    PickMvDir,
    PickGenericDir,
    SetDevice(String),
    RefreshDevices,
    SetDisplay(usize),
    SetFullscreen(bool),
    ApplyRestart,
    RebuildLibrary,
    StopEngine,
    // レイヤーとクリップ
    HoverLayer(Option<String>),
    HoverClip(Option<(String, usize)>),
    UnhoverLayer(String),
    UnhoverClip(String, usize),
    Trigger(String, usize),
    StopLayer(String),
    Opacity(String, f32),
    OpacityReset(String),
    Link(String, String),
    Blend(String, String),
    AddLayer,
    RemoveLayer(String),
    MoveLayer(String, i32),
    PickClips(String),
    RemoveClip(String, usize),
    ToggleClipLoop(String, usize),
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
    pub devices: Vec<String>,
    pub lib: Library,
    pub swap_pending: bool,
    pub hover_layer: Option<String>,
    pub hover_clip: Option<(String, usize)>,
    pub flash: Option<(String, usize, Instant)>,
    pub key_flash: Option<(&'static str, Instant)>,
    pub opacity_local: HashMap<String, (f32, Instant)>,
    pub thumbs: HashMap<String, image::Handle>,
    pub thumb_req: HashSet<String>,
    pub preview: Option<image::Handle>,
    pub closing: bool,
    pub started: Instant,
    pub shot_requested: bool,
    pub modifiers: keyboard::Modifiers,
    pub now: Instant,
    pub win_width: f32,
}

const REANALYSIS_CHOICES: [u32; 3] = [0, 15, 30];

impl App {
    fn boot(args: Args) -> (Self, Task<Msg>) {
        let mut cfg = Config::load();
        let paths = Paths::new(&args);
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
        }
        let now = Instant::now();
        let mut app = App {
            settings_open: args.settings_open,
            args,
            cfg,
            paths,
            set,
            set_path,
            dirty: false,
            conn: Conn::Connecting,
            engine_fresh: false,
            need_sync: false,
            displays: vec![],
            st: None,
            st_at: now,
            error: None,
            notice: None,
            devices: vec![],
            lib: Library::default(),
            swap_pending: false,
            hover_layer: None,
            hover_clip: None,
            flash: None,
            key_flash: None,
            opacity_local: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_req: HashSet::new(),
            preview: None,
            closing: false,
            started: now,
            shot_requested: false,
            modifiers: keyboard::Modifiers::default(),
            now,
            win_width: 1600.0,
        };
        app.refresh_library_list();
        // エンジン
        let fake_port = app.args.fake.then(|| fake::spawn(app.args.fake_state == "locked"));
        let mut opts = app.engine_opts();
        opts.fake_port = fake_port;
        engine::start(opts);
        if !app.args.fake {
            engine::PREVIEW_PORT.store(app.cfg.preview_port, std::sync::atomic::Ordering::Relaxed);
            tools::preview();
            tools::list_devices(app.paths.matcher.clone());
            app.check_library_on_start();
        }
        (app, Task::none())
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
            hold: !lib_ok || self.lib.building,
            swap_library: None,
        }
    }

    fn restart_engine(&mut self, swap: Option<PathBuf>) {
        if self.args.fake {
            self.notice("偽のエンジンでは起動し直しません");
            return;
        }
        let mut o = self.engine_opts();
        if swap.is_some() {
            o.hold = false;
        }
        o.swap_library = swap;
        engine::control(engine::Ctl::Restart(o));
    }

    pub fn first_run(&self) -> bool {
        self.cfg.mv_dir.is_empty()
    }

    fn notice(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }

    fn refresh_library_list(&mut self) {
        self.lib.files = if self.cfg.mv_dir.is_empty() { vec![] } else { config::list_videos(&self.cfg.mv_dir) };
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
        s.push_str(&self.cfg.mv_dir);
        s
    }

    fn sig_path() -> PathBuf {
        config::data_dir().join("ui-library.sig")
    }

    /// 起動時:MV のフォルダが変わっていたら照合データを作り直す
    fn check_library_on_start(&mut self) {
        if self.cfg.mv_dir.is_empty() {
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
            _ => self.rebuild_library(),
        }
    }

    fn rebuild_library(&mut self) {
        if self.cfg.mv_dir.is_empty() || self.lib.building {
            return;
        }
        self.lib.building = true;
        self.lib.items.clear();
        self.lib.message = "照合データを作っています".into();
        let tmp = config::data_dir().join("library.new");
        tools::build_library(self.paths.builder.clone(), self.paths.ffmpeg.clone(), self.cfg.mv_dir.clone(), tmp);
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

    fn auto_save(&mut self) {
        // 本番中に失わないよう、変更はすぐ書く(未保存の印は「名前をつけて保存」していないことではなく、書けなかったときだけ)
        if self.dirty {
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
            // 流していたクリップを入れ直す(汎用素材の行にクリップがなければ、エンジンのフォルダ順送りのまま)
            for l in &self.set.layers {
                if l.id == "auto" {
                    continue;
                }
                if let Some(c) = l.playing.and_then(|i| l.clips.get(i)) {
                    engine::send(cmd::trigger_clip(&l.id, &c.file, c.looped, c.speed));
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
        engine::send(cmd::trigger_clip(layer, &c.file, c.looped, c.speed));
        self.flash = Some((layer.to_string(), idx, Instant::now()));
        if let Some(l) = self.set_layer_mut(layer) {
            l.playing = Some(idx);
        }
        self.mark_dirty();
    }

    fn add_clips(&mut self, layer: &str, paths: Vec<PathBuf>) {
        let vids: Vec<PathBuf> = paths
            .into_iter()
            .flat_map(|p| if p.is_dir() { config::list_videos(&p.to_string_lossy()) } else { vec![p] })
            .filter(|p| config::is_video(p))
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
        let t = self.handle(msg);
        self.auto_save();
        t
    }

    fn handle(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Bg(ev) => return self.on_bg(ev),
            Msg::Key(ev) => return self.on_key(ev),
            Msg::Win(ev) => match ev {
                window::Event::Resized(sz) => self.win_width = sz.width,
                window::Event::Opened { size, .. } => self.win_width = size.width,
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
                if !self.args.fake {
                    self.cfg.save();
                }
                return iced::exit();
            }
            Msg::CloseStopEngine => {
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
            Msg::PickGenericDir => tools::pick("generic_dir", true, &self.cfg.generic_dir),
            Msg::SetDevice(d) => {
                // 「 12: 名前 (…)」→ 番号
                let num = d.split(':').next().unwrap_or("").trim().to_string();
                self.cfg.device = if d.starts_with("既定") { String::new() } else { num };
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
            Msg::ApplyRestart => {
                self.cfg.save();
                self.restart_engine(None);
            }
            Msg::RebuildLibrary => self.rebuild_library(),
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
                if self.hover_clip.as_ref() == Some(&(l, i)) {
                    self.hover_clip = None;
                }
            }
            Msg::Trigger(l, i) => self.trigger(&l, i),
            Msg::StopLayer(l) => {
                self.key_flash = Some(("S", Instant::now()));
                engine::send(cmd::stop_layer(&l));
                if let Some(s) = self.set_layer_mut(&l) {
                    s.playing = None;
                }
                self.mark_dirty();
            }
            Msg::Opacity(l, v) => {
                self.opacity_local.insert(l.clone(), (v, Instant::now()));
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
            Msg::PickClips(l) => {
                let start = self.set_layer(&l).and_then(|x| x.clips.last()).and_then(|c| Path::new(&c.file).parent().map(|p| p.to_string_lossy().into_owned())).unwrap_or_else(|| self.cfg.generic_dir.clone());
                tools::pick(&format!("clips:{l}"), false, &start);
            }
            Msg::RemoveClip(l, i) => {
                if let Some(s) = self.set_layer_mut(&l) {
                    if i < s.clips.len() {
                        s.clips.remove(i);
                    }
                }
                self.hover_clip = None;
                self.mark_dirty();
            }
            Msg::ToggleClipLoop(l, i) => {
                if let Some(c) = self.set_layer_mut(&l).and_then(|s| s.clips.get_mut(i)) {
                    c.looped = !c.looped;
                }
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
                }
                if c != Conn::Connected {
                    self.st = None;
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
                LibEvent::Finished { ok, message } => {
                    self.lib.building = false;
                    if ok {
                        let sig = self.library_sig();
                        let _ = std::fs::write(Self::sig_path(), sig);
                        self.lib.message = "照合データを作りました。エンジンを起動し直します".into();
                        if self.args.fake {
                            let _ = std::fs::remove_dir_all(config::data_dir().join("library.new"));
                        } else {
                            self.restart_engine(Some(config::data_dir().join("library.new")));
                        }
                        self.lib.items.retain(|_, v| v.status != "analyzing");
                        if self.lib.items.is_empty() {
                            // --json を知らない版:作り終えたら songs.json から読む
                            for f in tools::library_files(&config::data_dir().join("library.new")) {
                                self.lib.items.insert(norm(&f), LibItem { status: "done".into(), error: None });
                            }
                        }
                    } else {
                        self.lib.message = format!("照合データを作れませんでした: {message}");
                        self.error = Some((self.lib.message.clone(), Instant::now()));
                    }
                }
            },
            Bg::Devices(d) => self.devices = d,
            Bg::Picked { purpose, paths } => {
                let first = paths.first().cloned();
                match purpose.as_str() {
                    "mv_dir" => {
                        if let Some(p) = first {
                            let s = p.to_string_lossy().into_owned();
                            if s != self.cfg.mv_dir {
                                self.cfg.mv_dir = s;
                                if self.cfg.generic_dir.is_empty() {
                                    self.cfg.generic_dir = self.cfg.mv_dir.clone();
                                }
                                self.cfg.save();
                                self.refresh_library_list();
                                self.rebuild_library();
                            }
                        }
                    }
                    "generic_dir" => {
                        if let Some(p) = first {
                            self.cfg.generic_dir = p.to_string_lossy().into_owned();
                            self.cfg.save();
                            self.notice("汎用素材のフォルダを変えました。「適用して起動し直す」で反映します");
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
            Bg::Preview { w, h, rgba } => self.preview = Some(image::Handle::from_rgba(w, h, rgba)),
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
            Key::Named(Named::Escape) if self.closing => Some(Msg::CloseCancel),
            Key::Named(Named::Enter) if self.closing => Some(Msg::CloseKeepEngine),
            Key::Named(Named::Enter) if pending => Some(Msg::Confirm),
            Key::Named(Named::Escape) if pending => Some(Msg::Reject),
            Key::Named(Named::Escape) if self.settings_open => Some(Msg::ToggleSettings),
            Key::Named(Named::Delete) if !repeat => Some(Msg::Release),
            Key::Named(Named::ArrowUp) => Some(Msg::LatencyDelta(if fine { 1 } else { 5 })),
            Key::Named(Named::ArrowDown) => Some(Msg::LatencyDelta(if fine { -1 } else { -5 })),
            Key::Named(Named::Space) if !repeat => self.hover_clip.clone().map(|(l, i)| Msg::Trigger(l, i)),
            Key::Character(c) => match c.to_lowercase().as_str() {
                "s" if modifiers.control() => Some(Msg::SaveSet),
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
        ])
    }
}

/// 画面写真用:クリップがそれらしく並んだセット
fn demo_set(set: &mut SetFile) {
    let mk = |n: &str| Clip { file: format!("C:\\v\\{n}.mp4"), looped: true, speed: 1.0 };
    *set = SetFile {
        name: "金曜クラブ".into(),
        layers: vec![
            SetLayer {
                id: "generic".into(),
                name: "汎用素材".into(),
                color: 1,
                link: "when_no_match".into(),
                clips: ["water_loop_03", "wave_slow", "ink_bloom", "rain_glass", "bubbles_up"].iter().map(|n| mk(n)).collect(),
                ..Default::default()
            },
            SetLayer { id: "auto".into(), name: "自動(MV)".into(), color: 0, ..Default::default() },
            SetLayer {
                id: "logo".into(),
                name: "ロゴ".into(),
                color: 2,
                clips: ["logo_white", "logo_outline", "logo_glitch"].iter().map(|n| mk(n)).collect(),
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
    let size = args.size;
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
        .antialiasing(true);
    ui_kit::setup(app).run()
}
