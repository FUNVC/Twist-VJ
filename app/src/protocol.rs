//! 制御プロトコル v1(docs/architecture/control-protocol.md)の型。知らない項目は無視する。
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Display {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Match {
    pub state: String,
    pub song: Option<String>,
    pub file: Option<String>,
    pub pos: Option<f64>,
    pub duration: Option<f64>,
    pub speed: Option<f64>,
    pub conf: Option<f64>,
    pub locked_for: Option<f64>,
    pub refined_ago: Option<f64>,
    pub next_refine_in: Option<f64>,
    pub correcting: Option<bool>,
    pub nudge_ms: Option<f64>,
    pub latency_ms: Option<f64>,
    pub reanalysis_sec: Option<f64>,
    pub mode: Option<String>,
    pub key_shift: Option<f64>,
    pub fade_left: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Matcher {
    pub alive: bool,
    /// 照合の側が終了した。alive が false でも、照合データを読んでいる間や入力の途切れでは false(古いエンジンにはない)
    pub ended: bool,
    pub line_age: Option<f64>,
    pub level_db: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Output {
    pub display: Option<usize>,
    pub fullscreen: bool,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    // 011:エンジンの計測(任意の項目。古いエンジンにはない)
    /// フレームの間隔(直近 10 秒の中央値・95%・最大、ms)
    pub frame_ms_p50: Option<f64>,
    pub frame_ms_p95: Option<f64>,
    pub frame_ms_max: Option<f64>,
    /// 1 フレームの処理(表示の待ちを除く)
    pub work_ms_p50: Option<f64>,
    pub work_ms_p95: Option<f64>,
    pub work_ms_max: Option<f64>,
    /// 間に合わなかったフレーム(間隔がリフレッシュの 1.5 倍を超えた)
    pub late_frames: Option<u64>,
    pub late_frames_10s: Option<u64>,
    /// デコードが間に合わず同じ絵を出した回数(動画のフレーム単位)
    pub decode_stalls: Option<u64>,
    pub decode_stalls_10s: Option<u64>,
    pub unpresented_10s: Option<u64>,
    pub refresh_hz: Option<f64>,
    pub focused: Option<bool>,
    pub minimized: Option<bool>,
}

/// 011:トップバーの「負荷」の段階
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// 古いエンジン(計測の項目がない)
    Unknown,
    Ok,
    /// ときどき遅れている(10 秒の 1% 以上のフレームが間に合わない、またはデコードが 10 秒に 3 回以上待った)
    Warn,
    /// 遅れが目に見える(10 秒の 1 割以上のフレームが間に合わない、またはデコードが 1 秒に 3 回以上待った)
    Bad,
}

impl Output {
    pub fn load(&self) -> Load {
        let (Some(late), Some(stalls)) = (self.late_frames_10s, self.decode_stalls_10s) else { return Load::Unknown };
        let hz = self.refresh_hz.filter(|h| *h > 1.0).unwrap_or(60.0);
        let ratio = late as f64 / (hz * 10.0);
        if ratio >= 0.1 || stalls >= 30 {
            Load::Bad
        } else if ratio >= 0.01 || stalls >= 3 {
            Load::Warn
        } else {
            Load::Ok
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Layer {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub opacity: f32,
    pub blend: String,
    pub link: String,
    pub link_factor: f32,
    pub file: Option<String>,
    pub pos: Option<f64>,
    pub duration: Option<f64>,
    /// v1.1:拍ごとの切り替え。使っていないレイヤーでは null
    #[serde(deserialize_with = "lenient")]
    pub sequence: Option<Sequence>,
}

/// v1.1:形が違う項目があっても state 全体を捨てないよう、読めなければ None にする
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// v1.1:レイヤーの切り替え(数は整数のはずだが、小数で来ても読めるよう f64 で受ける)
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Sequence {
    pub files: Vec<String>,
    /// いま出しているもの(files の番号)
    pub index: f64,
    pub step_beats: f64,
}

impl Sequence {
    pub fn index(&self) -> usize {
        self.index.max(0.0) as usize
    }
}

/// v1.1:マスターテンポ
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Tempo {
    pub bpm: f64,
    /// auto / hold / manual
    pub source: String,
    /// 起動からの拍の通し番号
    pub beat_count: f64,
    /// いまの拍の中での位置(0〜1)
    pub beat_phase: f64,
    pub detected_bpm: Option<f64>,
    pub detected_conf: Option<f64>,
    /// 約束にない追加の項目(B のエンジンが出す):いまの倍率(tempo_scale の結果)。なければ 1 とみなす
    pub scale: Option<f64>,
}

/// 解析の確信度がこれより低ければ「低い」と出す(エンジンが使わない値の目安。約束には閾値がないので仮)
pub const TEMPO_CONF_LOW: f64 = 0.4;
pub const TEMPO_CONF_HIGH: f64 = 0.7;

impl Default for Layer {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "manual".into(),
            name: String::new(),
            opacity: 1.0,
            blend: "normal".into(),
            link: "always".into(),
            link_factor: 1.0,
            file: None,
            pos: None,
            duration: None,
            sequence: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct State {
    pub time: f64,
    #[serde(rename = "match")]
    pub mat: Match,
    pub matcher: Matcher,
    pub output: Output,
    pub layers: Vec<Layer>,
    /// v1.1:マスターテンポ(古いエンジンにはない)
    #[serde(deserialize_with = "lenient")]
    pub tempo: Option<Tempo>,
}

fn r(v: Option<f64>, step: f64) -> String {
    v.map(|x| format!("{}", (x / step).round() as i64)).unwrap_or_else(|| "-".into())
}

/// 011:表示に使う桁に丸めた state の「鍵」。
/// 1 つめ(大きな変化):照合の状態・曲・レイヤーの並びとファイル・出力先・負荷の段階など。変わったらすぐ画面に渡す。
/// 2 つめ(小さな変化):位置の秒・速度・メーター・数字など。操作画面の状態に合わせた間隔で渡す
pub fn view_keys(s: &State) -> (String, String) {
    let m = &s.mat;
    let conf_bucket = match m.conf.unwrap_or(0.0) {
        v if v >= 40.0 => 3,
        v if v >= 25.0 => 2,
        v if v > 0.0 => 1,
        _ => 0,
    };
    let silent = s.matcher.level_db.is_some_and(|d| d < -55.0);
    let mut major = format!(
        "{}|{:?}|{:?}|{:?}|{}|{}|{:?}|{}|{}|{}|{}|{:?}|{}x{}|{}|{:?}",
        m.state,
        m.song,
        m.file,
        m.mode,
        m.correcting == Some(true),
        conf_bucket,
        m.reanalysis_sec.map(|x| x.round() as i64),
        r(m.nudge_ms, 1.0),
        r(m.latency_ms, 1.0),
        s.matcher.alive,
        silent,
        s.output.display,
        s.output.width,
        s.output.height,
        s.output.fullscreen,
        s.output.load(),
    );
    // v1.1:テンポの出どころと確信度の段階はすぐ渡す。拍の点滅は state を待たずに手元で進める(beat.rs)
    match &s.tempo {
        Some(t) => {
            let conf = match t.detected_conf {
                None => 0,
                Some(c) if c < TEMPO_CONF_LOW => 1,
                Some(c) if c < TEMPO_CONF_HIGH => 2,
                Some(_) => 3,
            };
            major.push_str(&format!("|T:{}:{}:{}", t.source, conf, r(t.scale, 0.01)));
        }
        None => major.push_str("|T-"),
    }
    for l in &s.layers {
        // 切り替えの番号が進んだら、いま出しているスロットの表示をすぐ変える
        if let Some(q) = &l.sequence {
            major.push_str(&format!("|Q{}:{}:{}", q.files.len(), q.index(), q.step_beats));
        }
        let lf = if l.link_factor <= 0.0 { 0 } else if l.link_factor < 0.5 { 1 } else { 2 };
        major.push_str(&format!("|{}:{}:{}:{}:{}:{}:{}:{:?}", l.id, l.kind, l.name, (l.opacity * 100.0).round() as i32, l.blend, l.link, lf, l.file));
    }
    let o = &s.output;
    let mut minor = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        r(m.pos, 1.0),
        r(m.duration, 1.0),
        r(m.speed, 0.001),
        r(m.refined_ago, 1.0),
        r(m.next_refine_in, 1.0),
        r(m.fade_left, 0.1),
        r(m.key_shift, 1.0),
        r(s.matcher.level_db, 1.0),
        r(o.fps, 1.0),
        r(o.frame_ms_p95, 0.1),
        r(o.late_frames_10s.map(|x| x as f64), 1.0),
        r(o.decode_stalls_10s.map(|x| x as f64), 1.0),
    );
    if let Some(t) = &s.tempo {
        minor.push_str(&format!("|{}|{}", r(Some(t.bpm), 0.1), r(t.detected_bpm, 0.1)));
    }
    for l in &s.layers {
        // クリップの進み具合の棒(幅 140 程度)は 0.5 秒刻みで十分
        minor.push_str(&format!("|{}:{}", r(l.pos, 0.5), r(l.duration, 0.5)));
    }
    (major, minor)
}

/// エンジンから届く1行
#[derive(Debug, Clone)]
pub enum Incoming {
    Hello { protocol: u32, displays: Vec<Display> },
    State(Box<State>),
    Error(String),
}

pub fn parse_line(line: &str) -> Option<Incoming> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    match v.get("type")?.as_str()? {
        "hello" => Some(Incoming::Hello {
            protocol: v.get("protocol").and_then(|p| p.as_u64()).unwrap_or(0) as u32,
            displays: v
                .get("displays")
                .and_then(|d| serde_json::from_value(d.clone()).ok())
                .unwrap_or_default(),
        }),
        "state" => serde_json::from_value::<State>(v).ok().map(|s| Incoming::State(Box::new(s))),
        "error" => Some(Incoming::Error(
            v.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string(),
        )),
        _ => None,
    }
}

/// UI → エンジン
pub mod cmd {
    use super::*;
    pub fn nudge(ms: i32) -> Value {
        json!({"cmd":"nudge","ms":ms})
    }
    pub fn nudge_reset() -> Value {
        json!({"cmd":"nudge","ms":0,"reset":true})
    }
    pub fn set_latency(ms: i32) -> Value {
        json!({"cmd":"set_latency","ms":ms})
    }
    pub fn release() -> Value {
        json!({"cmd":"release"})
    }
    pub fn relock() -> Value {
        json!({"cmd":"relock"})
    }
    pub fn set_reanalysis(sec: u32) -> Value {
        json!({"cmd":"set_reanalysis","sec":sec})
    }
    pub fn set_output(display: usize, fullscreen: bool) -> Value {
        json!({"cmd":"set_output","display":display,"fullscreen":fullscreen})
    }
    pub fn quit() -> Value {
        json!({"cmd":"quit"})
    }
    pub fn set_opacity(layer: &str, value: f32) -> Value {
        json!({"cmd":"set_opacity","layer":layer,"value":value})
    }
    pub fn trigger_clip(layer: &str, file: &str, looped: bool, speed: f32) -> Value {
        json!({"cmd":"trigger_clip","layer":layer,"file":file,"loop":looped,"speed":speed})
    }
    pub fn stop_layer(layer: &str) -> Value {
        json!({"cmd":"stop_layer","layer":layer})
    }
    pub fn set_link(layer: &str, link: &str) -> Value {
        json!({"cmd":"set_link","layer":layer,"link":link})
    }
    pub fn add_layer(id: &str, name: &str, index: usize) -> Value {
        json!({"cmd":"add_layer","id":id,"name":name,"index":index})
    }
    pub fn remove_layer(layer: &str) -> Value {
        json!({"cmd":"remove_layer","layer":layer})
    }
    pub fn move_layer(layer: &str, index: usize) -> Value {
        json!({"cmd":"move_layer","layer":layer,"index":index})
    }
    pub fn set_blend(layer: &str, mode: &str) -> Value {
        json!({"cmd":"set_blend","layer":layer,"mode":mode})
    }
    pub fn set_mode(mode: &str) -> Value {
        json!({"cmd":"set_mode","mode":mode})
    }
    pub fn confirm() -> Value {
        json!({"cmd":"confirm"})
    }
    pub fn reject() -> Value {
        json!({"cmd":"reject"})
    }
    // v1.1:マスターテンポと拍ごとの切り替え
    pub fn tap() -> Value {
        json!({"cmd":"tap"})
    }
    pub fn bpm_adjust(delta: f64) -> Value {
        json!({"cmd":"bpm_adjust","delta":delta})
    }
    pub fn tempo_scale(factor: f64) -> Value {
        json!({"cmd":"tempo_scale","factor":factor})
    }
    pub fn beat_resync() -> Value {
        json!({"cmd":"beat_resync"})
    }
    pub fn tempo_auto() -> Value {
        json!({"cmd":"tempo_auto"})
    }
    /// 項目は (ファイル, ループ, 速度, 画像か)。画像には loop・speed を付けない
    pub fn set_sequence(layer: &str, items: &[(String, bool, f32, bool)], step_beats: u32) -> Value {
        let items: Vec<Value> = items
            .iter()
            .map(|(f, looped, speed, img)| if *img { json!({"file":f}) } else { json!({"file":f,"loop":looped,"speed":speed}) })
            .collect();
        json!({"cmd":"set_sequence","layer":layer,"items":items,"step_beats":step_beats})
    }
}
