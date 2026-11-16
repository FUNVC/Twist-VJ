//! ウィジェットギャラリー
//!
//! `cargo run -p gallery`                          … 窓を開いて操作する
//! `cargo run -p gallery -- --screenshot out.png`  … 画面を PNG に保存して終了する
//! `--scale 1.5`                                   … 表示倍率を掛ける(Windows の拡大率 150% の確認)

mod view;

use std::path::PathBuf;

use iced::{window, Size, Subscription, Task};

fn main() -> iced::Result {
    let (screenshot, scale) = parse_args();
    let app = iced::application(
        move || Gallery::new(screenshot.clone()),
        Gallery::update,
        Gallery::view,
    )
    .title("ui-kit gallery")
    .window_size(Size::new(view::WIDTH, view::HEIGHT))
    .subscription(Gallery::subscription)
    .theme(|_: &Gallery| ui_kit::theme())
    .style(|_, theme| ui_kit::theme::base_style(theme))
    .scale_factor(move |_: &Gallery| scale);
    ui_kit::setup(app).run()
}

fn parse_args() -> (Option<PathBuf>, f32) {
    let mut args = std::env::args().skip(1);
    let (mut shot, mut scale) = (None, 1.0);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--screenshot" => shot = Some(PathBuf::from(args.next().expect("--screenshot <出力.png>"))),
            "--scale" => scale = args.next().and_then(|s| s.parse().ok()).expect("--scale <倍率>"),
            _ => {}
        }
    }
    (shot, scale)
}

pub struct Gallery {
    pub state: view::State,
    screenshot: Option<PathBuf>,
    frames: u32,
    shooting: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Ui(view::Msg),
    Frame,
    Shot(window::Screenshot),
}

/// スクリーンショットの前に待つフレーム数(フォントの読み込みと最初の描画を待つ)
const SETTLE_FRAMES: u32 = 10;

impl Gallery {
    fn new(screenshot: Option<PathBuf>) -> Self {
        Self { state: view::State::default(), screenshot, frames: 0, shooting: false }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Ui(m) => {
                self.state.update(m);
                Task::none()
            }
            Message::Frame => {
                self.frames += 1;
                if self.screenshot.is_some() && !self.shooting && self.frames >= SETTLE_FRAMES {
                    self.shooting = true;
                    return window::latest()
                        .and_then(window::screenshot)
                        .map(Message::Shot);
                }
                Task::none()
            }
            Message::Shot(shot) => {
                let path = self.screenshot.clone().expect("screenshot path");
                match save_png(&path, &shot) {
                    Ok(()) => eprintln!(
                        "saved {} ({}x{}, scale {})",
                        path.display(),
                        shot.size.width,
                        shot.size.height,
                        shot.scale_factor
                    ),
                    Err(e) => eprintln!("PNG を書けない: {e}"),
                }
                iced::exit()
            }
        }
    }

    fn view(&self) -> iced::Element<'_, Message> {
        view::view(&self.state).map(Message::Ui)
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.screenshot.is_some() {
            window::frames().map(|_| Message::Frame)
        } else {
            Subscription::none()
        }
    }
}

fn save_png(path: &std::path::Path, shot: &window::Screenshot) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), shot.size.width, shot.size.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&shot.rgba).map_err(|e| e.to_string())
}
