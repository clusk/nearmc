//! nearmc core: the file model, sorting, wildcard masks, panel state and
//! quick search. Pure logic: no UI and no file system access, so everything
//! here is unit-testable.

pub mod entry;
pub mod format;
pub mod glob;
pub mod panel;
pub mod sort;

pub use entry::{Entry, EntryKind};
pub use panel::{Panel, ViewMode};
pub use sort::{SortKey, SortMode};
