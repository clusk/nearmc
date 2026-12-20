//! Draws the app's cell grid (the same buffer the terminal frontend prints)
//! with wgpu: one instanced quad per cell background, one per glyph.
//! Glyphs come from a texture atlas, box drawing from [`crate::boxes`].

use std::mem::size_of;

use bytemuck::{Pod, Zeroable};
use nearmc_app::{Buffer, Rect};
use ratatui_core::buffer::Cell;
use ratatui_core::style::{Color, Modifier};

use crate::atlas::{GlyphAtlas, GlyphKey};
use crate::boxes;
use crate::font::{self, CellMetrics, FontConfig};

const ATLAS_SIZE: u32 = 2048;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct RectInstance {
    pos: [f32; 2],
    size: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GlyphInstance {
    pos: [f32; 2],
    size: [f32; 2],
    uv_pos: [f32; 2],
    uv_size: [f32; 2],
    color: [f32; 4],
    flags: u32,
    _pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    origin: [f32; 2],
    shift: [f32; 2],
    _pad: [f32; 2],
}

/// An instance buffer that grows when a frame needs more room.
struct Instances {
    buffer: wgpu::Buffer,
    capacity: u64,
    count: u32,
    label: &'static str,
}

impl Instances {
    fn new(device: &wgpu::Device, label: &'static str) -> Self {
        let capacity = 4096;
        Self { buffer: Self::create(device, label, capacity), capacity, count: 0, label }
    }

    fn create(device: &wgpu::Device, label: &'static str, bytes: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn upload<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, items: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(items);
        let needed = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if needed > self.capacity {
            self.capacity = needed.next_power_of_two();
            self.buffer = Self::create(device, self.label, self.capacity);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytes);
        }
        self.count = u32::try_from(items.len()).unwrap_or(u32::MAX);
    }
}

/// What one frame shows.
pub struct Frame<'a> {
    pub buffer: &'a Buffer,
    /// The text cursor (command line, input field), in cells.
    pub cursor: Option<(u16, u16)>,
    /// Render target size in physical pixels.
    pub target: (u32, u32),
    /// Parts of the grid drawn sliding (smooth scrolling) instead of from
    /// `buffer`.
    pub slides: &'a [Slide],
}

/// A part of the grid caught between two scroll positions: its rows drawn
/// `offset` of a row higher than their cells, clipped to `area`.
#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    /// In cells.
    pub area: Rect,
    /// `area.height + 1` rows of `area.width` cells; `None` is an empty row.
    pub rows: Vec<Option<Vec<Cell>>>,
    /// How far up, 0 to 1 of a row.
    pub offset: f32,
    /// The background of empty rows.
    pub blank: Color,
}

/// Instance ranges drawn clipped to a rectangle (in pixels).
struct Clip {
    scissor: (u32, u32, u32, u32),
    rects: std::ops::Range<u32>,
    glyphs: std::ops::Range<u32>,
}

pub struct GridRenderer {
    rect_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    atlas_layout: wgpu::BindGroupLayout,
    atlas_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    atlas: GlyphAtlas,
    srgb: bool,
    font: FontConfig,
    family: Option<String>,
    scale: f32,
    metrics: CellMetrics,
    rects: Instances,
    glyphs: Instances,
    // Reused between frames.
    rect_scratch: Vec<RectInstance>,
    glyph_scratch: Vec<GlyphInstance>,
    /// The instances before these are drawn unclipped.
    base: (u32, u32),
    clips: Vec<Clip>,
    /// The size of the last frame, to reset the scissor rectangle.
    target: (u32, u32),
}

