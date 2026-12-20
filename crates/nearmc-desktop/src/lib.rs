//! nearmc in its own window: the app's cell grid drawn with wgpu (glyph
//! atlas, instanced quads, box drawing at the cell size), input from winit.
//! The renderer is taken from uwterm and simplified.

pub mod atlas;
pub mod boxes;
pub mod console;
pub mod font;
pub mod gpu;
pub mod icon;
pub mod input;
pub mod install;
pub mod renderer;
pub mod smooth;
pub mod terminal;

pub use font::{CellMetrics, FontConfig};
pub use renderer::{Frame, GridRenderer, Slide};
pub use wgpu;
