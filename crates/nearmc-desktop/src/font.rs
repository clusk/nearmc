//! Font discovery, cell metrics and glyph rasterization (cosmic-text + swash).
//! Taken from uwterm's renderer.
//!
//! Loading system fonts is expensive, so one process-wide store is shared by
//! metric queries (the UI computing grid sizes) and the atlas.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight};

/// Monospace families tried in order when the configured one is missing.
const FALLBACK_FAMILIES: [&str; 9] = [
    "Cascadia Mono",
    "Cascadia Code",
    "Consolas",
    "SF Mono",
    "Menlo",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Courier New",
];

#[derive(Clone, Debug, PartialEq)]
pub struct FontConfig {
    pub family: String,
    /// Logical pixels; multiplied by the display scale factor.
    pub size: f32,
    /// Line height as a multiple of `size`.
    pub line_height: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self { family: "Cascadia Mono".into(), size: 14.0, line_height: 1.25 }
    }
}

/// Size of one terminal cell in physical pixels (whole pixels, so the grid
/// stays crisp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    /// Distance from the top of the cell to the text baseline.
    pub baseline: f32,
    /// Font size in physical pixels.
    pub font_px: f32,
}

/// A rasterized glyph, RGBA8. Mask glyphs are white with coverage in alpha.
pub struct RasterGlyph {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// Color bitmap (emoji) rather than a coverage mask.
    pub color: bool,
    pub rgba: Vec<u8>,
}

struct FontStore {
    system: FontSystem,
    swash: SwashCache,
}

static STORE: LazyLock<Mutex<FontStore>> =
    LazyLock::new(|| Mutex::new(FontStore { system: FontSystem::new(), swash: SwashCache::new() }));

fn store() -> MutexGuard<'static, FontStore> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The installed monospace families, sorted, for the font menu.
#[must_use]
pub fn monospace_families() -> Vec<String> {
    let store = store();
    let mut families: Vec<String> = store
        .system
        .db()
        .faces()
        .filter(|face| face.monospaced)
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect();
    families.sort_by_key(|name| name.to_lowercase());
    families.dedup();
    families
}

/// Picks the configured family if installed, otherwise the first available
/// fallback, otherwise the generic monospace family.
#[must_use]
pub fn resolve_family(requested: &str) -> Option<String> {
    let store = store();
    let installed = |name: &str| {
        store.system.db().faces().any(|face| face.families.iter().any(|(family, _)| family.eq_ignore_ascii_case(name)))
    };
    std::iter::once(requested).chain(FALLBACK_FAMILIES).find(|name| installed(name)).map(str::to_owned)
}

fn attrs(family: Option<&str>, bold: bool, italic: bool) -> Attrs<'_> {
    Attrs::new()
        .family(family.map_or(Family::Monospace, Family::Name))
        .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
        .style(if italic { Style::Italic } else { Style::Normal })
}

fn shaped(
    system: &mut FontSystem,
    text: &str,
    family: Option<&str>,
    bold: bool,
    italic: bool,
    font_px: f32,
    line_px: f32,
) -> Buffer {
    let mut buffer = Buffer::new(system, Metrics::new(font_px, line_px));
    buffer.set_text(system, text, &attrs(family, bold, italic), Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);
    buffer
}

/// Whether the first shaped glyph comes from `family` (always true for the
/// generic monospace family, which has no name to compare).
fn shaped_in_family(system: &FontSystem, buffer: &Buffer, family: Option<&str>) -> bool {
    let Some(name) = family else { return true };
    let Some(glyph) = buffer.layout_runs().next().and_then(|run| run.glyphs.first()) else { return true };
    system.db().face(glyph.font_id).is_some_and(|face| face.families.iter().any(|(f, _)| f.eq_ignore_ascii_case(name)))
}

/// Cell metrics for `config` at display `scale`.
#[must_use]
pub fn measure(config: &FontConfig, family: Option<&str>, scale: f32) -> CellMetrics {
    let font_px = (config.size * scale).max(1.0).round();
    let height = (font_px * config.line_height).round().max(1.0);
    let mut store = store();
    let buffer = shaped(&mut store.system, "M", family, false, false, font_px, height);
    let (mut width, mut baseline) = (font_px * 0.6, font_px);
    if let Some(run) = buffer.layout_runs().next() {
        baseline = run.line_y;
        if let Some(glyph) = run.glyphs.first() {
            width = glyph.w;
        }
    }
    CellMetrics { width: width.round().max(1.0), height, baseline: baseline.round(), font_px }
}

