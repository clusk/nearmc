//! Box drawing and block characters drawn at the exact cell size instead of
//! taken from the font: lines meet across cells without gaps or overlaps,
//! whatever the font and the line height.

use crate::font::RasterGlyph;

/// Weight of a line going from the cell's center to one of its edges.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Line {
    None,
    Light,
    Heavy,
    Double,
}

use Line::{Double as D, Heavy as H, Light as L, None as N};

/// Lines towards up, right, down, left.
fn lines(c: char) -> Option<[Line; 4]> {
    Some(match c {
        '─' => [N, L, N, L],
        '━' => [N, H, N, H],
        '│' => [L, N, L, N],
        '┃' => [H, N, H, N],
        '┌' => [N, L, L, N],
        '┐' => [N, N, L, L],
        '└' => [L, L, N, N],
        '┘' => [L, N, N, L],
        '├' => [L, L, L, N],
        '┤' => [L, N, L, L],
        '┬' => [N, L, L, L],
        '┴' => [L, L, N, L],
        '┼' => [L, L, L, L],
        '┏' => [N, H, H, N],
        '┓' => [N, N, H, H],
        '┗' => [H, H, N, N],
        '┛' => [H, N, N, H],
        '┠' => [H, L, H, N],
        '┨' => [H, N, H, L],
        '┯' => [N, H, L, H],
        '┷' => [L, H, N, H],
        '═' => [N, D, N, D],
        '║' => [D, N, D, N],
        '╔' => [N, D, D, N],
        '╗' => [N, N, D, D],
        '╚' => [D, D, N, N],
        '╝' => [D, N, N, D],
        '╟' => [D, L, D, N],
        '╢' => [D, N, D, L],
        '╤' => [N, D, L, D],
        '╧' => [L, D, N, D],
        '╠' => [D, D, D, N],
        '╣' => [D, N, D, D],
        _ => return None,
    })
}

/// Rounded corners: which two edges the arc joins (right+down for `╭`).
fn arc(c: char) -> Option<(bool, bool)> {
    // (goes right, goes down)
    Some(match c {
        '╭' => (true, true),
        '╮' => (false, true),
        '╰' => (true, false),
        '╯' => (false, false),
        _ => return None,
    })
}

/// Blocks as fractions of the cell: (x0, y0, x1, y1) in eighths.
fn block(c: char) -> Option<(u32, u32, u32, u32)> {
    Some(match c {
        '█' => (0, 0, 8, 8),
        '▀' => (0, 0, 8, 4),
        '▄' => (0, 4, 8, 8),
        '▌' => (0, 0, 4, 8),
        '▐' => (4, 0, 8, 8),
        '▁' => (0, 7, 8, 8),
        '▂' => (0, 6, 8, 8),
        '▔' => (0, 0, 8, 1),
        '▏' => (0, 0, 1, 8),
        '▎' => (0, 0, 2, 8),
        '▕' => (7, 0, 8, 8),
        _ => return None,
    })
}

/// Whether this character is drawn here rather than by the font.
#[must_use]
pub fn is_drawn(c: char) -> bool {
    lines(c).is_some() || arc(c).is_some() || block(c).is_some()
}

/// A coverage mask of one cell.
struct Mask {
    width: u32,
    height: u32,
    alpha: Vec<f32>,
}

impl Mask {
    fn new(width: u32, height: u32) -> Self {
        Self { width, height, alpha: vec![0.0; (width * height) as usize] }
    }

    /// Fills whole pixels `x0..x1`, `y0..y1` (clamped).
    fn fill(&mut self, x0: i64, y0: i64, x1: i64, y1: i64) {
        let clamp = |v: i64, max: u32| u32::try_from(v.max(0)).unwrap_or(0).min(max);
        let (x0, x1) = (clamp(x0, self.width), clamp(x1, self.width));
        let (y0, y1) = (clamp(y0, self.height), clamp(y1, self.height));
        for y in y0..y1 {
            for x in x0..x1 {
                self.alpha[(y * self.width + x) as usize] = 1.0;
            }
        }
    }

