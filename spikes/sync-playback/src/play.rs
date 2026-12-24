//! 窓を開いて再生する。音はテスト音声をこの試作自身が鳴らし、鳴っている音の時刻を基準時計にする。
//! --mute のときは音のデバイスを開かず、壁時計を基準時計にする(音は出ない)。

use crate::data::Inputs;
use crate::player::{Player, PlayerCfg};
use crate::sync::Params;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

pub struct PlayCfg {
    pub mute: bool,
    pub gain_db: f64,
    pub start: f64,
    pub exit_after: Option<f64>,
    pub latency_ms: f64,
    pub nudge_ms: f64,
    pub fullscreen: bool,
}

// ------------------------------------------------------------------ 基準時計

struct AudioClk {
    frames_before: u64,
    cb_wall: Option<Instant>,
    lag: f64,
}

enum Clock {
    Wall { t0: Instant, start: f64 },
    Audio { clk: Arc<Mutex<AudioClk>>, start: f64, dev_sr: f64, _stream: cpal::Stream, last: f64 },
}

impl Clock {
    /// いま聞こえている音の、テスト音声上の時刻(秒)
    fn now(&mut self) -> f64 {
        match self {
            Clock::Wall { t0, start } => *start + t0.elapsed().as_secs_f64(),
            Clock::Audio { clk, start, dev_sr, last, .. } => {
                let c = clk.lock().unwrap();
                let v = match c.cb_wall {
                    None => *start,
                    Some(w) => *start + c.frames_before as f64 / *dev_sr + w.elapsed().as_secs_f64() - c.lag,
                };
                drop(c);
                // 単調増加にそろえる(コールバックの揺れで戻らないように)
                if v > *last {
                    *last = v;
                }
                *last
            }
        }
    }
}

fn load_wav(path: &std::path::Path) -> Result<(Vec<f32>, usize, u32), String> {
    let mut r = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    let data: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap_or(0) as f32 * scale).collect()
        }
    };
    Ok((data, ch, spec.sample_rate))
}

fn open_audio(wav: &std::path::Path, start: f64, gain_db: f64) -> Result<Clock, String> {
    let (data, wch, wsr) = load_wav(wav)?;
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("既定の出力デバイスがない")?;
    let sup = dev.default_output_config().map_err(|e| format!("出力の設定: {e}"))?;
    let fmt = sup.sample_format();
    let config: cpal::StreamConfig = sup.config();
    let dev_sr = config.sample_rate as f64;
    let och = config.channels as usize;
    let clk = Arc::new(Mutex::new(AudioClk { frames_before: 0, cb_wall: None, lag: 0.0 }));
    let gain = 10f64.powf(gain_db / 20.0) as f32;
    let ratio = wsr as f64 / dev_sr;
    let start_frame = start * wsr as f64;
    let nframes = data.len() / wch;
    let data = Arc::new(data);

    fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(
        dev: &cpal::Device,
        config: &cpal::StreamConfig,
        data: Arc<Vec<f32>>,
        wch: usize,
        och: usize,
        nframes: usize,
        ratio: f64,
        start_frame: f64,
        gain: f32,
        clk: Arc<Mutex<AudioClk>>,
    ) -> Result<cpal::Stream, String> {
        let mut total: u64 = 0;
        dev.build_output_stream::<T, _, _>(
            config.clone(),
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                let lag = ts.playback.saturating_duration_since(ts.callback).as_secs_f64();
                if let Ok(mut c) = clk.try_lock() {
                    c.frames_before = total;
                    c.cb_wall = Some(Instant::now());
                    c.lag = lag;
                }
                let n = out.len() / och;
                for i in 0..n {
                    let sp = start_frame + (total + i as u64) as f64 * ratio;
                    let i0 = sp.floor() as usize;
                    let fr = (sp - i0 as f64) as f32;
                    for c in 0..och {
                        let wc = c.min(wch - 1);
                        let v = if i0 + 1 < nframes {
                            let a = data[i0 * wch + wc];
                            let b = data[(i0 + 1) * wch + wc];
                            a + (b - a) * fr
                        } else {
                            0.0
                        };
                        out[i * och + c] = T::from_sample(v * gain);
                    }
                }
                total += n as u64;
            },
            |e| eprintln!("音の出力のエラー: {e}"),
            None,
        )
        .map_err(|e| format!("出力ストリーム: {e}"))
    }

    let stream = match fmt {
        cpal::SampleFormat::F32 => build::<f32>(&dev, &config, data, wch, och, nframes, ratio, start_frame, gain, clk.clone())?,
        cpal::SampleFormat::I16 => build::<i16>(&dev, &config, data, wch, och, nframes, ratio, start_frame, gain, clk.clone())?,
        cpal::SampleFormat::I32 => build::<i32>(&dev, &config, data, wch, och, nframes, ratio, start_frame, gain, clk.clone())?,
        f => return Err(format!("対応していない出力の形式: {f:?}")),
    };
    stream.play().map_err(|e| format!("再生開始: {e}"))?;
    eprintln!("音: 出力 {} Hz {} ch({:?})、テスト音声 {} Hz {} ch、音量 {:+.1} dB", dev_sr, och, fmt, wsr, wch, gain_db);
    Ok(Clock::Audio { clk, start, dev_sr, _stream: stream, last: start })
}

