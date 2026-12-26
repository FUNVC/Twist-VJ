//! 音声入力・照合・ロック状態の管理
//!
//! いまあるのは照合(ADR 0003 のピーク対ハッシュ。spikes/audio-match の Python 試作の移植)。
//! 入力は 16 kHz モノラルの音の塊、出力は候補(曲・位置・速度・確信度)。音声デバイスも映像も知らない。
//!
//! ```no_run
//! use std::sync::Arc;
//! use matcher::{Library, StreamingMatcher, Method};
//! let lib = Arc::new(Library::load(std::path::Path::new("library")).unwrap());
//! let mut m = StreamingMatcher::new(lib.clone(), Method::A);
//! let chunk = vec![0.0f32; 8000]; // 0.5 秒
//! for e in m.push(&chunk) {
//!     println!("{} {:.3} {:.4} {:.1}", lib.songs[e.song].name, e.pos, e.speed, e.conf);
//! }
//! ```

pub mod dsp;
pub mod follow;
pub mod library;
pub mod matcher;
pub mod peaks;
pub mod session;
pub mod tempo;

pub use follow::{Follow, Follower, PairSource};
pub use library::{build_song_hashes, Library, PairsFile, SongHashes, SongInfo};
pub use matcher::{hypotheses, Estimate, Hypothesis, Method, StreamingMatcher, Timing};
pub use peaks::{frame_to_sec, sec_to_frame, HashKind, SR};
pub use session::{Reload, Session, Step};
pub use tempo::{TempoEstimate, TempoTracker};
