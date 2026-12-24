// SPDX-License-Identifier: BSD-3-Clause

//! GDB Remote Serial Protocol server for USB and TCP probes.
//!
//! The standalone executable and Desktop use the same server. A GDB client
//! connects to the RSP listener. The runtime opens the selected probe when
//! the client attaches, either directly or through the local `probexd`.
//! The server never starts a daemon. The probe URI and RSP listener address
//! are independent.
//!
//! The server renders the target's register description as `target.xml` and
//! tracks the breakpoint kinds GDB requested for stop replies. It collects
//! `vFlashErase` and `vFlashWrite` packets until `vFlashDone` before submitting
//! the programming operation. The runtime owns the probe session and
//! coordinates leases across daemon clients.

pub use probex_targets as boards;
pub mod commands;
pub mod errors;
pub mod flash;
pub mod monitor;
pub mod points;
pub mod registers;
pub mod script;
pub mod server;
pub mod session;
pub mod stopmap;
pub mod wire;

pub mod script_host;

/// Backwards-compatible path for downstream callers that used the old module name.
pub mod script_lang {
    pub use probex_script::lang::*;
}
pub use rsp;

#[cfg(feature = "cortex-m")]
pub use probex_cortex as cortex;
#[cfg(feature = "cortex-m")]
pub mod cortex_gdb;
