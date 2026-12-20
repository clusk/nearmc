//! nearmc application logic, independent of the frontend: panels, command
//! line, dialogs, quick search and background file operations.

mod app;
pub mod config;
mod help;
pub mod keymap;
pub mod keys;
pub mod state;

pub use app::{App, Options, Outcome, Request, ScrollRegion, Waker};
pub use config::Config;
pub use keys::{Key, KeyCode, Mods, Mouse, MouseKind};
pub use nearmc_ui::{Buffer, Rect};
pub use state::State;
