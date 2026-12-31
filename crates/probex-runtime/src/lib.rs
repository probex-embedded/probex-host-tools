// SPDX-License-Identifier: BSD-3-Clause

//! ProbeX session engine and typed clients for USB and TCP probes, accessed
//! directly or through the local daemon.
//!
//! Use [RuntimeClient::open_target] for memory and register access. Scripted
//! Cortex operations, RISC-V flash loaders and queued peripherals use dedicated
//! handles so the runtime owns the probe connection or daemon lease throughout.

pub mod daemon;
mod debug;
mod engine;
mod errors;
mod events;
mod gpio_control;
mod jtag_attach;
pub mod jtag_chain;
pub use jtag_attach::JtagAction;
pub mod ipc;
mod probe_identity;
mod rtt;
mod runtime;
mod runtime_ext;
mod target;
pub mod watch;

pub use debug::{
    is_watchpoint, ArmStopContext, CoreControl, CoreControlCapabilities, CoreControlResult,
    CoreObservation, DebugError, DebugPoint, DebugPointResult, DebugTarget, PointEntry,
    PointHandle, RiscvContextKind, RiscvStopContext, StopGuard,
};
pub use engine::{
    CommittedFlashTransaction, ControlHolder, FlashTransactionManager, FlashUploadReceipt,
    LeaseGrant, Operation, ProbeSession, ProbeState, SessionEngine, SessionMode,
    DEFAULT_MAX_FLASH_IMAGE_BYTES, MAX_FLASH_CHUNK_BYTES,
};
pub use errors::SessionError;
pub use events::{EventHub, EventStream};
pub use gpio_control::{
    GpioAction, GpioBias, GpioChipSelect, GpioEdge, GpioLeaseConfig, GpioLeaseReceipt,
    GpioMeasurement, GpioPinMode, GpioReleaseReceipt, GpioRunRequest, GpioSpiConfig,
    GpioStepRequest,
};
pub use probe_identity::{
    describe_probe, probe_keys, select_probe_index, ESP32C6_BOARD_NAME, PROBEX_WIFI_PRODUCT,
};
pub use probex_core::{Ag32CodeFlash, RiscvCodeFlash, WchCodeFlash};
pub use rtt::{
    CoreKey, RttBridge, RttReadResult, RttReadStatus, RttRing, RttRingKey, RttRingStatus,
};
pub use runtime::{kind_byte_of, transport_from_kind, RuntimeClient};
pub use runtime_ext::device::swo::{SwoDiscovery, SwoPreview};
pub use runtime_ext::device::{JtagPort, PeripheralPort, RiscvFlashSession, SpiPort};
pub use runtime_ext::{
    Apv2DebugReply, Apv2DebugRequest, ArmJtagOpened, ArmSwdOpened, DapBatchReport, ProbeInspection,
    ProbeStatus, RawSessionOpened,
};
pub use target::{TargetLink, TargetSession};

#[cfg(feature = "cortex-points")]
pub use engine::cortex_point::{FlashPoint, FlashPointOp};
