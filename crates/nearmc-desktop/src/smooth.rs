//! Smooth scrolling: when a list on screen scrolls by a few rows, its
//! content slides there instead of jumping. The app keeps drawing whole
//! rows; this follows each list's first row and, while the picture lags
//! behind, draws the list as a [`Slide`] from rows it saw in earlier frames.

use std::collections::HashMap;
use std::time::Duration;

use nearmc_app::{Buffer, Rect};
use ratatui_core::buffer::Cell;

use crate::renderer::Slide;

/// How long the picture takes to catch up about two thirds of the way.
const LAG: Duration = Duration::from_millis(45);
/// Below this (in rows) the slide is over.
const DONE: f32 = 0.02;

/// A list on screen that scrolls as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub area: Rect,
    /// Changes when the list itself changes (another folder…): no sliding.
    pub key: u64,
    /// The index of the first row shown.
    pub top: usize,
    /// Whether a change of `top` should slide (not for new output in a
    /// terminal, which should simply be there).
    pub animate: bool,
}

struct Track {
    key: u64,
    area: Rect,
    top: usize,
    /// How many rows the picture is behind `top` (negative: ahead).
    lag: f32,
    /// Rows seen, by index.
    rows: HashMap<usize, Vec<Cell>>,
}

#[derive(Default)]
pub struct Smoother {
    tracks: Vec<Track>,
}

impl Smoother {
    /// Takes in a new frame (`buf` as drawn, `regions` in it) `elapsed`
    /// after the last one; returns what to draw sliding.
    pub fn update(&mut self, regions: &[Region], buf: &Buffer, elapsed: Duration) -> Vec<Slide> {
        let mut old = std::mem::take(&mut self.tracks);
        let decay = (-elapsed.as_secs_f32() / LAG.as_secs_f32()).exp();
        let mut slides = Vec::new();
        for region in regions {
            let height = region.area.height;
            let position = old.iter().position(|t| t.key == region.key && t.area == region.area);
            let mut track = match position {
                Some(i) => old.swap_remove(i),
                None => Track { key: region.key, area: region.area, top: region.top, lag: 0.0, rows: HashMap::new() },
            };
            track.lag *= decay;
            #[allow(clippy::cast_precision_loss, reason = "list positions are far below 2^24")]
            let moved = region.top as f32 - track.top as f32;
            if region.animate && moved.abs() <= f32::from(height) {
                track.lag = (track.lag + moved).clamp(-f32::from(height), f32::from(height));
            } else {
                // A jump, or output: no slide, and the rows seen before may
                // not be those rows any more.
                track.lag = 0.0;
                if region.top != track.top || !region.animate {
                    track.rows.clear();
                }
            }
            if track.lag.abs() < DONE {
                track.lag = 0.0;
            }
            track.top = region.top;
            for y in 0..height {
                let row = (0..region.area.width).map(|x| buf[(region.area.x + x, region.area.y + y)].clone()).collect();
                track.rows.insert(region.top + usize::from(y), row);
            }
            // Keep what may still slide into view.
            let reach = usize::from(height) * 2;
            let (low, high) = (region.top.saturating_sub(reach), region.top + usize::from(height) + reach);
            track.rows.retain(|index, _| (low..high).contains(index));
            if track.lag != 0.0 {
                slides.push(slide(&track, buf));
            }
            self.tracks.push(track);
        }
        slides
    }

    /// Something still slides: draw again soon.
    #[must_use]
    pub fn moving(&self) -> bool {
        self.tracks.iter().any(|t| t.lag != 0.0)
    }
}

/// The region as it looks `lag` rows behind its top.
fn slide(track: &Track, buf: &Buffer) -> Slide {
    #[allow(clippy::cast_precision_loss, reason = "list positions are far below 2^24")]
    let shown = track.top as f32 - track.lag;
    let first = shown.floor();
    let offset = shown - first;
    #[allow(clippy::cast_possible_truncation, reason = "list positions")]
    let first = first as i64;
    let rows = (0..=i64::from(track.area.height))
        .map(|r| usize::try_from(first + r).ok().and_then(|index| track.rows.get(&index).cloned()))
        .collect();
    // Empty rows get the list's own background (the bottom row's).
    let blank = buf[(track.area.x, track.area.y + track.area.height.saturating_sub(1))].bg;
    Slide { area: track.area, rows, offset, blank }
}

#[cfg(test)]
mod tests {
    use ratatui_core::style::Color;

    use super::*;

    /// A buffer whose list rows say which entry they show.
    fn list(top: usize) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 6));
        for y in 0..4u16 {
            buf[(0, y + 1)].set_symbol(&(top + usize::from(y)).to_string());
            buf[(0, y + 1)].set_bg(Color::Blue);
        }
        buf
    }

    fn region(top: usize) -> Region {
        Region { area: Rect::new(0, 1, 4, 4), key: 7, top, animate: true }
    }

    fn labels(slide: &Slide) -> Vec<String> {
        slide.rows.iter().map(|r| r.as_ref().map_or("-".into(), |cells| cells[0].symbol().to_string())).collect()
    }

    #[test]
    fn a_scroll_slides_and_settles() {
        let mut smooth = Smoother::default();
        assert_eq!(smooth.update(&[region(10)], &list(10), Duration::ZERO).len(), 0);
        // Two rows down: the picture starts where it was, rows 10 and 11
        // come from the earlier frame.
        let slides = smooth.update(&[region(12)], &list(12), Duration::ZERO);
        assert_eq!(slides.len(), 1);
        assert_eq!(labels(&slides[0]), ["10", "11", "12", "13", "14"]);
        assert!(slides[0].offset.abs() < 1e-6);
        assert!(smooth.moving());
        // Half way: one row behind, a fraction on.
        let slides = smooth.update(&[region(12)], &list(12), LAG.mul_f32(0.7));
        let behind = 12.0 - (labels(&slides[0])[0].parse::<f32>().unwrap() + slides[0].offset);
        assert!(behind > 0.5 && behind < 1.5, "{behind}");
        // Later it is there.
        assert_eq!(smooth.update(&[region(12)], &list(12), Duration::from_secs(1)).len(), 0);
        assert!(!smooth.moving());
    }

    #[test]
    fn jumps_and_other_lists_do_not_slide() {
        let mut smooth = Smoother::default();
        smooth.update(&[region(0)], &list(0), Duration::ZERO);
        assert_eq!(smooth.update(&[region(50)], &list(50), Duration::ZERO).len(), 0, "farther than a screen");
        let other = Region { key: 8, ..region(52) };
        assert_eq!(smooth.update(&[other], &list(52), Duration::ZERO).len(), 0, "another folder");
        let output = Region { animate: false, ..other };
        assert_eq!(smooth.update(&[Region { top: 53, ..output }], &list(53), Duration::ZERO).len(), 0);
        // Up from a row never seen: an empty row slides in.
        let mut smooth = Smoother::default();
        smooth.update(&[region(5)], &list(5), Duration::ZERO);
        let slides = smooth.update(&[region(4)], &list(4), Duration::ZERO);
        assert_eq!(labels(&slides[0]), ["5", "6", "7", "8", "-"]);
        assert_eq!(slides[0].blank, Color::Blue);
    }
}