impl GridRenderer {
    #[must_use]
    #[allow(clippy::too_many_lines, reason = "pipeline setup is one long description")]
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, font: FontConfig, scale: f32) -> Self {
        let srgb = format.is_srgb();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nearmc grid shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nearmc uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nearmc atlas"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // Glyphs are drawn 1:1 at whole pixels: nearest sampling is exact.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nearmc atlas sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..wgpu::SamplerDescriptor::default()
        });
        let atlas = GlyphAtlas::new(device, ATLAS_SIZE, srgb);
        let atlas_group = Self::atlas_group(device, &atlas_layout, &atlas, &sampler);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nearmc uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nearmc uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let rect_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nearmc rects"),
            bind_group_layouts: &[&uniform_layout],
            push_constant_ranges: &[],
        });
        let glyph_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nearmc glyphs"),
            bind_group_layouts: &[&uniform_layout, &atlas_layout],
            push_constant_ranges: &[],
        });
        let rect_attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];
        let glyph_attributes = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2, 4 => Float32x4, 5 => Uint32
        ];
        let pipeline = |label, layout, vs, fs, stride, attributes: &[wgpu::VertexAttribute]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes,
                    }],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let rect_pipeline = pipeline(
            "nearmc rects",
            &rect_layout,
            "vs_rect",
            "fs_rect",
            size_of::<RectInstance>() as u64,
            &rect_attributes,
        );
        let glyph_pipeline = pipeline(
            "nearmc glyphs",
            &glyph_layout,
            "vs_glyph",
            "fs_glyph",
            size_of::<GlyphInstance>() as u64,
            &glyph_attributes,
        );
        let family = font::resolve_family(&font.family);
        let metrics = font::measure(&font, family.as_deref(), scale);
        Self {
            rect_pipeline,
            glyph_pipeline,
            uniforms,
            uniform_group,
            atlas_layout,
            atlas_group,
            sampler,
            atlas,
            srgb,
            font,
            family,
            scale,
            metrics,
            rects: Instances::new(device, "nearmc rect instances"),
            glyphs: Instances::new(device, "nearmc glyph instances"),
            rect_scratch: Vec::new(),
            glyph_scratch: Vec::new(),
            base: (0, 0),
            clips: Vec::new(),
            target: (1, 1),
        }
    }

    fn atlas_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        atlas: &GlyphAtlas,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nearmc atlas"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(atlas.view()) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    /// The cell size at the current scale.
    #[must_use]
    pub const fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    #[must_use]
    pub const fn font(&self) -> &FontConfig {
        &self.font
    }

    /// The display scale the font is measured for.
    #[must_use]
    pub const fn scale(&self) -> f32 {
        self.scale
    }

    /// The grid that fits `target` physical pixels: columns and rows.
    #[must_use]
    pub fn grid(&self, target: (u32, u32)) -> (u16, u16) {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "window sizes in pixels"
        )]
        let fit = |pixels: u32, cell: f32| ((pixels as f32 / cell).floor() as u32).clamp(1, u32::from(u16::MAX));
        let cols = u16::try_from(fit(target.0, self.metrics.width)).unwrap_or(u16::MAX);
        let rows = u16::try_from(fit(target.1, self.metrics.height)).unwrap_or(u16::MAX);
        (cols, rows)
    }

    /// A new display scale (`HiDPI`) or font size: new metrics, new glyphs.
    pub fn set_font(&mut self, font: FontConfig, scale: f32) {
        if font == self.font && (scale - self.scale).abs() < f32::EPSILON {
            return;
        }
        self.family = font::resolve_family(&font.family);
        self.metrics = font::measure(&font, self.family.as_deref(), scale);
        self.font = font;
        self.scale = scale;
        self.atlas.clear();
    }

    /// Builds and uploads the instances of a frame.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame<'_>) {
        // A full atlas starts over in the middle of a frame; build once more
        // then, so that no glyph points into the old contents.
        let generation = self.atlas.generation();
        self.build(queue, frame);
        if self.atlas.generation() != generation {
            self.build(queue, frame);
        }
        #[allow(clippy::cast_precision_loss, reason = "window sizes are far below 2^24")]
        let uniforms = Uniforms { viewport: [frame.target.0 as f32, frame.target.1 as f32], ..Uniforms::default() };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        self.atlas_group = Self::atlas_group(device, &self.atlas_layout, &self.atlas, &self.sampler);
        self.rects.upload(device, queue, &self.rect_scratch);
        self.glyphs.upload(device, queue, &self.glyph_scratch);
    }

    /// The color to clear the window with: the margin around the grid.
    #[must_use]
    pub fn clear_color(&self, buffer: &Buffer) -> wgpu::Color {
        let area = buffer.area;
        let bg = if area.height > 0 { buffer[(area.x, area.y + area.height - 1)].bg } else { Color::Reset };
        let [r, g, b, a] = self.color(bg, DEFAULT_BG);
        wgpu::Color { r: f64::from(r), g: f64::from(g), b: f64::from(b), a: f64::from(a) }
    }

    fn build(&mut self, queue: &wgpu::Queue, frame: &Frame<'_>) {
        let m = self.metrics;
        let buffer = frame.buffer;
        let area = buffer.area;
        let mut rects = std::mem::take(&mut self.rect_scratch);
        let mut glyphs = std::mem::take(&mut self.glyph_scratch);
        rects.clear();
        glyphs.clear();
        let sliding = |x: u16, y: u16| frame.slides.iter().any(|s| s.area.contains((x, y).into()));
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                if sliding(x, y) {
                    continue;
                }
                let (px, py) = (f32::from(x - area.x) * m.width, f32::from(y - area.y) * m.height);
                self.push_cell(queue, &mut rects, &mut glyphs, &buffer[(x, y)], px, py);
            }
        }
        if let Some((cx, cy)) = frame.cursor.filter(|(x, y)| area.contains((*x, *y).into())) {
            let cell = &buffer[(cx, cy)];
            let color = self.color(cell.fg, DEFAULT_FG);
            let (px, py) = (f32::from(cx - area.x) * m.width, f32::from(cy - area.y) * m.height);
            let bar = (m.width / 6.0).round().max(2.0);
            rects.push(RectInstance { pos: [px, py], size: [bar, m.height], color });
        }
        let count = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
        self.base = (count(rects.len()), count(glyphs.len()));
        self.clips.clear();
        for slide in frame.slides {
            let (r0, g0) = (count(rects.len()), count(glyphs.len()));
            let x0 = f32::from(slide.area.x.saturating_sub(area.x)) * m.width;
            let y0 = f32::from(slide.area.y.saturating_sub(area.y)) * m.height;
            let blank = Cell::default().set_bg(slide.blank).clone();
            for (r, row) in slide.rows.iter().enumerate() {
                #[allow(clippy::cast_precision_loss, reason = "a few rows")]
                let py = y0 + (r as f32 - slide.offset) * m.height;
                for col in 0..slide.area.width {
                    let cell = row.as_ref().and_then(|cells| cells.get(usize::from(col))).unwrap_or(&blank);
                    let px = x0 + f32::from(col) * m.width;
                    self.push_cell(queue, &mut rects, &mut glyphs, cell, px, py);
                }
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "pixels on screen")]
            let px = |v: f32| v.round().max(0.0) as u32;
            let (sx, sy) = (px(x0).min(frame.target.0), px(y0).min(frame.target.1));
            let sw = px(f32::from(slide.area.width) * m.width).min(frame.target.0 - sx);
            let sh = px(f32::from(slide.area.height) * m.height).min(frame.target.1 - sy);
            self.clips.push(Clip {
                scissor: (sx, sy, sw, sh),
                rects: r0..count(rects.len()),
                glyphs: g0..count(glyphs.len()),
            });
        }
        self.target = frame.target;
        self.rect_scratch = rects;
        self.glyph_scratch = glyphs;
    }

    /// The instances of one cell at a pixel position.
    fn push_cell(
        &mut self,
        queue: &wgpu::Queue,
        rects: &mut Vec<RectInstance>,
        glyphs: &mut Vec<GlyphInstance>,
        cell: &Cell,
        px: f32,
        py: f32,
    ) {
        let m = self.metrics;
        // Whole pixels, so the grid stays crisp.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "cell sizes are small")]
        let (cell_w, cell_h) = (m.width as u32, m.height as u32);
        let reversed = cell.modifier.contains(Modifier::REVERSED);
        let (fg, bg) = if reversed { (cell.bg, cell.fg) } else { (cell.fg, cell.bg) };
        let (fg, bg) = (self.color(fg, DEFAULT_FG), self.color(bg, DEFAULT_BG));
        rects.push(RectInstance { pos: [px, py], size: [m.width, m.height], color: bg });
        if cell.modifier.contains(Modifier::UNDERLINED) {
            let thick = (m.height / 14.0).round().max(1.0);
            rects.push(RectInstance { pos: [px, py + m.baseline + thick], size: [m.width, thick], color: fg });
        }
        let Some(ch) = cell.symbol().chars().next().filter(|c| !c.is_whitespace()) else { return };
        let bold = cell.modifier.contains(Modifier::BOLD);
        let italic = cell.modifier.contains(Modifier::ITALIC);
        let drawn = boxes::is_drawn(ch);
        let key = GlyphKey {
            ch,
            drawn,
            bold: bold && !drawn,
            italic: italic && !drawn,
            size_bits: m.font_px.to_bits() ^ m.height.to_bits(),
        };
        let family = self.family.clone();
        let glyph = self.atlas.get(queue, key, || {
            if drawn {
                boxes::draw(ch, cell_w, cell_h, m.baseline)
            } else {
                font::rasterize(ch, family.as_deref(), bold, italic, m.font_px, m.height)
            }
        });
        let Some(glyph) = glyph else { return };
        glyphs.push(GlyphInstance {
            pos: [px + glyph.left, py + m.baseline - glyph.top],
            size: [glyph.width, glyph.height],
            uv_pos: [glyph.x, glyph.y],
            uv_size: [glyph.width, glyph.height],
            color: fg,
            flags: u32::from(glyph.color),
            _pad: [0; 3],
        });
    }

    /// Draws the prepared frame into `pass`.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(0, &self.uniform_group, &[]);
        let draw_rects = |pass: &mut wgpu::RenderPass<'_>, range: std::ops::Range<u32>| {
            if !range.is_empty() {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_vertex_buffer(0, self.rects.buffer.slice(..));
                pass.draw(0..6, range);
            }
        };
        let draw_glyphs = |pass: &mut wgpu::RenderPass<'_>, range: std::ops::Range<u32>| {
            if !range.is_empty() {
                pass.set_pipeline(&self.glyph_pipeline);
                pass.set_bind_group(1, &self.atlas_group, &[]);
                pass.set_vertex_buffer(0, self.glyphs.buffer.slice(..));
                pass.draw(0..6, range);
            }
        };
        draw_rects(pass, 0..self.base.0.min(self.rects.count));
        draw_glyphs(pass, 0..self.base.1.min(self.glyphs.count));
        for clip in &self.clips {
            let (x, y, w, h) = clip.scissor;
            if w == 0 || h == 0 {
                continue;
            }
            pass.set_scissor_rect(x, y, w, h);
            draw_rects(pass, clip.rects.clone());
            draw_glyphs(pass, clip.glyphs.clone());
        }
        if !self.clips.is_empty() {
            pass.set_scissor_rect(0, 0, self.target.0.max(1), self.target.1.max(1));
        }
    }

    /// A cell color for the shader: sRGB values, linearized for an sRGB target.
    fn color(&self, color: Color, default: [u8; 3]) -> [f32; 4] {
        let [r, g, b] = rgb(color).unwrap_or(default);
        let channel = |v: u8| {
            let v = f32::from(v) / 255.0;
            if self.srgb { if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } } else { v }
        };
        [channel(r), channel(g), channel(b), 1.0]
    }
}

