//! 偽のエンジン。制御プロトコルを話し、状態をそれらしく変える(開発と確認用)。
use crate::protocol::{Display, Layer, Match, Matcher, Output, Sequence, State, Tempo};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SONGS: [(&str, f64); 3] = [
    ("Lumen Tide — Blue Hour", 245.0),
    ("Glass Harbor", 212.0),
    ("Night Swim (Extended)", 301.0),
];

struct Sim {
    st: State,
    phase_t: f64,
    song: usize,
    mode: String,
    start_locked: bool,
    // 012:マスターテンポ(none = テンポを出さない古いエンジンのまね)
    tempo_kind: String,
    /// 拍の通し位置(beat_count + beat_phase)
    beats: f64,
    /// 解析の倍率(tempo_scale)
    scale: f64,
    taps: Vec<Instant>,
}

/// 偽の「解析の値」
const FAKE_BPM: f64 = 124.0;

impl Sim {
    fn new(start_locked: bool, tempo_kind: &str) -> Self {
        let mut st = State::default();
        st.output = Output {
            display: Some(1),
            fullscreen: true,
            width: 1920,
            height: 1080,
            fps: Some(60.0),
            frame_ms_p50: Some(16.7),
            frame_ms_p95: Some(17.1),
            frame_ms_max: Some(18.0),
            work_ms_p50: Some(0.6),
            work_ms_p95: Some(1.2),
            work_ms_max: Some(2.4),
            late_frames: Some(0),
            late_frames_10s: Some(0),
            decode_stalls: Some(0),
            decode_stalls_10s: Some(0),
            unpresented_10s: Some(0),
            refresh_hz: Some(60.0),
            focused: Some(false),
            minimized: Some(false),
        };
        st.matcher = Matcher { alive: true, ended: false, line_age: Some(0.2), level_db: Some(-18.0) };
        st.mat = Match {
            state: "listening".into(),
            nudge_ms: Some(0.0),
            latency_ms: Some(40.0),
            reanalysis_sec: Some(15.0),
            mode: Some("auto".into()),
            ..Default::default()
        };
        st.layers = vec![
            Layer {
                id: "generic".into(),
                kind: "manual".into(),
                name: "汎用素材".into(),
                link: "when_no_match".into(),
                file: Some("C:\\v\\water_loop_03.mp4".into()),
                pos: Some(0.0),
                duration: Some(16.0),
                ..Default::default()
            },
            Layer { id: "auto".into(), kind: "auto".into(), name: "自動(MV)".into(), link: "always".into(), ..Default::default() },
        ];
        let kind = if tempo_kind.is_empty() { "auto".to_string() } else { tempo_kind.to_string() };
        if kind != "none" {
            st.tempo = Some(Tempo {
                bpm: if kind == "manual" { 130.0 } else { FAKE_BPM },
                source: if kind == "auto" { "auto".into() } else { kind.clone() },
                beat_count: 0.0,
                beat_phase: 0.0,
                detected_bpm: Some(FAKE_BPM),
                detected_conf: Some(if kind == "hold" { 0.2 } else { 0.82 }),
                scale: Some(1.0),
            });
        }
        let mut s = Sim { st, phase_t: 0.0, song: 0, mode: "auto".into(), start_locked, tempo_kind: kind, beats: 0.0, scale: 1.0, taps: vec![] };
        if start_locked {
            s.lock(102.3);
        }
        s
    }

    fn lock(&mut self, pos: f64) {
        let (name, dur) = SONGS[self.song % SONGS.len()];
        let m = &mut self.st.mat;
        m.state = "locked".into();
        m.song = Some(name.into());
        m.file = Some(format!("C:\\mv\\{name}.mp4"));
        m.pos = Some(pos);
        m.duration = Some(dur);
        m.speed = Some(1.03);
        m.conf = Some(85.0);
        m.locked_for = Some(0.0);
        m.refined_ago = Some(0.0);
        m.next_refine_in = m.reanalysis_sec.filter(|s| *s > 0.0);
        m.correcting = Some(false);
        self.phase_t = 0.0;
    }

    fn unlock(&mut self, to: &str) {
        let m = &mut self.st.mat;
        m.state = to.into();
        if to == "listening" {
            m.song = None;
            m.file = None;
            m.pos = None;
            m.duration = None;
            m.speed = None;
            m.conf = None;
            m.locked_for = None;
            m.refined_ago = None;
            m.next_refine_in = None;
            m.correcting = None;
        }
        self.phase_t = 0.0;
    }

