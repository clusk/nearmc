//! nearmc application logic, independent of the frontend: panels, command
//! line, dialogs, quick search and background file operations.

mod app;
pub mod config;
mod help;
pub mod keys;

pub use app::{App, Options, Outcome, Request, Waker};
pub use config::Config;
pub use keys::{Key, KeyCode, Mods, Mouse, MouseKind};
pub use nearmc_ui::{Buffer, Rect};
