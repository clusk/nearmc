//! nearmc core: the file model, sorting, wildcard masks, panel state and
//! quick search. Pure logic: no UI and no file system access, so everything
//! here is unit-testable.

pub mod entry;
pub mod format;
pub mod glob;
pub mod i18n;
pub mod panel;
pub mod sort;
pub mod view;

pub use entry::{Entry, EntryKind};
pub use glob::MaskSet;
pub use i18n::{Language, LanguageSetting};
pub use panel::{Panel, PluginColumn};
pub use sort::{SortKey, SortMode};
pub use view::{Column, ColumnSpec, PluginCode, ViewSpec};