    /// 012:テンポを進め、拍の頭で切り替えを進める
    fn step_tempo(&mut self, dt: f64) {
        let t = self.st.time;
        let kind = self.tempo_kind.clone();
        let Some(tp) = self.st.tempo.as_mut() else { return };
        // 解析の値は少しふらつく。hold のまねでは確信度が低いまま
        let det = FAKE_BPM * (1.0 + 0.002 * (t * 0.7).sin());
        tp.detected_bpm = Some(det);
        tp.detected_conf = Some(if kind == "hold" { 0.2 + 0.05 * (t * 0.5).sin() } else { 0.8 + 0.1 * (t * 0.2).sin() });
        if tp.source == "auto" || tp.source == "hold" {
            if tp.detected_conf.unwrap_or(0.0) < 0.35 {
                tp.source = "hold".into();
            } else {
                tp.source = "auto".into();
                let target = det * self.scale;
                tp.bpm += (target - tp.bpm) * (dt * 2.0).min(1.0);
            }
        }
        let before = self.beats.floor();
        self.beats += dt * tp.bpm / 60.0;
        tp.beat_count = self.beats.floor();
        tp.beat_phase = self.beats - self.beats.floor();
        // 拍の頭を越えたら、step_beats で割り切れる拍で次へ
        let mut b = before + 1.0;
        while b <= self.beats.floor() {
            for l in &mut self.st.layers {
                if let Some(q) = l.sequence.as_mut() {
                    let step = q.step_beats.max(1.0) as i64;
                    if !q.files.is_empty() && (b as i64) % step == 0 {
                        q.index = ((q.index() + 1) % q.files.len()) as f64;
                        l.file = q.files.get(q.index()).cloned();
                    }
                }
            }
            b += 1.0;
        }
    }

    fn step(&mut self, dt: f64) {
        self.phase_t += dt;
        self.step_tempo(dt);
        let t = self.st.time;
        self.st.matcher.level_db = Some(-20.0 + 6.0 * (t * 1.7).sin() + 2.0 * (t * 7.3).sin());
        let state = self.st.mat.state.clone();
        match state.as_str() {
            "listening" if self.phase_t > 8.0 && !self.start_locked => {
                self.unlock("checking");
                self.st.mat.song = Some(SONGS[self.song % SONGS.len()].0.into());
            }
            "checking" if self.phase_t > 1.5 => {
                if self.mode == "confirm" {
                    self.unlock("pending");
                    self.st.mat.song = Some(SONGS[self.song % SONGS.len()].0.into());
                    self.st.mat.conf = Some(72.0);
                } else {
                    self.lock(20.0);
                }
            }
            "locked" => {
                let m = &mut self.st.mat;
                let sp = m.speed.unwrap_or(1.0);
                m.pos = Some(m.pos.unwrap_or(0.0) + dt * sp);
                m.locked_for = Some(m.locked_for.unwrap_or(0.0) + dt);
                m.refined_ago = Some(m.refined_ago.unwrap_or(0.0) + dt);
                m.conf = Some(80.0 + 10.0 * (t * 0.3).sin());
                if let Some(iv) = m.reanalysis_sec.filter(|s| *s > 0.0) {
                    let left = m.next_refine_in.unwrap_or(iv) - dt;
                    if left <= 0.0 {
                        m.refined_ago = Some(0.0);
                        m.next_refine_in = Some(iv);
                        m.correcting = Some(true);
                    } else {
                        m.next_refine_in = Some(left);
                    }
                } else {
                    m.next_refine_in = None;
                }
                if m.refined_ago.unwrap_or(0.0) > 2.0 {
                    m.correcting = Some(false);
                }
                // 画面写真用の固定状態でなければ 45 秒ほどで外れる
                if !self.start_locked && (self.phase_t > 45.0 || m.pos >= m.duration) {
                    self.unlock("releasing");
                    self.st.mat.fade_left = Some(2.0);
                }
            }
            "releasing" => {
                self.st.mat.fade_left = Some((2.0 - self.phase_t).max(0.0));
                if self.phase_t > 2.0 {
                    self.st.mat.fade_left = None;
                    self.song += 1;
                    self.unlock("listening");
                }
            }
            _ => {}
        }
        // auto レイヤーは match と同じ内容
        let locked = matches!(self.st.mat.state.as_str(), "locked" | "releasing");
        let (file, pos, dur) = (self.st.mat.file.clone(), self.st.mat.pos, self.st.mat.duration);
        for l in &mut self.st.layers {
            if l.kind == "auto" {
                l.file = if locked { file.clone() } else { None };
                l.pos = if locked { pos } else { None };
                l.duration = if locked { dur } else { None };
                l.link_factor = 1.0;
            } else {
                if l.file.is_some() {
                    let d = l.duration.unwrap_or(10.0).max(0.1);
                    l.pos = Some((l.pos.unwrap_or(0.0) + dt) % d);
                }
                l.link_factor = if l.link == "when_no_match" && self.st.mat.state == "locked" { 0.0 } else { 1.0 };
            }
        }
    }

