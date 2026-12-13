//! Phase 0, spike D: the library's books as hardcovers in 3D.
//!
//! Every book is the same mesh ([`mesh::Mesh::book`]), drawn once per book
//! with instancing; the covers live in one texture array. Books cast a soft
//! contact shadow, the edges are smoothed with multisampling, and books off
//! the target are not drawn. The renderer draws into a texture of the
//! caller's: Slint shows it as an image (see the `ui-slint` spike).
//!
//! Positions are in the target's pixels, so a book lands where the UI's
//! layout put its cover.
//!
//! [`curl`] turns the reader's pages with a curl, through the same GPU.

pub mod curl;
pub mod mesh;
pub mod offscreen;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

pub use wgpu;

/// One book to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Book {
    /// The centre of its cover at rest, in pixels from the target's top
    /// left corner.
    pub center: [f32; 2],
    /// Cover width and height, and the book's thickness, in pixels.
    pub size: [f32; 3],
    /// Turn about the vertical axis, in radians: positive brings the spine
    /// toward the viewer, negative the edges of the pages.
    pub yaw: f32,
    /// Turn about the horizontal axis: positive brings the head (the top)
    /// toward the viewer.
    pub pitch: f32,
    /// Turn in the plane of the cover, about its centre: positive turns it
    /// clockwise on the target.
    pub roll: f32,
    /// How far the front cover is open, in radians: 0 closed, π flat.
    pub open: f32,
    /// How far the book rises toward the viewer, in pixels.
    pub lift: f32,
    pub opacity: f32,
    /// Its cover's layer in the [`Covers`].
    pub cover: u32,
}

impl Default for Book {
    fn default() -> Self {
        Book {
            center: [0.0, 0.0],
            size: [120.0, 180.0, 24.0],
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            open: 0.0,
            lift: 0.0,
            opacity: 1.0,
            cover: 0,
        }
    }
}

/// How the scene looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    /// How far the eye stands from the books, in pixels: nearer looks more
    /// three-dimensional.
    pub eye: f32,
    /// 0: each book seen from straight in front of it; 1: every book seen
    /// from the target's centre.
    pub shared_eye: f32,
    /// Toward the light: x to the right, y down, z toward the viewer.
    pub light: [f32; 3],
    /// Shadow strength, 0 to 1, and softness (1 is the default blur).
    pub shadow: f32,
    pub softness: f32,
    /// The colour the target is cleared to, premultiplied; transparent for
    /// an overlay.
    pub clear: [f64; 4],
}

impl Default for Scene {
    fn default() -> Self {
        Scene {
            eye: 1200.0,
            shared_eye: 0.0,
            light: [-0.35, -0.55, 0.76],
            shadow: 1.0,
            softness: 1.0,
            clear: [0.0; 4],
        }
    }
}

