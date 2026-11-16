//! 011:出力プレビューを、画像を作り直さずに描く。テクスチャは 1 枚だけ持ち、新しい絵が届いたら中身を書き換える
//! (`image::Handle::from_rgba` は届くたびに新しい画像として GPU に載せ直していた)。
//! 画面写真(tiny-skia で描く)のときは使えないので、呼ぶ側が画像の部品に切り替える。
use iced::mouse;
use iced::wgpu;
use iced::widget::shader::{self, Viewport};
use iced::Rectangle;
use std::sync::Arc;

/// 届いたプレビュー 1 枚(version は届くたびに増える)
#[derive(Debug)]
pub struct Frame {
    pub version: u64,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// 書き換えた回数・テクスチャを作った回数(計測用)
pub static UPLOADS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static TEXTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub struct Program {
    pub frame: Arc<Frame>,
}

impl<Message> shader::Program<Message> for Program {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> Primitive {
        Primitive { frame: self.frame.clone() }
    }
}

#[derive(Debug)]
pub struct Primitive {
    frame: Arc<Frame>,
}

pub struct Pipeline {
    pipe: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    tex: Option<(wgpu::Texture, wgpu::BindGroup, u32, u32)>,
    version: u64,
    /// 描く位置(NDC)
    ubuf: wgpu::Buffer,
}

const SHADER: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
// 描く位置(NDC):左, 上, 右, 下
@group(0) @binding(2) var<uniform> r: vec4<f32>;
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VO {
  var c = array<vec2<f32>, 6>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
  let uv = c[i];
  var o: VO;
  o.pos = vec4<f32>(mix(r.x, r.z, uv.x), mix(r.y, r.w, uv.y), 0.0, 1.0);
  o.uv = uv;
  return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSampleLevel(tex, samp, i.uv, 0.0).rgb, 1.0);
}
"#;

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("preview"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("preview"), bind_group_layouts: &[&bgl], push_constant_ranges: &[] });
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("preview"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("preview"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &sm, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &sm,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("preview"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Pipeline { pipe, bgl, sampler, tex: None, version: 0, ubuf }
    }
}

impl shader::Primitive for Primitive {
    type Pipeline = Pipeline;

    fn prepare(&self, p: &mut Pipeline, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, viewport: &Viewport) {
        let s = viewport.scale_factor();
        let ps = viewport.physical_size();
        let (pw, ph) = (ps.width.max(1) as f32, ps.height.max(1) as f32);
        let ndc = [bounds.x * s / pw * 2.0 - 1.0, 1.0 - bounds.y * s / ph * 2.0, (bounds.x + bounds.width) * s / pw * 2.0 - 1.0, 1.0 - (bounds.y + bounds.height) * s / ph * 2.0];
        let bytes: Vec<u8> = ndc.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&p.ubuf, 0, &bytes);
        let f = &self.frame;
        if f.w == 0 || f.h == 0 || f.rgba.len() < (f.w * f.h * 4) as usize || p.version == f.version {
            return;
        }
        // 大きさが同じなら同じテクスチャに書く。変わったときだけ作り直す
        if !p.tex.as_ref().is_some_and(|t| t.2 == f.w && t.3 == f.h) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("preview"),
                size: wgpu::Extent3d { width: f.w, height: f.h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("preview"),
                layout: &p.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&p.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: p.ubuf.as_entire_binding() },
                ],
            });
            p.tex = Some((tex, bind, f.w, f.h));
            TEXTURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let (tex, ..) = p.tex.as_ref().unwrap();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &f.rgba[..(f.w * f.h * 4) as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * f.w), rows_per_image: Some(f.h) },
            wgpu::Extent3d { width: f.w, height: f.h, depth_or_array_layers: 1 },
        );
        p.version = f.version;
        UPLOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn render(&self, p: &Pipeline, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, clip: &Rectangle<u32>) {
        let Some((_, bind, ..)) = &p.tex else { return };
        if clip.width == 0 || clip.height == 0 {
            return;
        }
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("preview"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rp.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);
        rp.set_pipeline(&p.pipe);
        rp.set_bind_group(0, bind, &[]);
        rp.draw(0..6, 0..1);
    }
}