    fn command(&mut self, v: &Value) {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        let layer_idx = |st: &State, id: &str| st.layers.iter().position(|l| l.id == id);
        match s("cmd").as_str() {
            "nudge" => {
                let m = &mut self.st.mat;
                m.nudge_ms = Some(if v.get("reset").and_then(|x| x.as_bool()).unwrap_or(false) { 0.0 } else { m.nudge_ms.unwrap_or(0.0) + f("ms") });
            }
            "set_latency" => self.st.mat.latency_ms = Some(f("ms")),
            "release" => {
                if matches!(self.st.mat.state.as_str(), "locked" | "checking" | "pending") {
                    self.unlock("releasing");
                    self.st.mat.fade_left = Some(2.0);
                }
            }
            "relock" => {
                if self.st.mat.state == "locked" {
                    self.st.mat.refined_ago = Some(0.0);
                    self.st.mat.correcting = Some(true);
                }
            }
            "set_reanalysis" => {
                let sec = f("sec");
                self.st.mat.reanalysis_sec = Some(sec);
                self.st.mat.next_refine_in = if sec > 0.0 { Some(sec) } else { None };
            }
            "set_output" => {
                self.st.output.display = v.get("display").and_then(|x| x.as_u64()).map(|x| x as usize);
                self.st.output.fullscreen = v.get("fullscreen").and_then(|x| x.as_bool()).unwrap_or(false);
            }
            "set_opacity" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    self.st.layers[i].opacity = f("value").clamp(0.0, 1.0) as f32;
                }
            }
            "trigger_clip" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    let l = &mut self.st.layers[i];
                    if l.kind != "auto" {
                        l.sequence = None;
                        l.file = Some(s("file"));
                        l.pos = Some(0.0);
                        l.duration = Some(12.0);
                    }
                }
            }
            "stop_layer" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    let l = &mut self.st.layers[i];
                    if l.kind != "auto" {
                        l.sequence = None;
                        l.file = None;
                        l.pos = None;
                        l.duration = None;
                    }
                }
            }
            "set_link" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    self.st.layers[i].link = s("link");
                }
            }
            "set_blend" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    self.st.layers[i].blend = s("mode");
                }
            }
            "add_layer" => {
                let id = s("id");
                if !id.is_empty() && layer_idx(&self.st, &id).is_none() {
                    let idx = (f("index") as usize).min(self.st.layers.len());
                    self.st.layers.insert(idx, Layer { id, name: s("name"), ..Default::default() });
                }
            }
            "remove_layer" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    if self.st.layers[i].kind != "auto" {
                        self.st.layers.remove(i);
                    }
                }
            }
            "move_layer" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    let l = self.st.layers.remove(i);
                    let idx = (f("index") as usize).min(self.st.layers.len());
                    self.st.layers.insert(idx, l);
                }
            }
            // 012:古いエンジンのまね(none)はテンポのコマンドを知らない
            "tap" | "bpm_adjust" | "set_bpm" | "tempo_scale" | "beat_resync" | "tempo_auto" | "set_sequence" if self.st.tempo.is_none() => {}
            "tap" => {
                let now = Instant::now();
                // 直近 2 秒のタップだけで決める(偽のエンジンなので簡単に)
                self.taps.retain(|t| now.duration_since(*t) < Duration::from_secs(2));
                self.taps.push(now);
                let tp = self.st.tempo.as_mut().unwrap();
                if self.taps.len() >= 2 {
                    let span = now.duration_since(self.taps[0]).as_secs_f64();
                    tp.bpm = (60.0 * (self.taps.len() - 1) as f64 / span).clamp(40.0, 240.0);
                    tp.source = "manual".into();
                    self.beats = self.beats.round();
                }
            }
            "bpm_adjust" => {
                let tp = self.st.tempo.as_mut().unwrap();
                tp.bpm = (tp.bpm + f("delta")).clamp(20.0, 300.0);
                tp.source = "manual".into();
            }
            "set_bpm" => {
                let tp = self.st.tempo.as_mut().unwrap();
                tp.bpm = f("bpm").clamp(20.0, 300.0);
                tp.source = "manual".into();
            }
            "tempo_scale" => {
                let k = f("factor");
                if k > 0.0 {
                    self.scale *= k;
                    let tp = self.st.tempo.as_mut().unwrap();
                    tp.bpm *= k;
                    tp.scale = Some(self.scale);
                }
            }
            "beat_resync" => self.beats = self.beats.ceil(),
            "tempo_auto" => {
                self.scale = 1.0;
                let tp = self.st.tempo.as_mut().unwrap();
                tp.source = "auto".into();
                tp.scale = Some(1.0);
            }
            "set_sequence" => {
                if let Some(i) = layer_idx(&self.st, &s("layer")) {
                    let files: Vec<String> = v.get("items").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|it| it.get("file").and_then(|f| f.as_str()).map(String::from)).collect()).unwrap_or_default();
                    let step = v.get("step_beats").and_then(|x| x.as_f64()).unwrap_or(1.0);
                    let l = &mut self.st.layers[i];
                    if l.kind != "auto" {
                        if files.is_empty() {
                            l.sequence = None;
                            l.file = None;
                        } else {
                            // いま出しているものが残っていれば、それから続ける
                            let idx = l.file.as_ref().and_then(|f| files.iter().position(|x| x == f)).unwrap_or(0);
                            l.file = files.get(idx).cloned();
                            if l.pos.is_none() {
                                l.pos = Some(0.0);
                                l.duration = Some(12.0);
                            }
                            l.sequence = Some(Sequence { files, index: idx as f64, step_beats: step });
                        }
                    }
                }
            }
            "set_mode" => {
                self.mode = s("mode");
                self.st.mat.mode = Some(self.mode.clone());
            }
            "confirm" => {
                if self.st.mat.state == "pending" {
                    self.lock(5.0);
                }
            }
            "reject" => {
                if self.st.mat.state == "pending" {
                    self.song += 1;
                    self.unlock("listening");
                }
            }
            _ => {}
        }
    }
}

