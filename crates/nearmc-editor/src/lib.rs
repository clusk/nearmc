//! nearmc's internal editor (F4): text on a rope with undo and redo,
//! stream and column blocks, search and replace, encodings and line
//! endings, with keys as in FAR's editor.
//!
//! Inside the editor every line ends with LF; the file's own line ending
//! comes back when saving.

pub mod doc;
pub mod editor;
pub mod render;
pub mod search;

pub use doc::{Eol, Format};
pub use editor::{Editor, Options};
pub use search::Query;