/// Rasterizes the first glyph `ch` shapes to (with font fallback for CJK,
/// symbols and emoji). `None` for characters without visible pixels.
#[must_use]
pub fn rasterize(
    ch: char,
    family: Option<&str>,
    bold: bool,
    italic: bool,
    font_px: f32,
    line_px: f32,
) -> Option<RasterGlyph> {
    let mut store = store();
    let FontStore { system, swash } = &mut *store;
    let mut utf8 = [0u8; 4];
    let text = ch.encode_utf8(&mut utf8);
    let mut buffer = shaped(system, text, family, bold, italic, font_px, line_px);
    // A family without a bold/italic face (Windows 11 ships Cascadia Mono as
    // one variable font with a single Regular face) makes the matcher fall
    // back to a proportional font such as Segoe UI Bold, which overflows or
    // leaves gaps in the monospace cells. Use the family's regular face then.
    if (bold || italic) && !shaped_in_family(system, &buffer, family) {
        let regular = shaped(system, text, family, false, false, font_px, line_px);
        if shaped_in_family(system, &regular, family) {
            buffer = regular;
        }
    }
    let glyph = buffer.layout_runs().next()?.glyphs.first()?.physical((0.0, 0.0), 1.0);
    let image = swash.get_image_uncached(system, glyph.cache_key)?;
    let (width, height) = (image.placement.width, image.placement.height);
    if width == 0 || height == 0 {
        return None;
    }
    let (color, rgba) = match image.content {
        SwashContent::Mask => (false, image.data.iter().flat_map(|&a| [255, 255, 255, a]).collect()),
        SwashContent::SubpixelMask => (
            false,
            image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|px| {
                    let coverage =
                        u8::try_from((u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])) / 3).unwrap_or(255);
                    [255, 255, 255, coverage]
                })
                .collect(),
        ),
        SwashContent::Color => (true, image.data),
    };
    Some(RasterGlyph { left: image.placement.left, top: image.placement.top, width, height, color, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_are_whole_pixels_and_scale() {
        let config = FontConfig::default();
        let family = resolve_family(&config.family);
        let one = measure(&config, family.as_deref(), 1.0);
        let two = measure(&config, family.as_deref(), 2.0);
        assert_eq!(one.width.fract(), 0.0);
        assert!(one.width >= 5.0 && one.height >= 14.0, "{one:?}");
        assert!(one.baseline > 0.0 && one.baseline < one.height);
        assert!((two.width - one.width * 2.0).abs() <= 2.0, "{one:?} {two:?}");
    }

    #[test]
    fn rasterizes_letters_but_not_spaces() {
        let family = resolve_family("Cascadia Mono");
        let glyph = rasterize('W', family.as_deref(), false, false, 16.0, 20.0).unwrap();
        assert!(!glyph.color);
        assert_eq!(glyph.rgba.len(), (glyph.width * glyph.height * 4) as usize);
        assert!(glyph.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 128));
        assert!(rasterize(' ', family.as_deref(), false, false, 16.0, 20.0).is_none());
    }

    #[test]
    fn bold_and_italic_stay_within_the_cell() {
        let config = FontConfig { size: 16.0, ..FontConfig::default() };
        let family = resolve_family(&config.family);
        let cell = measure(&config, family.as_deref(), 1.0);
        for (bold, italic) in [(true, false), (false, true), (true, true)] {
            let glyph = rasterize('M', family.as_deref(), bold, italic, cell.font_px, cell.height).unwrap();
            assert!(
                f64::from(glyph.width) <= f64::from(cell.width) + 2.0,
                "bold={bold} italic={italic}: {} px glyph in {} px cell",
                glyph.width,
                cell.width
            );
        }
    }

    #[test]
    fn monospace_families_are_listed_once() {
        let families = monospace_families();
        let mut seen = families.clone();
        seen.dedup();
        assert_eq!(seen, families);
        // Whatever the system has: the fallback found is one of them.
        if let Some(found) = resolve_family("no such family")
            && !families.is_empty()
        {
            assert!(families.iter().any(|f| f.eq_ignore_ascii_case(&found)), "{found} not in {families:?}");
        }
    }

    #[test]
    fn unknown_family_falls_back() {
        assert!(resolve_family("Definitely Not A Font").is_some());
    }
}