/// 偽のエンジンを裏で立て、待っているポートを返す
pub fn spawn(start_locked: bool, tempo_kind: &str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("偽のエンジン: bind");
    let port = listener.local_addr().unwrap().port();
    let sim = Arc::new(Mutex::new(Sim::new(start_locked, tempo_kind)));
    {
        let sim = sim.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut last = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let now = Instant::now();
                let dt = (now - last).as_secs_f64();
                last = now;
                let mut s = sim.lock().unwrap();
                s.st.time = 1_794_000_000.0 + (now - t0).as_secs_f64();
                s.step(dt);
            }
        });
    }
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let sim = sim.clone();
            std::thread::spawn(move || serve(conn, sim));
        }
    });
    port
}

fn serve(conn: TcpStream, sim: Arc<Mutex<Sim>>) {
    let _ = conn.set_nodelay(true);
    let mut w = match conn.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let hello = json!({"type":"hello","protocol":1,"displays":[
        Display{index:0,name:"\\\\.\\DISPLAY1".into(),width:1920,height:1080},
        Display{index:1,name:"\\\\.\\DISPLAY2".into(),width:1920,height:1080}]});
    if writeln!(w, "{hello}").is_err() {
        return;
    }
    {
        let sim = sim.clone();
        let reader = BufReader::new(conn);
        std::thread::spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    sim.lock().unwrap().command(&v);
                }
            }
        });
    }
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let v = {
            let s = sim.lock().unwrap();
            let mut v = serde_json::to_value(&s.st).unwrap();
            v["type"] = json!("state");
            v
        };
        if writeln!(w, "{v}").is_err() {
            return;
        }
    }
}