    fn into_glyph(self, baseline: f32) -> RasterGlyph {
        let rgba = self
            .alpha
            .iter()
            .flat_map(|a| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0..=255")]
                let a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                [255, 255, 255, a]
            })
            .collect();
        #[allow(clippy::cast_possible_truncation, reason = "a cell's baseline")]
        let top = baseline.round() as i32;
        RasterGlyph { left: 0, top, width: self.width, height: self.height, color: false, rgba }
    }
}

/// Draws `c` into a `width` × `height` cell; `baseline` places it so that
/// it covers the cell exactly. `None` for characters this module does not
/// draw.
#[must_use]
pub fn draw(c: char, width: u32, height: u32, baseline: f32) -> Option<RasterGlyph> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut mask = Mask::new(width, height);
    let (w, h) = (i64::from(width), i64::from(height));
    // Thin lines: about an eighth of the cell width, at least one pixel.
    let t = (w / 8).max(1);
    // Centers, so that lines of neighboring cells meet exactly.
    let (cx, cy) = ((w - t) / 2, (h - t) / 2);
    if let Some((x0, y0, x1, y1)) = block(c) {
        let (x0, y0, x1, y1) = (i64::from(x0), i64::from(y0), i64::from(x1), i64::from(y1));
        mask.fill(x0 * w / 8, y0 * h / 8, x1 * w / 8, y1 * h / 8);
    } else if let Some([up, right, down, left]) = lines(c) {
        // Each line runs from the center to the edge; heavy is twice as
        // thick, double is two thin lines a thin line apart.
        let vertical = |mask: &mut Mask, line: Line, y0: i64, y1: i64| match line {
            Line::None => {}
            Line::Light => mask.fill(cx, y0, cx + t, y1),
            Line::Heavy => mask.fill(cx - t / 2, y0, cx + t + (t + 1) / 2, y1),
            Line::Double => {
                mask.fill(cx - t, y0, cx, y1);
                mask.fill(cx + t, y0, cx + 2 * t, y1);
            }
        };
        let horizontal = |mask: &mut Mask, line: Line, x0: i64, x1: i64| match line {
            Line::None => {}
            Line::Light => mask.fill(x0, cy, x1, cy + t),
            Line::Heavy => mask.fill(x0, cy - t / 2, x1, cy + t + (t + 1) / 2),
            Line::Double => {
                mask.fill(x0, cy - t, x1, cy);
                mask.fill(x0, cy + t, x1, cy + 2 * t);
            }
        };
        // Lines reach a little past the center so corners close.
        let reach = 2 * t;
        vertical(&mut mask, up, 0, cy + reach);
        vertical(&mut mask, down, cy - t, h);
        horizontal(&mut mask, left, 0, cx + reach);
        horizontal(&mut mask, right, cx - t, w);
        double_corner(&mut mask, [up, right, down, left], (cx, cy, t));
    } else if let Some((goes_right, goes_down)) = arc(c) {
        draw_arc(&mut mask, goes_right, goes_down, (cx, cy, t));
    } else {
        return None;
    }
    Some(mask.into_glyph(baseline))
}

/// Double corners (`╔`): the inner and outer lines must not cross.
fn double_corner(mask: &mut Mask, [up, right, down, left]: [Line; 4], (cx, cy, t): (i64, i64, i64)) {
    let doubles = [up, right, down, left].iter().filter(|l| **l == Line::Double).count();
    if doubles != 2 || [up, right, down, left].contains(&Line::Light) {
        return;
    }
    // Redraw cleanly: clear the center area, then the two L-shapes.
    let (w, h) = (i64::from(mask.width), i64::from(mask.height));
    for y in 0..h {
        for x in 0..w {
            mask.alpha[usize::try_from(y * w + x).unwrap_or(0)] = 0.0;
        }
    }
    let (sx, ex) = if right == Line::Double { (1, w) } else { (-1, 0) };
    let (sy, ey) = if down == Line::Double { (1, h) } else { (-1, 0) };
    // Outer line: further from the corner's inside.
    let outer = (cx - sx * t, cy - sy * t);
    let inner = (cx + sx * t, cy + sy * t);
    for (x, y) in [outer, inner] {
        let (x0, x1) = if sx > 0 { (x, ex) } else { (ex, x + t) };
        mask.fill(x0, y, x1, y + t);
        let (y0, y1) = if sy > 0 { (y, ey) } else { (ey, y + t) };
        mask.fill(x, y0, x + t, y1);
    }
}

