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
}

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
}
