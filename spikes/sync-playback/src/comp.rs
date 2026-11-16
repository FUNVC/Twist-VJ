//! 008:レイヤーを重ねる描画(live 用)。
//! 各レイヤーの絵を w×h のキャンバス(オフスクリーン)に重ね順で描き、キャンバスを画面に出す(状態の文字はこのときに重ねる)。
//! 出力プレビュー:キャンバスを幅 320 に縮めて読み出す(読み出しは待たない。前の読み出しが終わっていなければ間引く)。

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    Normal,
    Add,
    Screen,
    Multiply,
}

impl Blend {
    pub fn parse(s: &str) -> Option<Blend> {
        Some(match s {
            "normal" => Blend::Normal,
            "add" => Blend::Add,
            "screen" => Blend::Screen,
            "multiply" => Blend::Multiply,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Blend::Normal => "normal",
            Blend::Add => "add",
            Blend::Screen => "screen",
            Blend::Multiply => "multiply",
        }
    }
    fn idx(self) -> usize {
        self as usize
    }
}

const LAYER_SHADER: &str = r#"
struct U { a: f32, mode: f32, p0: f32, p1: f32 };
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VO {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VO;
  o.pos = vec4<f32>(p[i], 0.0, 1.0);
  o.uv = vec2<f32>((p[i].x + 1.0) * 0.5, (1.0 - p[i].y) * 0.5);
  return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4<f32> {
  // 画素の透明度(透過つきの静止画。動画は常に 1)を不透明度に掛ける
  let t = textureSampleLevel(tex, samp, i.uv, 0.0);
  let c = t.rgb;
  let a = u.a * t.a;
  if (u.mode > 2.5) {
    // multiply: dst * mix(1, c, a)
    return vec4<f32>(mix(vec3<f32>(1.0), c, a), 1.0);
  }
  // normal / add / screen: 不透明度を掛けた色(normal は a も出す)
  return vec4<f32>(c * a, a);
}
"#;

const BLIT_SHADER: &str = r#"
struct U { ov_frac: f32, show_ov: f32, p0: f32, p1: f32 };
@group(0) @binding(0) var ctex: texture_2d<f32>;
@group(0) @binding(1) var otex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> u: U;
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VO {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VO;
  o.pos = vec4<f32>(p[i], 0.0, 1.0);
  o.uv = vec2<f32>((p[i].x + 1.0) * 0.5, (1.0 - p[i].y) * 0.5);
  return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4<f32> {
  var c = textureSampleLevel(ctex, samp, i.uv, 0.0).rgb;
  if (u.show_ov > 0.5 && i.uv.y < u.ov_frac) {
    let o = textureSampleLevel(otex, samp, vec2<f32>(i.uv.x, i.uv.y / u.ov_frac), 0.0);
    c = mix(c, o.rgb, o.a);
  }
  return vec4<f32>(c, 1.0);
}
@fragment fn fs_plain(i: VO) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSampleLevel(ctex, samp, i.uv, 0.0).rgb, 1.0);
}
"#;

pub struct LayerGpu {
    tex: wgpu::Texture,
    bind: wgpu::BindGroup,
    ubuf: wgpu::Buffer,
}

/// 1 フレームで描くレイヤー
pub struct Draw<'a> {
    pub gpu: &'a LayerGpu,
    pub alpha: f32,
    pub blend: Blend,
}

pub const PREVIEW_W: u32 = 320;

pub struct Comp {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    layer_bgl: wgpu::BindGroupLayout,
    layer_pipes: Vec<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    canvas_view: wgpu::TextureView,
    otex: wgpu::Texture,
    blit_pipe: wgpu::RenderPipeline,
    blit_bind: wgpu::BindGroup,
    blit_ubuf: wgpu::Buffer,
    // プレビュー
    prev_view: wgpu::TextureView,
    prev_tex: wgpu::Texture,
    prev_pipe: wgpu::RenderPipeline,
    prev_buf: wgpu::Buffer,
    /// 0 = 空き、1 = 読み出し中、2 = 読める、3 = 失敗
    prev_state: Arc<AtomicU8>,
    pub prev_h: u32,
    pub w: u32,
    pub h: u32,
    pub ov_h: u32,
}

const CANVAS_FMT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