// ------------------------------------------------------------------ 文字(8x8 のビットマップ)

pub(crate) const OV_LINES: u32 = 6;
pub(crate) const OV_SCALE: u32 = 2;

pub(crate) fn draw_text(buf: &mut [u8], w: u32, h: u32, lines: &[String]) {
    // 文字のある行だけ、文字の幅だけ下地を暗くする(ほかは透明)
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[0, 0, 0, 0]);
    }
    for (li, line) in lines.iter().enumerate() {
        let y0 = 4 + li as u32 * 8 * OV_SCALE + li as u32 * 4;
        if !line.is_empty() {
            let x1 = (6 + line.chars().count() as u32 * 8 * OV_SCALE + 6).min(w);
            for y in y0.saturating_sub(2)..(y0 + 8 * OV_SCALE + 2).min(h) {
                for x in 0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    buf[i..i + 4].copy_from_slice(&[0, 0, 0, 170]);
                }
            }
        }
        for (ci, ch) in line.chars().enumerate() {
            let x0 = 6 + ci as u32 * 8 * OV_SCALE;
            if x0 + 8 * OV_SCALE >= w {
                break;
            }
            let c = if ch.is_ascii() { ch } else { '?' };
            let Some(g) = font8x8::legacy::BASIC_LEGACY.get(c as usize) else { continue };
            for (gy, row) in g.iter().enumerate() {
                for gx in 0..8 {
                    if row & (1 << gx) == 0 {
                        continue;
                    }
                    for sy in 0..OV_SCALE {
                        for sx in 0..OV_SCALE {
                            let x = x0 + gx * OV_SCALE + sx;
                            let y = y0 + gy as u32 * OV_SCALE + sy;
                            if x < w && y < h {
                                let i = ((y * w + x) * 4) as usize;
                                buf[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                            }
                        }
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ 描画

const SHADER: &str = r#"
struct U { fade: f32, ov_frac: f32, show_ov: f32, pad: f32 };
@group(0) @binding(0) var vtex: texture_2d<f32>;
@group(0) @binding(1) var otex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> u: U;
@group(0) @binding(4) var gtex: texture_2d<f32>;
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VO {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VO;
  o.pos = vec4<f32>(p[i], 0.0, 1.0);
  o.uv = vec2<f32>((p[i].x + 1.0) * 0.5, (1.0 - p[i].y) * 0.5);
  return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4<f32> {
  // 汎用素材(play では黒のまま)と MV を fade で混ぜる
  let g = textureSampleLevel(gtex, samp, i.uv, 0.0).rgb;
  var c = mix(g, textureSampleLevel(vtex, samp, i.uv, 0.0).rgb, u.fade);
  if (u.show_ov > 0.5 && i.uv.y < u.ov_frac) {
    let o = textureSampleLevel(otex, samp, vec2<f32>(i.uv.x, i.uv.y / u.ov_frac), 0.0);
    c = mix(c, o.rgb, o.a);
  }
  return vec4<f32>(c, 1.0);
}
"#;

pub(crate) struct Gfx {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    pub vtex: wgpu::Texture,
    pub gtex: wgpu::Texture,
    pub otex: wgpu::Texture,
    ubuf: wgpu::Buffer,
    pub ov_h: u32,
}

impl Gfx {
    pub fn new(window: Arc<Window>, w: u32, h: u32) -> Result<Gfx, String> {
        // 既定は DX12 → Vulkan の順に試す。環境変数 WGPU_BACKEND(dx12 / vulkan)で 1 つに絞れる
        let order: Vec<wgpu::Backends> = match std::env::var("WGPU_BACKEND").ok().as_deref() {
            Some("vulkan") => vec![wgpu::Backends::VULKAN],
            Some("dx12") => vec![wgpu::Backends::DX12],
            _ if cfg!(target_os = "macos") => vec![wgpu::Backends::METAL],
            _ => vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN],
        };
        let mut errs = Vec::new();
        let mut got = None;
        for b in order {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
            desc.backends = b;
            let instance = wgpu::Instance::new(desc);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    errs.push(format!("{b:?} surface: {e}"));
                    continue;
                }
            };
            let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                ..Default::default()
            })) {
                Ok(a) => a,
                Err(e) => {
                    errs.push(format!("{b:?} adapter: {e}"));
                    continue;
                }
            };
            match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) {
                Ok((d, q)) => {
                    eprintln!("GPU: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);
                    got = Some((surface, adapter, d, q));
                    break;
                }
                Err(e) => errs.push(format!("{b:?} device ({}): {e}", adapter.get_info().name)),
            }
        }
        for e in &errs {
            eprintln!("描画の初期化で失敗: {e}");
        }
        let (surface, adapter, device, queue) = got.ok_or_else(|| format!("GPU を使えない: {}", errs.join(" / ")))?;
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).ok_or("surface の設定がない")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);

        let mk_tex = |w: u32, h: u32| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let ov_h = OV_LINES * (8 * OV_SCALE + 4) + 8;
        let vtex = mk_tex(w, h);
        let gtex = mk_tex(w, h);
        let otex = mk_tex(w, ov_h);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tex_entry = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex_entry(0),
                tex_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                tex_entry(4),
            ],
        });
        let vview = vtex.create_view(&Default::default());
        let oview = otex.create_view(&Default::default());
        let gview = gtex.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&vview) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&oview) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&gview) },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: config.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // 最初は黒
        let black = vec![0u8; (w * h * 4) as usize];
        let g = Gfx { window, surface, device, queue, config, pipeline, bind, vtex, gtex, otex, ubuf, ov_h };
        g.upload(&g.vtex, &black, w, h);
        g.upload(&g.gtex, &black, w, h);
        Ok(g)
    }

    pub fn upload(&self, tex: &wgpu::Texture, data: &[u8], w: u32, h: u32) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn render(&mut self, fade: f32, ov_frac: f32, show_ov: bool) {
        let u = [fade, ov_frac, if show_ov { 1.0 } else { 0.0 }, 0.0f32];
        self.queue.write_buffer(&self.ubuf, 0, bytemuck::cast_slice(&u));
        let st = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = st.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&self.pipeline);
            rp.set_bind_group(0, &self.bind, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(st);
    }
}

