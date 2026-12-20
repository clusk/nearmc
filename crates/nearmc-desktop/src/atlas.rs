//! GPU glyph cache: rasterized glyphs packed into one RGBA texture.
//! Taken from uwterm's renderer; box drawing has keys of its own.

use std::collections::HashMap;

use etagere::{AtlasAllocator, size2};

use crate::font::RasterGlyph;

/// Identifies one rasterization of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    /// Drawn by [`crate::boxes`] at the cell size, not taken from the font.
    pub drawn: bool,
    pub bold: bool,
    pub italic: bool,
    /// `f32::to_bits` of the physical font size.
    pub size_bits: u32,
}

/// Where a glyph lives in the atlas and how to place it relative to the
/// cell's baseline origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasGlyph {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub left: f32,
    pub top: f32,
    pub color: bool,
}

pub struct GlyphAtlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    allocator: AtlasAllocator,
    /// `None` caches "this character has no pixels" (spaces, controls).
    glyphs: HashMap<GlyphKey, Option<AtlasGlyph>>,
    size: u32,
    /// Bumped whenever the atlas is cleared; panes rebuild their instances.
    generation: u64,
}

const PADDING: u32 = 1;

impl GlyphAtlas {
    #[must_use]
    pub fn new(device: &wgpu::Device, size: u32, srgb: bool) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nearmc glyph atlas"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Color glyphs carry sRGB-encoded color; coverage lives in alpha,
            // which is linear in both formats.
            format: if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let extent = i32::try_from(size).unwrap_or(i32::MAX);
        Self {
            texture,
            view,
            allocator: AtlasAllocator::new(size2(extent, extent)),
            glyphs: HashMap::new(),
            size,
            generation: 0,
        }
    }

    #[must_use]
    pub const fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// Drops every cached glyph (font change, or the atlas filled up).
    pub fn clear(&mut self) {
        self.allocator.clear();
        self.glyphs.clear();
        self.generation += 1;
    }

    /// Looks a glyph up, rasterizing and uploading it on first use.
    pub fn get(
        &mut self,
        queue: &wgpu::Queue,
        key: GlyphKey,
        rasterize: impl FnOnce() -> Option<RasterGlyph>,
    ) -> Option<AtlasGlyph> {
        if let Some(cached) = self.glyphs.get(&key) {
            return *cached;
        }
        let entry = rasterize().and_then(|raster| self.insert(queue, &raster));
        self.glyphs.insert(key, entry);
        entry
    }

    fn insert(&mut self, queue: &wgpu::Queue, raster: &RasterGlyph) -> Option<AtlasGlyph> {
        if raster.width + PADDING > self.size || raster.height + PADDING > self.size {
            return None;
        }
        let request = size2(i32::try_from(raster.width + PADDING).ok()?, i32::try_from(raster.height + PADDING).ok()?);
        // Full: start over. Callers notice via `generation`.
        let allocation = self.allocator.allocate(request).or_else(|| {
            self.clear();
            self.allocator.allocate(request)
        })?;
        let (x, y) = (u32::try_from(allocation.rectangle.min.x).ok()?, u32::try_from(allocation.rectangle.min.y).ok()?);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &raster.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(raster.width * 4),
                rows_per_image: Some(raster.height),
            },
            wgpu::Extent3d { width: raster.width, height: raster.height, depth_or_array_layers: 1 },
        );
        #[allow(clippy::cast_precision_loss, reason = "atlas coordinates are far below 2^24")]
        Some(AtlasGlyph {
            x: x as f32,
            y: y as f32,
            width: raster.width as f32,
            height: raster.height as f32,
            left: raster.left as f32,
            top: raster.top as f32,
            color: raster.color,
        })
    }
}