impl Comp {
    pub fn new(window: Arc<Window>, w: u32, h: u32, ov_h: u32) -> Result<Comp, String> {
        let order: Vec<wgpu::Backends> = match std::env::var("WGPU_BACKEND").ok().as_deref() {
            Some("vulkan") => vec![wgpu::Backends::VULKAN],
            Some("dx12") => vec![wgpu::Backends::DX12],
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

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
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
        let samp_entry = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let ubuf_entry = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let mk_pipe = |module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, fs: &str, fmt: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(layout),
                vertex: wgpu::VertexState { module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: fmt, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        // レイヤー
        let layer_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[tex_entry(0), samp_entry(1), ubuf_entry(2)] });
        let layer_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layer_bgl)], immediate_size: 0 });
        let layer_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(LAYER_SHADER.into()) });
        use wgpu::{BlendComponent as BC, BlendFactor as F, BlendOperation as Op};
        let keep_alpha = BC { src_factor: F::Zero, dst_factor: F::One, operation: Op::Add };
        let bs = |src: F, dst: F| wgpu::BlendState { color: BC { src_factor: src, dst_factor: dst, operation: Op::Add }, alpha: keep_alpha };
        let blends = [
            bs(F::One, F::OneMinusSrcAlpha), // normal(色は不透明度を掛けてある)
            bs(F::One, F::One),              // add
            bs(F::One, F::OneMinusSrc),      // screen: s + d(1 − s)
            bs(F::Zero, F::Src),             // multiply: d × s
        ];
        let layer_pipes = blends.iter().map(|b| mk_pipe(&layer_sm, &layer_layout, "fs", CANVAS_FMT, Some(*b))).collect();

        // キャンバス
        let mk_tex = |w: u32, h: u32, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CANVAS_FMT,
                usage,
                view_formats: &[],
            })
        };
        let canvas = mk_tex(w, h, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT);
        let canvas_view = canvas.create_view(&Default::default());
        let otex = mk_tex(w, ov_h, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let oview = otex.create_view(&Default::default());

        // 画面へ
        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[tex_entry(0), tex_entry(1), samp_entry(2), ubuf_entry(3)] });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&blit_bgl)], immediate_size: 0 });
        let blit_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()) });
        let blit_pipe = mk_pipe(&blit_sm, &blit_layout, "fs", config.format, None);
        let blit_ubuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let blit_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &blit_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&canvas_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&oview) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: blit_ubuf.as_entire_binding() },
            ],
        });

        // プレビュー(幅 320。320×4 = 1280 バイトは 256 の倍数なので行の詰めは要らない)
        let prev_h = ((PREVIEW_W as u64 * h as u64 / w.max(1) as u64) as u32).max(1);
        let prev_tex = mk_tex(PREVIEW_W, prev_h, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let prev_view = prev_tex.create_view(&Default::default());
        let prev_pipe = mk_pipe(&blit_sm, &blit_layout, "fs_plain", CANVAS_FMT, None);
        let prev_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (PREVIEW_W * 4 * prev_h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Ok(Comp {
            window,
            surface,
            device,
            queue,
            config,
            layer_bgl,
            layer_pipes,
            sampler,
            canvas_view,
            otex,
            blit_pipe,
            blit_bind,
            blit_ubuf,
            prev_view,
            prev_tex,
            prev_pipe,
            prev_buf,
            prev_state: Arc::new(AtomicU8::new(0)),
            prev_h,
            w,
            h,
            ov_h,
        })
    }

    pub fn new_layer(&self) -> LayerGpu {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: self.w, height: self.h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FMT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layer_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: ubuf.as_entire_binding() },
            ],
        });
        let g = LayerGpu { tex, bind, ubuf };
        self.upload_layer(&g, &vec![0u8; (self.w * self.h * 4) as usize]);
        g
    }

    fn upload(&self, tex: &wgpu::Texture, data: &[u8], w: u32, h: u32) {
        if data.len() < (w * h * 4) as usize {
            return;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    pub fn upload_layer(&self, g: &LayerGpu, data: &[u8]) {
        self.upload(&g.tex, data, self.w, self.h);
    }

    pub fn upload_overlay(&self, data: &[u8]) {
        self.upload(&self.otex, data, self.w, self.ov_h);
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// 重ねて画面に出す。want_preview = true ならプレビューの読み出しを始める(前のが終わっていなければ間引く)
    pub fn render(&mut self, draws: &[Draw], show_ov: bool, want_preview: bool) {
        let _ = self.device.poll(wgpu::PollType::Poll);
        let ov_frac = self.ov_h as f32 / self.h as f32;
        self.queue.write_buffer(&self.blit_ubuf, 0, bytemuck::cast_slice(&[ov_frac, if show_ov { 1.0 } else { 0.0 }, 0.0f32, 0.0]));
        for d in draws {
            self.queue.write_buffer(&d.gpu.ubuf, 0, bytemuck::cast_slice(&[d.alpha.clamp(0.0, 1.0), d.blend.idx() as f32, 0.0f32, 0.0]));
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.canvas_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for d in draws {
                rp.set_pipeline(&self.layer_pipes[d.blend.idx()]);
                rp.set_bind_group(0, &d.gpu.bind, &[]);
                rp.draw(0..3, 0..1);
            }
        }
        let do_prev = want_preview && self.prev_state.load(Ordering::SeqCst) == 0;
        if do_prev {
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.prev_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&self.prev_pipe);
                rp.set_bind_group(0, &self.blit_bind, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &self.prev_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.prev_buf,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PREVIEW_W * 4), rows_per_image: Some(self.prev_h) },
                },
                wgpu::Extent3d { width: PREVIEW_W, height: self.prev_h, depth_or_array_layers: 1 },
            );
        }
        let st = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                None
            }
            _ => None,
        };
        if let Some(st) = &st {
            let view = st.texture.create_view(&Default::default());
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
            rp.set_pipeline(&self.blit_pipe);
            rp.set_bind_group(0, &self.blit_bind, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        if let Some(st) = st {
            self.queue.present(st);
        }
        if do_prev {
            self.prev_state.store(1, Ordering::SeqCst);
            let ps = self.prev_state.clone();
            self.prev_buf.map_async(wgpu::MapMode::Read, .., move |r| {
                ps.store(if r.is_ok() { 2 } else { 3 }, Ordering::SeqCst);
            });
        }
    }

    /// 読み出しが終わっていればプレビューの画素を返す(幅 320、RGBA8)
    pub fn take_preview(&mut self) -> Option<Vec<u8>> {
        match self.prev_state.load(Ordering::SeqCst) {
            2 => {
                let v = self.prev_buf.get_mapped_range(..).ok().map(|m| m.to_vec());
                self.prev_buf.unmap();
                self.prev_state.store(0, Ordering::SeqCst);
                v
            }
            3 => {
                self.prev_buf.unmap();
                self.prev_state.store(0, Ordering::SeqCst);
                None
            }
            _ => None,
        }
    }
}
