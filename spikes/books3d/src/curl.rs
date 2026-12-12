//! A page that turns by curling, as paper does (`curl.wgsl`): past a fold
//! line it rolls up round a cylinder that sweeps across the page, its back
//! showing the print through a little, and uncovers the next page under a
//! soft shadow. One pass over the target, two page textures.
//!
//! A forward turn lifts the leaving page from its bottom right corner and
//! carries it off to the left; a turn back brings the arriving page in
//! from the left the same way, played backward.

use bytemuck::{Pod, Zeroable};

/// Where the fold stands at one moment of a forward turn, in the target's
/// pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fold {
    /// A point of the fold line.
    pub origin: [f32; 2],
    /// Across the fold, toward the edge that lifts: unit length.
    pub dir: [f32; 2],
    /// The radius of the cylinder the page rolls round.
    pub radius: f32,
}

impl Fold {
    /// The fold `progress` (0 to 1) of the way through a forward turn of a
    /// `size` page, eased in and out. At 0 nothing is lifted; at 1 the
    /// page has rolled off the left edge.
    pub fn at(progress: f32, size: [f32; 2]) -> Fold {
        let [width, height] = size;
        let p = ease(progress.clamp(0.0, 1.0));
        // A wider roll as more of the page comes up.
        let radius = width * (0.05 + 0.06 * p);
        // The bottom corner leads, and the fold straightens as it goes.
        let tilt = 0.34 * (1.0 - p).powf(1.5);
        let dir = [tilt.cos(), tilt.sin()];
        // Through the bottom edge: from the right corner, where nothing is
        // past it, to a radius beyond the left edge, where the roll has
        // left the page.
        let end = -1.05 * width * 0.11;
        let x = width + (end - width) * p;
        Fold { origin: [x, height], dir, radius }
    }

    /// How far `point` is past the fold: positive where the page lifts.
    pub fn past(&self, point: [f32; 2]) -> f32 {
        (point[0] - self.origin[0]) * self.dir[0] + (point[1] - self.origin[1]) * self.dir[1]
    }
}

/// Slow off, slow in: a hand turning a page.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// One frame of a turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    /// 0: the leaving page lies flat; 1: the arriving page shows alone.
    pub progress: f32,
    /// Forward (to the next page) or back.
    pub forward: bool,
    /// The back of the paper, premultiplied RGBA, 0 to 1.
    pub paper: [f32; 4],
    /// How dark the curl's shadows are, 0 to 1.
    pub shadow: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    size: [f32; 2],
    origin: [f32; 2],
    dir: [f32; 2],
    radius: f32,
    shadow: f32,
    paper: [f32; 4],
}

#[derive(Debug)]
struct Pages {
    size: [u32; 2],
    leaving: wgpu::Texture,
    arriving: wgpu::Texture,
    /// The leaving page curls over the arriving one.
    forward: wgpu::BindGroup,
    /// The arriving page curls back over the leaving one.
    back: wgpu::BindGroup,
}

/// Draws page turns into a texture.
#[derive(Debug)]
pub struct PageCurl {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    pages: Option<Pages>,
}

impl PageCurl {
    /// `format` is the target's.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> PageCurl {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("page curl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("curl.wgsl").into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("page curl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("page curl"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("page curl"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_curl"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_curl"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("pages"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("page curl"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        PageCurl {
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
            layout,
            sampler,
            uniforms,
            pages: None,
        }
    }

    /// The two pages of a turn: premultiplied RGBA rows of `width` ×
    /// `height` pixels each.
    pub fn set_pages(&mut self, leaving: &[u8], arriving: &[u8], width: u32, height: u32) {
        let bytes = 4 * width as usize * height as usize;
        assert!(leaving.len() == bytes && arriving.len() == bytes, "pages of {width}×{height}");
        if self.pages.as_ref().is_none_or(|pages| pages.size != [width, height]) {
            self.pages = Some(self.make_pages(width, height));
        }
        let pages = self.pages.as_ref().expect("made above");
        for (texture, pixels) in [(&pages.leaving, leaving), (&pages.arriving, arriving)] {
            self.queue.write_texture(
                texture.as_image_copy(),
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: None,
                },
                texture.size(),
            );
        }
    }

    fn make_pages(&self, width: u32, height: u32) -> Pages {
        let texture = |label| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let leaving = texture("leaving page");
        let arriving = texture("arriving page");
        let bind = |front: &wgpu::Texture, below: &wgpu::Texture| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("page curl"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&front.create_view(&Default::default())),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&below.create_view(&Default::default())),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        let forward = bind(&leaving, &arriving);
        let back = bind(&arriving, &leaving);
        Pages { size: [width, height], leaving, arriving, forward, back }
    }

    /// Lets the pages' textures go, until the next `set_pages`.
    pub fn release(&mut self) {
        self.pages = None;
    }

    /// The pages' size, once set.
    pub fn page_size(&self) -> Option<[u32; 2]> {
        self.pages.as_ref().map(|pages| pages.size)
    }

    /// Bytes of video memory the two pages take.
    pub fn memory(&self) -> u64 {
        self.pages.as_ref().map_or(0, |pages| 2 * 4 * u64::from(pages.size[0]) * u64::from(pages.size[1]))
    }

    /// Draws `turn` into `target`, `width` × `height` pixels, which the
    /// pages stretch to. Nothing without pages.
    pub fn render(&mut self, target: &wgpu::TextureView, width: u32, height: u32, turn: &Turn) {
        let Some(pages) = &self.pages else { return };
        let size = [width as f32, height as f32];
        // Back is forward played backward, with the pages' parts swapped.
        let (progress, bind_group) =
            if turn.forward { (turn.progress, &pages.forward) } else { (1.0 - turn.progress, &pages.back) };
        let fold = Fold::at(progress, size);
        // The shadow leaves with the page: none once the roll is gone.
        let fade = 1.0 - ease(((progress - 0.8) / 0.2).clamp(0.0, 1.0));
        let uniforms = Uniforms {
            size,
            origin: fold.origin,
            dir: fold.dir,
            radius: fold.radius,
            shadow: turn.shadow * fade,
            paper: turn.paper,
        };
        self.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("page curl") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("page curl"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    // Every pixel is drawn.
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [600.0, 900.0];
    const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [600.0, 0.0], [0.0, 900.0], [600.0, 900.0]];

    #[test]
    fn a_turn_starts_with_nothing_lifted() {
        let fold = Fold::at(0.0, SIZE);
        for corner in CORNERS {
            assert!(fold.past(corner) <= 0.01, "{corner:?} is past the fold");
        }
    }

    #[test]
    fn the_bottom_corner_lifts_first() {
        let fold = Fold::at(0.1, SIZE);
        assert!(fold.past([600.0, 900.0]) > 0.0);
        assert!(fold.past([600.0, 900.0]) > fold.past([600.0, 0.0]));
    }

    #[test]
    fn a_turn_ends_with_the_roll_past_the_left_edge() {
        let fold = Fold::at(1.0, SIZE);
        assert_eq!(fold.dir, [1.0, 0.0]);
        // Every point of the page is past the cylinder: the roll, at most
        // a radius from the fold, lies left of the page.
        for corner in CORNERS {
            assert!(fold.past(corner) > fold.radius, "{corner:?}: {fold:?}");
        }
    }

    #[test]
    fn the_fold_moves_one_way() {
        let mut last = f32::INFINITY;
        for step in 0..=20 {
            let fold = Fold::at(step as f32 / 20.0, SIZE);
            let middle = fold.past([300.0, 450.0]);
            assert!(-middle <= last, "step {step}");
            last = -middle;
        }
    }
}