/// A quarter circle from the center of one edge to the center of another,
/// anti-aliased.
fn draw_arc(mask: &mut Mask, goes_right: bool, goes_down: bool, (cx, cy, t): (i64, i64, i64)) {
    let (w, h) = (i64::from(mask.width), i64::from(mask.height));
    #[allow(clippy::cast_precision_loss, reason = "cell sizes are small")]
    let (lx, ly, tf) = ((cx as f32) + (t as f32) / 2.0, (cy as f32) + (t as f32) / 2.0, t as f32);
    // The arc's center is the cell corner the lines go towards, moved so the
    // ends meet the straight lines of the neighbors.
    #[allow(clippy::cast_precision_loss, reason = "cell sizes are small")]
    let (ox, oy) = (if goes_right { w as f32 } else { 0.0 }, if goes_down { h as f32 } else { 0.0 });
    let (rx, ry) = ((ox - lx).abs(), (oy - ly).abs());
    for y in 0..h {
        for x in 0..w {
            // Four samples per pixel for smooth edges.
            let mut cover = 0.0;
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                #[allow(clippy::cast_precision_loss, reason = "cell sizes are small")]
                let (px, py) = (x as f32 + sx, y as f32 + sy);
                // Only the quarter between the two line ends.
                let inside = if goes_right { px >= lx - tf / 2.0 } else { px <= lx + tf / 2.0 }
                    && if goes_down { py >= ly - tf / 2.0 } else { py <= ly + tf / 2.0 };
                if !inside {
                    continue;
                }
                // Distance from an ellipse through the line centers.
                let (dx, dy) = ((px - ox) / rx.max(1.0), (py - oy) / ry.max(1.0));
                let d = (dx * dx + dy * dy).sqrt();
                let radius = rx.min(ry).max(1.0);
                if ((d - 1.0) * radius).abs() <= tf / 2.0 {
                    cover += 0.25;
                }
            }
            let i = usize::try_from(y * w + x).unwrap_or(0);
            mask.alpha[i] = mask.alpha[i].max(cover);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(glyph: &RasterGlyph, x: u32, y: u32) -> u8 {
        glyph.rgba[((y * glyph.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn lines_meet_at_the_cell_edges() {
        let (w, h) = (9, 20);
        let horizontal = draw('─', w, h, 15.0).unwrap();
        let vertical = draw('│', w, h, 15.0).unwrap();
        let corner = draw('┌', w, h, 15.0).unwrap();
        // The horizontal line touches both edges at the same rows.
        let rows: Vec<u32> = (0..h).filter(|y| alpha(&horizontal, 0, *y) == 255).collect();
        assert_ne!(rows, [] as [u32; 0]);
        assert!(rows.iter().all(|y| alpha(&horizontal, w - 1, *y) == 255));
        // The corner continues it to the right edge and down.
        assert!(rows.iter().all(|y| alpha(&corner, w - 1, *y) == 255));
        let cols: Vec<u32> = (0..w).filter(|x| alpha(&vertical, *x, 0) == 255).collect();
        assert!(cols.iter().all(|x| alpha(&corner, *x, h - 1) == 255));
        assert!(cols.iter().all(|x| alpha(&corner, *x, 0) == 0), "nothing above the corner");
        assert_eq!(horizontal.top, 15);
    }

    #[test]
    fn blocks_and_arcs() {
        let full = draw('█', 8, 16, 12.0).unwrap();
        assert!(full.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        let half = draw('▌', 8, 16, 12.0).unwrap();
        assert_eq!((alpha(&half, 3, 8), alpha(&half, 4, 8)), (255, 0));
        let round = draw('╭', 9, 20, 15.0).unwrap();
        let vertical = draw('│', 9, 20, 15.0).unwrap();
        // The arc ends where the straight lines of the neighbors are.
        let col = (0..9).find(|x| alpha(&vertical, *x, 0) == 255).unwrap();
        assert!(alpha(&round, col, 19) > 100, "reaches the bottom edge on the line");
        assert_eq!(alpha(&round, 0, 0), 0);
        assert!(draw('a', 9, 20, 15.0).is_none());
        assert!(is_drawn('╔') && is_drawn('▁') && !is_drawn('x'));
    }
}