// ------------------------------------------------------------------ アプリ

struct Stats {
    frames: u64,
    repeats: u64,
    skips: u64,
    late: u64,
    proc_ms: Vec<f64>,
    intervals: Vec<f64>,
    last_present: Option<Instant>,
    prev: Option<(u64, u64)>,
}

struct App {
    inp: Inputs,
    player: Player,
    clock: Option<Clock>,
    pc: PlayCfg,
    w: u32,
    h: u32,
    gfx: Option<Gfx>,
    ov: Vec<u8>,
    show_ov: bool,
    mods: ModifiersState,
    wall0: Instant,
    stats: Stats,
    err: Option<String>,
    last_err_ms: f64,
}

impl App {
    fn offset(&self) -> f64 {
        (self.pc.latency_ms + self.pc.nudge_ms) / 1000.0
    }

    fn key(&mut self, el: &ActiveEventLoop, k: &Key) {
        let step = if self.mods.shift_key() { 100.0 } else { 10.0 };
        let now = self.clock.as_mut().map(|c| c.now()).unwrap_or(0.0);
        match k {
            Key::Named(NamedKey::ArrowLeft) => self.pc.nudge_ms -= step,
            Key::Named(NamedKey::ArrowRight) => self.pc.nudge_ms += step,
            Key::Named(NamedKey::ArrowUp) => self.pc.latency_ms += step,
            Key::Named(NamedKey::ArrowDown) => self.pc.latency_ms -= step,
            Key::Named(NamedKey::Escape) => el.exit(),
            Key::Character(c) => match c.as_str() {
                "q" | "Q" => el.exit(),
                "r" | "R" => self.player.sync.request_relock(),
                "1" => self.player.sync.set_interval(None, now),
                "2" => self.player.sync.set_interval(Some(15.0), now),
                "3" => self.player.sync.set_interval(Some(30.0), now),
                "0" => self.pc.nudge_ms = 0.0,
                "h" | "H" => self.show_ov = !self.show_ov,
                "f" | "F" => {
                    if let Some(g) = &self.gfx {
                        let fs = if g.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) };
                        g.window.set_fullscreen(fs);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn frame(&mut self, el: &ActiveEventLoop) {
        let Some(clock) = self.clock.as_mut() else { return };
        let now = clock.now();
        if let Some(x) = self.pc.exit_after {
            if self.wall0.elapsed().as_secs_f64() >= x {
                el.exit();
                return;
            }
        }
        if now > self.inp.truth.duration + 1.0 {
            el.exit();
            return;
        }
        let t0 = Instant::now();
        let off = self.offset();
        let out = self.player.tick(now, off, &self.inp.recs);
        let gfx = self.gfx.as_mut().unwrap();
        let shown = self.player.shown().map(|(f, s)| (f.gen, f.n, f.pts, s));
        if out.changed {
            if let Some((f, _)) = self.player.shown() {
                gfx.upload(&gfx.vtex, &f.data, self.w, self.h);
            }
        }
        // 数値(正解との差は、遅延補正とナッジを含めた「出したフレーム − 鳴っている位置」)
        let locked = self.player.sync.locked.as_ref().map(|l| l.song);
        let seg = locked.and_then(|s| self.inp.playing_segment(s, now));
        let err = match (shown, seg) {
            (Some((_, _, pts, s)), Some(sg)) if Some(s) == locked => Some(pts - sg.truth_pos(now)),
            _ => None,
        };
        if let Some(e) = err {
            self.last_err_ms = e * 1000.0;
        }
        if let (Some((g, n, _, _)), Some((pg, pn))) = (shown, self.stats.prev) {
            if g == pg {
                if n == pn {
                    self.stats.repeats += 1;
                } else if n > pn + 1 {
                    self.stats.skips += n - pn - 1;
                }
            }
        }
        self.stats.prev = shown.map(|s| (s.0, s.1));
        if out.late {
            self.stats.late += 1;
        }
        let state = match (&self.player.sync.locked, out.fade > 0.0) {
            (Some(l), _) => format!("LOCK song {} seg {}", l.song, seg.map(|s| s.idx.to_string()).unwrap_or("-".into())),
            (None, true) => "FADE OUT".into(),
            (None, false) => "BLACK (no lock)".into(),
        };
        let m = self.player.sync.mapping;
        let iv = match self.player.sync.p.interval {
            None => "off".to_string(),
            Some(s) => format!("{s:.0}s"),
        };
        let lines = vec![
            format!("{state}  fade {:.2}  mix {:.2}s  {}", out.fade, now, if self.pc.mute { "MUTE(wall clock)" } else { "audio clock" }),
            format!(
                "MV pos {}  rate {}  absorbing {}",
                out.target.map(|p| format!("{p:.3}s")).unwrap_or("-".into()),
                m.map(|m| format!("{:.5}", m.speed(now))).unwrap_or("-".into()),
                m.map(|m| m.absorbing(now)).unwrap_or(false)
            ),
            format!("nudge {:+.0}ms (<- ->)  latency {:+.0}ms (up/down)  reanalysis {iv} (1/2/3)  shift=x10", self.pc.nudge_ms, self.pc.latency_ms),
            format!(
                "err vs truth {}  (frame - truth, incl. latency+nudge)",
                err.map(|e| format!("{:+.1}ms", e * 1000.0)).unwrap_or_else(|| format!("- (last {:+.1}ms)", self.last_err_ms))
            ),
            format!("rep {} skip {} late {}  frames {}", self.stats.repeats, self.stats.skips, self.stats.late, self.stats.frames),
            "R relock  0 nudge reset  F fullscreen  H hide text  Q quit".to_string(),
        ];
        draw_text(&mut self.ov, self.w, gfx.ov_h, &lines);
        gfx.upload(&gfx.otex, &self.ov, self.w, gfx.ov_h);
        let ov_frac = gfx.ov_h as f32 / self.h as f32;
        self.stats.proc_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        gfx.render(out.fade as f32, ov_frac, self.show_ov);
        let tp = Instant::now();
        if let Some(lp) = self.stats.last_present {
            self.stats.intervals.push((tp - lp).as_secs_f64() * 1000.0);
        }
        self.stats.last_present = Some(tp);
        self.stats.frames += 1;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("sync-playback (spike 003)")
            .with_inner_size(winit::dpi::LogicalSize::new(self.w as f64, self.h as f64));
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.err = Some(format!("窓を作れない: {e}"));
                el.exit();
                return;
            }
        };
        if self.pc.fullscreen {
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        match Gfx::new(window, self.w, self.h) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                self.err = Some(e);
                el.exit();
                return;
            }
        }
        // 時計は窓ができてから始める
        let clock = if self.pc.mute {
            eprintln!("--mute: 音のデバイスを開かない。壁時計を基準時計にする");
            Clock::Wall { t0: Instant::now(), start: self.pc.start }
        } else {
            match open_audio(&self.inp.wav, self.pc.start, self.pc.gain_db) {
                Ok(c) => c,
                Err(e) => {
                    self.err = Some(e);
                    el.exit();
                    return;
                }
            }
        };
        self.clock = Some(clock);
        self.wall0 = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.resize(s.width, s.height);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.key(el, &event.logical_key);
                }
            }
            WindowEvent::RedrawRequested => self.frame(el),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

