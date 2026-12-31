// SPDX-License-Identifier: BSD-3-Clause

mod cortex;
mod debugger;
pub(crate) mod dfp_packs;
mod gdb;
mod gdb_backend;
mod help;
mod hpm;
mod hpm_xpi;
pub(crate) mod inspector;
mod inspector_backend;
pub(crate) mod live_view_setup;
mod mcp;
mod mission_approval;
mod mission_control;
mod mission_events;
mod mission_view;
mod mission_widgets;
mod probe_maintenance;
mod programmer;
mod programmer_actions;
mod programmer_advanced;
pub(crate) mod programmer_inspect;
pub(crate) mod programmer_map;
mod programmer_pack;
mod settings;
pub(crate) mod target_actions;
pub(crate) mod zynq;
