//! nearmc widgets. Everything draws into a ratatui [`Buffer`], so the same
//! code serves the terminal frontend now and a GPU frontend later.
//!
//! Frames are described by meaning (panel border, column separator,
//! divider, dialog frame); the [`theme`] decides which characters and
//! colors draw them.

pub mod dialog;
pub mod draw;
pub mod field;
pub mod form;
pub mod panel;
pub mod theme;

pub use ratatui_core::buffer::Buffer;
pub use ratatui_core::layout::Rect;

pub use field::TextField;
pub use form::{Check, Form};
pub use theme::{Highlight, IconSet, LineStyle, PaletteKind, Theme};