fn pct(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * q).round() as usize]
}

pub fn run(inp: Inputs, params: Params, mut pcfg: PlayerCfg, pc: PlayCfg) -> Result<(), String> {
    pcfg.blocking = false;
    let (w, h) = (pcfg.w, pcfg.h);
    let mut player = Player::new(&inp, params, pcfg);
    player.sync.skip_until(&inp.recs, pc.start);
    let el = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    el.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        inp,
        player,
        clock: None,
        pc,
        w,
        h,
        gfx: None,
        ov: vec![0u8; (w * (OV_LINES * (8 * OV_SCALE + 4) + 8) * 4) as usize],
        show_ov: true,
        mods: ModifiersState::empty(),
        wall0: Instant::now(),
        stats: Stats { frames: 0, repeats: 0, skips: 0, late: 0, proc_ms: vec![], intervals: vec![], last_present: None, prev: None },
        err: None,
        last_err_ms: f64::NAN,
    };
    el.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    if let Some(e) = app.err.take() {
        return Err(e);
    }
    // 終わりにまとめを出す
    let s = &mut app.stats;
    let mut iv = s.intervals.clone();
    let med = pct(&mut iv, 0.5);
    let long = s.intervals.iter().filter(|x| **x > med * 1.5).count();
    let mut lat: Vec<f64> = app.player.seeks.iter().filter_map(|x| x.latency).collect();
    println!("== play のまとめ");
    println!("描画したフレーム {}  表示の間隔 中央値 {:.2} ms / 最大 {:.2} ms、中央値の 1.5 倍を越えた間隔 {}", s.frames, med, pct(&mut iv, 1.0), long);
    println!("1フレームの処理(描画の前まで) 中央値 {:.2} ms / 最大 {:.2} ms", pct(&mut s.proc_ms, 0.5), pct(&mut s.proc_ms, 1.0));
    println!("同じフレームを続けて出した {}、飛ばしたフレーム {}、間に合わなかったフレーム {}", s.repeats, s.skips, s.late);
    println!(
        "デコーダーの起動・頭出し {} 回、最初のフレームまで 中央値 {:.0} ms / 最大 {:.0} ms",
        app.player.seeks.len(),
        pct(&mut lat, 0.5) * 1000.0,
        pct(&mut lat, 1.0) * 1000.0
    );
    println!("ロックなどの出来事 {} 件、最後の遅延補正 {:+.0} ms、ナッジ {:+.0} ms", app.player.events.len(), app.pc.latency_ms, app.pc.nudge_ms);
    Ok(())
}
