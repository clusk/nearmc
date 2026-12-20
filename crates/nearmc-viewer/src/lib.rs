//! nearmc's internal viewer (F3) and the quick view panel: text and hex,
//! wrapping, encodings with a guess of the right one, search, go to a
//! position, files of any size and following a growing file.
//!
//! The file is read in cached chunks around the screen, never whole.

pub mod encoding;
pub mod render;
pub mod search;
mod source;
mod tables;
pub mod view;

pub use encoding::Encoding;
pub use search::{Needle, Outcome, Query};
pub use view::{Mode, Viewer, parse_position};