/// What a frame drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    pub books: usize,
    /// Books left out because they fall outside the target.
    pub culled: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Globals {
    viewport: [f32; 2],
    eye: f32,
    shared_eye: f32,
    light: [f32; 4],
    shadow: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Instance {
    center: [f32; 2],
    size: [f32; 3],
    rot_x: [f32; 3],
    rot_y: [f32; 3],
    rot_z: [f32; 3],
    params: [f32; 4],
}

impl Instance {
    fn new(book: &Book) -> Instance {
        // Roll first, then pitch, then yaw. Book space: x right, y down, z
        // toward the viewer.
        let (sy, cy) = book.yaw.sin_cos();
        let (sp, cp) = book.pitch.sin_cos();
        let (sr, cr) = book.roll.sin_cos();
        // Yaw: z' = -x sin + z cos, so the spine (x < 0) comes forward.
        // Pitch: z' = -y sin + z cos, so the head (y < 0) comes forward.
        // Roll: y' = x sin + y cos, clockwise with y down.
        // Rows of each matrix.
        let yaw = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
        let pitch = [[1.0, 0.0, 0.0], [0.0, cp, sp], [0.0, -sp, cp]];
        let roll = [[cr, -sr, 0.0], [sr, cr, 0.0], [0.0, 0.0, 1.0]];
        let product = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| -> [[f32; 3]; 3] {
            std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
        };
        let m = product(yaw, product(pitch, roll));
        let column = |c: usize| -> [f32; 3] { std::array::from_fn(|r| m[r][c]) };
        Instance {
            center: book.center,
            size: book.size,
            rot_x: column(0),
            rot_y: column(1),
            rot_z: column(2),
            params: [book.open, book.lift, book.opacity, book.cover as f32],
        }
    }
}

/// Cover art for the books: one texture array, a layer per cover, with mip
/// levels for books drawn small.
#[derive(Debug)]
pub struct Covers {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    layers: u32,
    mips: u32,
}

impl Covers {
    fn new(device: &wgpu::Device, width: u32, height: u32, layers: u32) -> Covers {
        let mips = 32 - width.max(height).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("book covers"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Covers { texture, view, width, height, layers, mips }
    }

    fn bytes(&self) -> u64 {
        (0..self.mips)
            .map(|m| u64::from((self.width >> m).max(1)) * u64::from((self.height >> m).max(1)) * 4)
            .sum::<u64>()
            * u64::from(self.layers)
    }
}

/// A cover scaled to the layers' size, with its mip levels: the work of
/// [`Renderer::set_cover`] that needs no GPU, so it can run off the UI
/// thread.
#[derive(Debug, Clone)]
pub struct CoverImage {
    levels: Vec<image::RgbaImage>,
}

impl CoverImage {
    /// `rgba` is `width`×`height` pixels, 8 bits a channel; `size` the
    /// layers' ([`Renderer::cover_size`]). `None` when the bytes do not
    /// match the size.
    pub fn new(rgba: &[u8], width: u32, height: u32, size: [u32; 2]) -> Option<CoverImage> {
        let source = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
        let [w, h] = size.map(|s| s.max(1));
        let mips = 32 - w.max(h).leading_zeros();
        let filter = image::imageops::FilterType::Triangle;
        let mut levels = Vec::with_capacity(mips as usize);
        levels.push(if (width, height) == (w, h) {
            source
        } else {
            image::imageops::resize(&source, w, h, filter)
        });
        for mip in 1..mips {
            let previous = levels.last().expect("level 0 is there");
            let next = image::imageops::resize(previous, (w >> mip).max(1), (h >> mip).max(1), filter);
            levels.push(next);
        }
        Some(CoverImage { levels })
    }

    /// One colour, for a book whose cover is not there yet.
    pub fn solid(rgb: [u8; 3], size: [u32; 2]) -> CoverImage {
        let [w, h] = size.map(|s| s.max(1));
        let mips = 32 - w.max(h).leading_zeros();
        let pixel = image::Rgba([rgb[0], rgb[1], rgb[2], 255]);
        let levels = (0..mips)
            .map(|mip| image::RgbaImage::from_pixel((w >> mip).max(1), (h >> mip).max(1), pixel))
            .collect();
        CoverImage { levels }
    }

    pub fn size(&self) -> [u32; 2] {
        let level = &self.levels[0];
        [level.width(), level.height()]
    }

    /// The full-size level: RGBA rows of [`CoverImage::size`] pixels, for
    /// a cover shown flat.
    pub fn pixels(&self) -> &[u8] {
        self.levels[0].as_raw()
    }
}

/// The multisampled colour and the depth the books are drawn into before
/// the colour is resolved into the caller's target.
#[derive(Debug)]
struct Targets {
    width: u32,
    height: u32,
    color: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
}

/// Draws books into a texture.
#[derive(Debug)]
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    samples: u32,
    books: wgpu::RenderPipeline,
    shadows: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    instances: wgpu::Buffer,
    instance_capacity: usize,
    globals: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    covers: Covers,
    bind_group: wgpu::BindGroup,
    targets: Option<Targets>,
}

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl Renderer {
    /// `format` is the target's; `samples` 1 or 4. The covers are
    /// `cover_size` pixels, `layers` of them.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        cover_size: [u32; 2],
        layers: u32,
    ) -> Renderer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("books"),
            source: wgpu::ShaderSource::Wgsl(include_str!("books.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("books"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("books"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<mesh::Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint32, 4 => Uint32
            ],
        };
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                5 => Float32x2, 6 => Float32x3, 7 => Float32x3, 8 => Float32x3, 9 => Float32x3, 10 => Float32x4
            ],
        };
        let blend = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let multisample =
            wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false };
        let books = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("books"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_book"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout), Some(instance_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // The mesh winds counter-clockwise in book space, y down:
                // clockwise once y points up in clip space.
                front_face: wgpu::FrontFace::Cw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_book"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let shadows = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("book shadows"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(instance_layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            // Under every book: drawn first, they leave the depth alone.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mesh = mesh::Mesh::book();
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("book mesh"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("book mesh indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("books globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_capacity = 64;
        let instances = Self::instance_buffer(device, instance_capacity);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("covers"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let covers = Covers::new(device, cover_size[0], cover_size[1], layers.max(1));
        let bind_group = Self::bind_group(device, &layout, &globals, &covers, &sampler);
        Renderer {
            device: device.clone(),
            queue: queue.clone(),
            format,
            samples,
            books,
            shadows,
            vertices,
            indices,
            index_count: mesh.indices.len() as u32,
            instances,
            instance_capacity,
            globals,
            layout,
            sampler,
            covers,
            bind_group,
            targets: None,
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("book instances"),
            size: (capacity * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        covers: &Covers,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("books"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&covers.view),
                },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn cover_layers(&self) -> u32 {
        self.covers.layers
    }

    /// The size every cover is scaled to.
    pub fn cover_size(&self) -> [u32; 2] {
        [self.covers.width, self.covers.height]
    }

    /// Makes room for `layers` covers of `size` pixels, dropping the ones
    /// there were.
    pub fn resize_covers(&mut self, size: [u32; 2], layers: u32) {
        let [width, height] = size.map(|s| s.max(1));
        self.covers = Covers::new(&self.device, width, height, layers.max(1));
        self.bind_group =
            Self::bind_group(&self.device, &self.layout, &self.globals, &self.covers, &self.sampler);
    }

    /// Puts a cover in a layer, scaled to the layer's size, with its mip
    /// levels. RGBA, 8 bits a channel, rows of `width` pixels.
    pub fn set_cover(&mut self, layer: u32, rgba: &[u8], width: u32, height: u32) {
        match CoverImage::new(rgba, width, height, self.cover_size()) {
            Some(cover) => self.upload_cover(layer, &cover),
            None => log::warn!("cover {layer}: {} bytes for {width}×{height}", rgba.len()),
        }
    }

    /// Puts a cover made with [`CoverImage::new`] in a layer.
    pub fn upload_cover(&mut self, layer: u32, cover: &CoverImage) {
        assert!(layer < self.covers.layers, "cover layer {layer} of {}", self.covers.layers);
        if cover.size() != self.cover_size() || cover.levels.len() != self.covers.mips as usize {
            log::warn!("cover {layer}: made for {:?}, the layers are {:?}", cover.size(), self.cover_size());
            return;
        }
        for (mip, level) in cover.levels.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.covers.texture,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * level.width()),
                    rows_per_image: Some(level.height()),
                },
                wgpu::Extent3d { width: level.width(), height: level.height(), depth_or_array_layers: 1 },
            );
        }
    }

    /// Bytes of GPU memory the renderer holds: covers, the multisampled
    /// colour and depth, and buffers. The caller's target is not counted.
    pub fn memory(&self) -> u64 {
        let targets = self.targets.as_ref().map_or(0, |t| {
            let pixels = u64::from(t.width) * u64::from(t.height) * u64::from(self.samples);
            pixels * 4 * (1 + u64::from(t.color.is_some()))
        });
        let buffers =
            self.vertices.size() + self.indices.size() + self.instances.size() + self.globals.size();
        self.covers.bytes() + targets + buffers
    }

    fn targets(&mut self, width: u32, height: u32) {
        if self.targets.as_ref().is_some_and(|t| t.width == width && t.height == height) {
            return;
        }
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = |label, format| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: self.samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = (self.samples > 1).then(|| texture("books multisampled", self.format));
        let depth = texture("books depth", DEPTH);
        self.targets = Some(Targets { width, height, color, depth });
    }

    /// Draws `books` into `target`, `width`×`height` pixels of the
    /// renderer's format, and submits the work.
    pub fn render(
        &mut self,
        target: &wgpu::TextureView,
        width: u32,
        height: u32,
        books: &[Book],
        scene: &Scene,
    ) -> Drawn {
        let (visible, culled) = visible_books(books, width as f32, height as f32);
        let instances: Vec<Instance> = visible.iter().map(Instance::new).collect();
        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instances = Self::instance_buffer(&self.device, self.instance_capacity);
        }
        if !instances.is_empty() {
            self.queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
        }
        let [x, y, z] = scene.light;
        let length = (x * x + y * y + z * z).sqrt().max(1e-6);
        let light = [x / length, y / length, z / length];
        let globals = Globals {
            viewport: [width as f32, height as f32],
            eye: scene.eye.max(1.0),
            shared_eye: scene.shared_eye,
            light: [light[0], light[1], light[2], 0.0],
            shadow: [scene.shadow, scene.softness, mesh::BOARD, 0.0],
        };
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        self.targets(width, height);
        let targets = self.targets.as_ref().expect("made above");
        let (view, resolve_target) = match &targets.color {
            Some(color) => (color, Some(target)),
            None => (target, None),
        };
        let [r, g, b, a] = scene.clear;
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("books") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("books"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        // The resolved target is what counts.
                        store: if resolve_target.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if !instances.is_empty() {
                let count = instances.len() as u32;
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
                if scene.shadow > 0.0 {
                    pass.set_pipeline(&self.shadows);
                    pass.draw(0..4, 0..count);
                }
                pass.set_pipeline(&self.books);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.set_vertex_buffer(1, self.instances.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.draw_indexed(0..self.index_count, 0, 0..count);
            }
        }
        self.queue.submit([encoder.finish()]);
        Drawn { books: instances.len(), culled }
    }
}

