//! nearmc's file search (Alt+F7): names by FAR masks, text in files in any
//! of the viewer's encodings, hex bytes or a regular expression, size and
//! date limits, `.gitignore`. Directories are walked in parallel and files
//! are searched on the same threads; results arrive while it runs.

pub mod content;
pub mod criteria;
mod walk;

pub use content::{Found, Matcher};
pub use criteria::{ContentQuery, Criteria, Encodings, parse_size, parse_time};
pub use walk::{Hit, Search};