/// For cells without a color of their own (`Reset`).
pub const DEFAULT_FG: [u8; 3] = [0xc5, 0xca, 0xd6];
pub const DEFAULT_BG: [u8; 3] = [0x11, 0x13, 0x1a];

/// RGB of a color, the defaults for `Reset` (as foreground).
#[must_use]
pub fn rgb_of(color: Color) -> [u8; 3] {
    rgb(color).unwrap_or(DEFAULT_FG)
}

/// RGB of a terminal color; `None` for the default (`Reset`).
fn rgb(color: Color) -> Option<[u8; 3]> {
    // Readable on a dark background (the colors of VS Code's dark terminal);
    // the VGA ones (blue 0000aa) are not.
    const ANSI: [[u8; 3]; 16] = [
        [0x00, 0x00, 0x00],
        [0xcd, 0x31, 0x31],
        [0x0d, 0xbc, 0x79],
        [0xe5, 0xe5, 0x10],
        [0x24, 0x72, 0xc8],
        [0xbc, 0x3f, 0xbc],
        [0x11, 0xa8, 0xcd],
        [0xe5, 0xe5, 0xe5],
        [0x66, 0x66, 0x66],
        [0xf1, 0x4c, 0x4c],
        [0x23, 0xd1, 0x8b],
        [0xf5, 0xf5, 0x43],
        [0x3b, 0x8e, 0xea],
        [0xd6, 0x70, 0xd6],
        [0x29, 0xb8, 0xdb],
        [0xff, 0xff, 0xff],
    ];
    Some(match color {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Black => ANSI[0],
        Color::Red => ANSI[1],
        Color::Green => ANSI[2],
        Color::Yellow => ANSI[3],
        Color::Blue => ANSI[4],
        Color::Magenta => ANSI[5],
        Color::Cyan => ANSI[6],
        Color::Gray => ANSI[7],
        Color::DarkGray => ANSI[8],
        Color::LightRed => ANSI[9],
        Color::LightGreen => ANSI[10],
        Color::LightYellow => ANSI[11],
        Color::LightBlue => ANSI[12],
        Color::LightMagenta => ANSI[13],
        Color::LightCyan => ANSI[14],
        Color::White => ANSI[15],
        Color::Indexed(i) => indexed(i),
    })
}

/// The xterm 256-color palette.
fn indexed(i: u8) -> [u8; 3] {
    match i {
        0..=15 => rgb(match i {
            0 => Color::Black,
            1 => Color::Red,
            2 => Color::Green,
            3 => Color::Yellow,
            4 => Color::Blue,
            5 => Color::Magenta,
            6 => Color::Cyan,
            7 => Color::Gray,
            8 => Color::DarkGray,
            9 => Color::LightRed,
            10 => Color::LightGreen,
            11 => Color::LightYellow,
            12 => Color::LightBlue,
            13 => Color::LightMagenta,
            14 => Color::LightCyan,
            _ => Color::White,
        })
        .unwrap_or_default(),
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [level(i / 36), level((i / 6) % 6), level(i % 6)]
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            [v, v, v]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_colors() {
        assert_eq!(rgb(Color::Reset), None);
        assert_eq!(rgb(Color::Rgb(1, 2, 3)), Some([1, 2, 3]));
        assert_eq!(indexed(196), [255, 0, 0]);
        assert_eq!(indexed(244), [128, 128, 128]);
        assert_eq!(indexed(9), [0xf1, 0x4c, 0x4c]);
    }
}