/// The books that can show on a `width`×`height` target: a generous circle
/// round each, which holds any turn and its shadow.
fn visible_books(books: &[Book], width: f32, height: f32) -> (Vec<Book>, usize) {
    let mut culled = 0;
    let visible = books
        .iter()
        .filter(|b| {
            let [w, h, t] = b.size;
            let reach = (w * w + h * h + t * t).sqrt() + b.lift.abs() + 40.0;
            let [x, y] = b.center;
            let inside = x + reach >= 0.0 && x - reach <= width && y + reach >= 0.0 && y - reach <= height;
            let shown = inside && b.opacity > 0.0;
            if !shown {
                culled += 1;
            }
            shown
        })
        .copied()
        .collect();
    (visible, culled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_brings_the_spine_forward() {
        let book = Book { yaw: 0.5, ..Default::default() };
        let i = Instance::new(&book);
        // The spine's centre, x = -0.5: its z after the turn.
        let z = -0.5 * i.rot_x[2];
        assert!(z > 0.0, "spine went back: {z}");
    }

    #[test]
    fn rotation_brings_the_head_forward() {
        let book = Book { pitch: 0.4, ..Default::default() };
        let i = Instance::new(&book);
        let z = -0.5 * i.rot_y[2];
        assert!(z > 0.0, "head went back: {z}");
    }

    #[test]
    fn books_off_the_target_are_left_out() {
        let books = [
            Book { center: [100.0, 100.0], ..Default::default() },
            Book { center: [-1000.0, 100.0], ..Default::default() },
            Book { center: [100.0, 5000.0], ..Default::default() },
            Book { center: [100.0, 100.0], opacity: 0.0, ..Default::default() },
        ];
        let (visible, culled) = visible_books(&books, 800.0, 600.0);
        assert_eq!(visible.len(), 1);
        assert_eq!(culled, 3);
    }
}
