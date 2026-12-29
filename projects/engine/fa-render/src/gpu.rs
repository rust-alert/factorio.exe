//! wgpu 离屏 GPU 渲染器（V2）：真实无窗口设备、提交、读回与设备身份记录。

use std::collections::HashMap;

use wgpu::util::DeviceExt;

use crate::model::{DrawItem, FrameImage, GpuFrame, RenderError, RenderScene};

const SHADER: &str = r#"
struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};
@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.pos = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(t, s, in.uv) * in.color;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

pub struct GpuOffscreenRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    backend: String,
    device_type: String,
    driver: String,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white_bind: wgpu::BindGroup,
    submits: u64,
    readbacks: u64,
}

fn create_pipeline(
    device: &wgpu::Device,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout, wgpu::Sampler) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("fa-offscreen-shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("fa-offscreen-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("fa-offscreen-pl"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("fa-offscreen-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("fa-offscreen-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });
    (pipeline, bind_group_layout, sampler)
}

impl GpuOffscreenRenderer {
    pub fn new() -> Result<Self, RenderError> {
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        instance_desc.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(instance_desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|error| RenderError::GpuUnavailable(error.to_string()))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fa-offscreen-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: Default::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::default(),
        }))
        .map_err(|error| RenderError::GpuUnavailable(error.to_string()))?;
        let (pipeline, bind_group_layout, sampler) = create_pipeline(&device);
        let white_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fa-offscreen-white"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &white_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let white_view = white_texture.create_view(&Default::default());
        let white_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fa-offscreen-white-bg"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let adapter_name = if info.name.is_empty() {
            "wgpu-adapter".to_string()
        } else {
            info.name
        };
        Ok(Self {
            device,
            queue,
            adapter_name,
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver: info.driver,
            pipeline,
            bind_group_layout,
            sampler,
            white_bind,
            submits: 0,
            readbacks: 0,
        })
    }

    pub fn device_identity(&self) -> String {
        format!(
            "{} [backend={}, type={}, driver={}]",
            self.adapter_name, self.backend, self.device_type, self.driver
        )
    }

    pub fn submit_seq(&self) -> u64 {
        self.submits
    }

    pub fn readback_seq(&self) -> u64 {
        self.readbacks
    }

    fn upload_bind_group(
        &self,
        texture: &crate::model::TextureResource,
    ) -> Result<wgpu::BindGroup, RenderError> {
        let gpu_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&texture.label),
            size: wgpu::Extent3d {
                width: texture.width,
                height: texture.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &texture.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(texture.width * 4),
                rows_per_image: Some(texture.height),
            },
            wgpu::Extent3d {
                width: texture.width,
                height: texture.height,
                depth_or_array_layers: 1,
            },
        );
        let view = gpu_texture.create_view(&Default::default());
        Ok(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fa-offscreen-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }))
    }

    pub fn render(&mut self, scene: &RenderScene) -> Result<GpuFrame, RenderError> {
        scene.validate()?;

        let mut bind_groups: HashMap<u32, wgpu::BindGroup> = HashMap::new();
        for texture in &scene.textures {
            bind_groups.insert(texture.id, self.upload_bind_group(texture)?);
        }

        let phys_w = scene.physical_width as f32;
        let phys_h = scene.physical_height as f32;
        let dpi = scene.dpi_scale;
        let to_ndc =
            |x: f32, y: f32| -> [f32; 2] { [(x / phys_w) * 2.0 - 1.0, 1.0 - (y / phys_h) * 2.0] };

        let mut vertices: Vec<Vertex> = Vec::with_capacity(scene.items.len() * 6);
        let mut item_textures: Vec<Option<u32>> = Vec::with_capacity(scene.items.len());
        for item in &scene.items {
            match item {
                DrawItem::Quad { rect, color, .. } => {
                    let x0 = rect.x * dpi;
                    let y0 = rect.y * dpi;
                    let x1 = (rect.x + rect.w) * dpi;
                    let y1 = (rect.y + rect.h) * dpi;
                    let p00 = Vertex {
                        pos: to_ndc(x0, y0),
                        uv: [0.0, 0.0],
                        color: *color,
                    };
                    let p10 = Vertex {
                        pos: to_ndc(x1, y0),
                        uv: [1.0, 0.0],
                        color: *color,
                    };
                    let p11 = Vertex {
                        pos: to_ndc(x1, y1),
                        uv: [1.0, 1.0],
                        color: *color,
                    };
                    let p01 = Vertex {
                        pos: to_ndc(x0, y1),
                        uv: [0.0, 1.0],
                        color: *color,
                    };
                    vertices.extend_from_slice(&[p00, p10, p11, p00, p11, p01]);
                    item_textures.push(None);
                }
                DrawItem::TexQuad {
                    texture,
                    dest,
                    uv,
                    color,
                    angle_rad,
                    pivot_x,
                    pivot_y,
                    ..
                } => {
                    let x0 = dest.x * dpi;
                    let y0 = dest.y * dpi;
                    let x1 = x0 + dest.w * dpi;
                    let y1 = y0 + dest.h * dpi;
                    let u0 = uv.x;
                    let v0 = uv.y;
                    let u1 = uv.x + uv.w;
                    let v1 = uv.y + uv.h;
                    let (p00, p10, p11, p01) = if angle_rad.abs() < 1e-8 {
                        ([x0, y0], [x1, y0], [x1, y1], [x0, y1])
                    } else {
                        let (sin, cos) = angle_rad.sin_cos();
                        let cx = x0 + pivot_x * dpi;
                        let cy = y0 + pivot_y * dpi;
                        let rot = |px: f32, py: f32| -> [f32; 2] {
                            let dx = px - cx;
                            let dy = py - cy;
                            [cx + dx * cos - dy * sin, cy + dx * sin + dy * cos]
                        };
                        (rot(x0, y0), rot(x1, y0), rot(x1, y1), rot(x0, y1))
                    };
                    let v00 = Vertex {
                        pos: to_ndc(p00[0], p00[1]),
                        uv: [u0, v0],
                        color: *color,
                    };
                    let v10 = Vertex {
                        pos: to_ndc(p10[0], p10[1]),
                        uv: [u1, v0],
                        color: *color,
                    };
                    let v11 = Vertex {
                        pos: to_ndc(p11[0], p11[1]),
                        uv: [u1, v1],
                        color: *color,
                    };
                    let v01 = Vertex {
                        pos: to_ndc(p01[0], p01[1]),
                        uv: [u0, v1],
                        color: *color,
                    };
                    vertices.extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
                    item_textures.push(Some(*texture));
                }
            }
        }

        let vertex_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fa-offscreen-vbo"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });

        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fa-offscreen-target"),
            size: wgpu::Extent3d {
                width: scene.physical_width,
                height: scene.physical_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fa-offscreen-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fa-offscreen-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(scene.clear_color[0].clamp(0.0, 1.0)),
                            g: f64::from(scene.clear_color[1].clamp(0.0, 1.0)),
                            b: f64::from(scene.clear_color[2].clamp(0.0, 1.0)),
                            a: f64::from(scene.clear_color[3].clamp(0.0, 1.0)),
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, vertex_buffer.slice(..));
            for (index, texture_id) in item_textures.iter().enumerate() {
                let bind = match texture_id {
                    None => &self.white_bind,
                    Some(id) => bind_groups
                        .get(id)
                        .ok_or(RenderError::MissingTexture(*id))?,
                };
                pass.set_bind_group(0, bind, &[]);
                let first = index as u32 * 6;
                pass.draw(first..first + 6, 0..1);
            }
        }

        let unpadded = scene.physical_width * 4;
        let padded = unpadded.div_ceil(256) * 256;
        let readback_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fa-offscreen-readback"),
            size: u64::from(padded) * u64::from(scene.physical_height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(scene.physical_height),
                },
            },
            wgpu::Extent3d {
                width: scene.physical_width,
                height: scene.physical_height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        self.submits += 1;

        let slice = readback_buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| RenderError::Readback(error.to_string()))?;
        rx.recv()
            .map_err(|error| RenderError::Readback(error.to_string()))?
            .map_err(|error| RenderError::Readback(error.to_string()))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| RenderError::Readback(error.to_string()))?;
        let mut pixels = Vec::with_capacity((unpadded * scene.physical_height) as usize);
        for row in 0..scene.physical_height as usize {
            let start = row * padded as usize;
            let end = start + unpadded as usize;
            pixels.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        readback_buffer.unmap();
        self.readbacks += 1;

        Ok(GpuFrame {
            image: FrameImage {
                width: scene.physical_width,
                height: scene.physical_height,
                pixels,
            },
            adapter_name: self.adapter_name.clone(),
            backend: self.backend.clone(),
            device_type: self.device_type.clone(),
            driver: self.driver.clone(),
            submit_seq: self.submits,
            readback_seq: self.readbacks,
        })
    }
}
