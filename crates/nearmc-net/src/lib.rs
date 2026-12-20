//! SSH and SFTP for nearmc, in pure Rust (russh with ring).
//!
//! * [`session::Settings`] reads `~/.ssh/config` and plans how to reach a
//!   host, `ProxyJump` chains included.
//! * [`session::connect`] logs in: agent, key files, password; host keys are
//!   checked against `~/.ssh/known_hosts` ([`known_hosts`]).
//! * [`remote`] keeps connections open by name and offers blocking SFTP
//!   calls for the worker threads of the file operations.

pub mod error;
pub mod keys;
pub mod known_hosts;
pub mod remote;
pub mod session;
pub mod ssh_config;
#[cfg(feature = "test-server")]
#[doc(hidden)]
pub mod testing;

pub use error::{NetError, Result};
pub use remote::{Kind, Remote, RemoteEntry, RemoteFile};
pub use session::{Plan, Prompter, Settings, Target};
