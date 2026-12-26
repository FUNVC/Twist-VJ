//! 裏の処理(エンジンとの接続、照合データ作成など)から UI へ届く知らせ。
use crate::protocol::Incoming;
use iced::futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use iced::Subscription;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, PartialEq)]
pub enum Conn {
    /// エンジンを起動している
    Starting,
    /// つなごうとしている
    Connecting,
    Connected,
    /// エンジンが終わった(終了コードと、ログの最後)
    Exited(String),
    /// 実行ファイルが見つからない・起動できない
    Failed(String),
    /// 利用者が止めた
    Stopped,
}

#[derive(Debug, Clone)]
pub enum LibEvent {
    Started { total: usize },
    Item { file: String, status: String, error: Option<String> },
    /// missing は、MV が見つからない(ドライブが外れたなど)ので作らなかった
    Finished { ok: bool, missing: bool, message: String },
}

#[derive(Debug, Clone)]
pub enum Bg {
    Tick,
    Conn(Conn),
    Line(Incoming),
    EnginePort(u16, u16),
    Library(LibEvent),
    /// 音声入力の一覧(取れなかったときは理由)
    Devices(Result<Vec<crate::tools::Device>, String>),
    /// Eagle のライブラリを読み終えた
    Eagle(PathBuf, Result<std::sync::Arc<crate::eagle::Index>, String>),
    /// 見張っている MV のフォルダの、いまの動画の一覧(watch)
    Files(crate::watch::Source, Vec<PathBuf>),
    Picked { purpose: String, paths: Vec<PathBuf> },
    Thumb { file: String, w: u32, h: u32, rgba: Vec<u8> },
    Preview { w: u32, h: u32, rgba: Vec<u8> },
}

static TX: OnceLock<UnboundedSender<Bg>> = OnceLock::new();
static RX: Mutex<Option<UnboundedReceiver<Bg>>> = Mutex::new(None);

pub fn init() {
    let (tx, rx) = unbounded();
    let _ = TX.set(tx);
    *RX.lock().unwrap() = Some(rx);
}

pub fn send(ev: Bg) {
    if let Some(tx) = TX.get() {
        let _ = tx.unbounded_send(ev);
    }
}

fn stream() -> UnboundedReceiver<Bg> {
    RX.lock().unwrap().take().unwrap_or_else(|| unbounded().1)
}

pub fn subscription() -> Subscription<Bg> {
    Subscription::run(stream)
}
