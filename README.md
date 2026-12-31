# ProbeX Host Tools

[English](README.md) | [简体中文](README.zh-CN.md)

[![Host tools](https://github.com/probex-embedded/probex-host-tools/actions/workflows/host-tools.yml/badge.svg)](https://github.com/probex-embedded/probex-host-tools/actions/workflows/host-tools.yml)

**Connect to ProbeX debug probes over USB or Ethernet (TCP).**
Desktop, CLI, GDB Server and MCP share a runtime for flashing, debugging, logging and live sampling on Arm Cortex-M, RISC-V and WCH targets. The portable bundle also includes standalone SPI NOR and FPGA programmers.

![ProbeX Desktop showing a TCP connection, LAN probes and debug capabilities with simulated data](desktop/docs/screenshots/ethernet.png)

> [First connection](docs/USER-GUIDE.md#3-first-5-minutes-check-probe--wiring) · [LAN discovery and manual connection](desktop/README.md#tcp-connection-and-lan-discovery) · [CLI examples](cli/README.md#probex-ethernet)

---

## Why ProbeX Host Tools?

Use the same tools with a local USB probe or a ProbeX Ethernet endpoint. The connected firmware determines available interfaces, clocks and sampling capabilities.

- **One Suite Across Your Whole Hardware Bench**  
  Switch targets without switching toolchains: a single portable package natively supports **Arm Cortex-M** (SWD / JTAG), **RISC-V** (JTAG / cJTAG OScan1), **WCH** (SDI / RVSWD), **standalone SPI NOR Flash without an MCU** (JEDEC / SFDP identification & programming), **multi-vendor FPGAs** (SRAM/Flash programming + Vivado XVC), **SEGGER RTT / UART consoles**, and **probe GPIO control**.
- **AI-Native Debugging with Human-in-the-Loop Safety (`probex-mcp` + `probexd` + Desktop)**  
  Includes `probex-mcp` (stdio and Streamable HTTP) with **29 typed, safety-annotated MCP tools** ready for Claude Code, Cursor, Antigravity, and Codex. Paired with the local lease daemon `probexd`, Desktop, CLI, GDB, and AI agents share one probe safely—with Desktop acting as the foreground human approver for high-risk actions (voltage control, bootloader entry, flash/erase) and live dashboard viewer.
- **Hardware-Accelerated USB V2.0 Protocol & Timed Sampling**  
  Offloads frequent debug sequences into probe firmware (`STOP_SNAPSHOT`, `DM_READV`, `DM_WALK`, `WAIT_STOP_SNAPSHOT`, plus packed OScan1 / JTAG / SBA batching) to cut USB round-trips. Supports firmware-timed multi-region variable sampling (Live View / Direct Watch) for real-time waveforms without halting the target.
- **Zero-Friction Daily Workflow**  
  Ships portable Windows, Linux, and macOS archives that run out of the box—complete with board-aware **interactive pinout diagrams**, live `VTref` diagnostics, built-in MCU/board flash catalogs (plus external CMSIS `.pack` / `.flm` / J-Link XML import), **Watch & Flash**, a live **SVD / Memory Inspector**, and shareable `.probex-project.json` project files.
- **Open Ecosystem, Not a Walled Garden**  
  Use the native tools or stay in your favorite IDE: standard **GDB RSP** connects directly to VS Code and CLion, **Vivado XVC** works out of the box, and this repository maintains upstream ProbeX USB V2.0 patches for **OpenOCD**, **`probe-rs`**, and **`openFPGALoader`**.

---

## Quick Start

### Option 1: Download a Portable Release (Recommended)

Download a prebuilt archive from [GitHub Releases](https://github.com/probex-embedded/probex-host-tools/releases):
- **Windows x86_64** (`.zip`)
- **Linux x86_64** (`.tar.gz`)
- **macOS arm64 / x86_64** (`.tar.gz`)

Keep the extracted directory intact. Each bundle includes `probex-desktop`, the standalone SPI and FPGA programmers, `probex-cli`, `probex-gdbserver`, `probex-mcp`, and the FPGA backend (Linux and macOS also include `probexd`). These builds have no distribution signature or notarization.

> On Linux, configure [USB permissions](docs/USER-GUIDE.md#23-usb-permissions) for local USB access. TCP connections need no udev rule.

### Option 2: Quick Source Check (No Probe Required)

From the repository root, initialize the pinned `probex-backend` submodule before building either workspace.

```sh
git submodule update --init --recursive
cargo build --locked -p probex-cli
./target/debug/probex-cli --help
```

### Connect a probe

Open **Debugger** in `probex-desktop`. USB mode lists local probes. For ProbeX WiFi or ProbeX Ethernet, switch to **TCP** and click **Scan LAN** to search all interfaces by default. You can also choose one interface or enter an IPv4 address or resolvable hostname. The default port is `7799`.

To check firmware and capabilities, run the command for your connection. Replace the example IP with the probe’s address. These examples assume `probex-cli` is on your `PATH`. For the source build above, use `./target/debug/probex-cli`.

```sh
# One attached USB probe
probex-cli --probe any probe-info

# ProbeX Ethernet
probex-cli --probe tcp://192.168.11.30:7799 probe-info
```

`probex-cli probes` and `any` only use the USB inventory. With TCP, still choose JTAG or SWD according to the target wiring. [UF2 updates of the probe itself](cli/README.md#update-probex-ethernet-firmware-over-usb) require USB.

---

## Tools at a Glance

| Tool | Form | Best For | Manual |
|---|---|---|---|
| **`probex-desktop`** | Desktop GUI (`desktop/`) | Probe diagnostics and pinouts, MCU programming, projects, Watch & Flash, GDB Server, RTT/UART consoles, Arm and RISC-V Live View, Inspector, and AI approvals | [English](desktop/README.md) · [简体中文](desktop/README.zh-CN.md) |
| **`probex-spi-programmer`** | Standalone SPI GUI (`desktop/`) | External SPI NOR flash identification without an MCU, SFDP inspection, `.bin` programming/verification, QE toggle, and block protection | [English](desktop/README.md#5-standalone-spi-nor-programmer-probex-spi-programmer) · [简体中文](desktop/README.zh-CN.md#5-独立-spi-nor-烧录器probex-spi-programmer) |
| **`probex-fpga-programmer`** | Standalone FPGA GUI (`desktop/`) | Multi-vendor JTAG/SPI FPGA board programming (`openFPGALoader` + SPI tunnel) and local Vivado XVC listener | [English](desktop/README.md#6-standalone-fpga-programmer--vivado-xvc-probex-fpga-programmer) · [简体中文](desktop/README.zh-CN.md#6-独立-fpga-烧录与-vivado-xvcprobex-fpga-programmer) |
| **`probex-cli`** | CLI binary (`cli/`) | Interactive shell, memory/register access, flashing, RAM benchmarks, periodic capture, RTT, standalone GPIO control, and CI/HIL JSON automation | [English](cli/README.md) · [简体中文](cli/README.zh-CN.md) |
| **`probex-gdbserver`** | GDB RSP server | Connecting `riscv64-unknown-elf-gdb`, `arm-none-eabi-gdb`, VS Code, or CLion for breakpoint debugging and `load` flashing | [English](crates/probex-gdbserver/README.md) · [简体中文](crates/probex-gdbserver/README.zh-CN.md) ([`.hpscript` Guide](docs/hpscript.md)) |
| **`probex-mcp`** | AI MCP server | Connecting Claude Code, Cursor, Antigravity, or Codex to debug hardware, inspect peripherals, flash firmware, and stream live telemetry | [English](crates/probex-mcp/README.md) · [简体中文](crates/probex-mcp/README.zh-CN.md) |
| **`probexd`** | Shared local daemon (`probex-runtime`) | Coordinating multi-tool probe access through leases with Desktop as the foreground human approver | [Linux Daemon Guide](docs/Linux-Daemon.md) · [User Guide](docs/USER-GUIDE.md#workflow-e-connect-ai-coding-agents-with-human-oversight-probex-mcp--desktop--probexd) |

> **Sharing a probe.** USB or TCP selects the connection to the probe. On Linux and macOS, [`probexd`](docs/Linux-Daemon.md) coordinates clients through a local socket. Use the same TCP address and port across clients sharing a network probe.

---

## Supported Hardware & Ecosystem

- **Probes** include ProbeX Ethernet (HPM5E00EVK, `profile_id = 7`), ProbeX PLUS, onboard ProbeX OB, and the ProbeX Lite USB family (HSLink Pro v1.2.1, `3` and akaLink Lite, `6`).
- **Target Coverage**:
  - **MCUs / SoCs**: HPMicro, STM32, NXP (i.MX RT / MCX / LPC / Kinetis), Renesas RA, GD32 / GD32VF, WCH CH32 (`wch-sdi` / `wch-rvswd`; see [WCH core families](docs/WCH-cores.md)), Nordic nRF, Infineon PSoC 6, [Zynq-7000](flashloader/zynq7000/README.md) (PS QSPI programming in Desktop only), ArteryTek, NSING, XHSC, and more—plus external CMSIS-Pack / `.flm` / J-Link XML import.
  - **External Memory & FPGAs**: Generic SPI NOR Flash (JEDEC / SFDP) and AMD/Xilinx, Gowin, Lattice, Efinix, Anlogic, Intel/Altera, GateMate, and ForgeFPGA boards.
- **[Device, Flash and breakpoint support](docs/flash-support.md)** covers 7,193 device or processor records with loadable algorithms and 8,086 bank bindings. GDB Flash software breakpoints are opt-in.
- **HPM XPI NOR Flashloader ([`flashloader/`](flashloader/))**:
  - Overview & 3-Layer Architecture: [English](flashloader/README.md) · [简体中文](flashloader/README.zh-CN.md)
  - Unified Loader Function Table & Build: [English](flashloader/unified/README.md) · [简体中文](flashloader/unified/README.zh-CN.md)
  - Target Guides: [HPM5151](flashloader/targets/hpm5151/README.md) · [HPM6880](flashloader/targets/hpm6880/README.md) · [HPM6P81](flashloader/targets/hpm6p81/README.md)
- **Upstream Debugger Patches ([`patches/`](patches/))**:
  - [`patches/openocd/`](patches/openocd): ProbeX USB V2.0 OpenOCD patches `0001`–`0021`
  - [`patches/probe-rs/`](patches/probe-rs): ProbeX USB V2.0 `probe-rs` patches `0001`–`0015`
  - [`patches/openfpgaloader/`](patches/openfpgaloader): [openFPGALoader Raw JTAG Cable Guide](patches/openfpgaloader/README.md)

---

## Build, Lint & Test

`./` (Rust `1.87.0`) and `desktop/` (Rust `1.98.1`) are separate Cargo workspaces. Always run `cargo` from inside the matching directory:

```bash
# Run inside ./
git submodule update --init --recursive
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Build core binaries (emitted to target/release/)
cargo build --release -p probex-cli -p probex-gdbserver -p probex-mcp

# Optional features: bundled Arm Cortex-M flashing, MCP HTTP transport, and probexd
cargo build --release -p probex-cli --features cortex-m
cargo build --release -p probex-gdbserver --features cortex-m
cargo build --release -p probex-mcp --features "cortex-m-bundled,http"
cargo build --release -p probex-runtime --bin probexd --features cortex-flash
```

```bash
# Run inside desktop/
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked --bins
```

> Hardware-dependent tests are marked `#[ignore]`, so `cargo test` is safe without connected probes.

---

## Rust Workspaces and Backend Packages

The [root Cargo workspace](Cargo.toml) and [Desktop workspace](desktop/Cargo.toml) both depend on the [probex-backend](https://github.com/probex-embedded/probex-backend) submodule. The table includes host and backend components.

| Crate | Type | Description | Docs |
|---|---|---|---|
| `probex-cli` | Binary | Probe diagnostics, interactive/scripted debugging, memory access, flashing, RTT, and GPIO | [English](cli/README.md) · [简体中文](cli/README.zh-CN.md) |
| `probex-gdbserver` | Binary + Lib | GDB RSP server for USB and TCP probes with built-in flash engines and `.hpscript` board init scripts | [English](crates/probex-gdbserver/README.md) · [简体中文](crates/probex-gdbserver/README.zh-CN.md) |
| `probex-mcp` | Binary + Lib | AI Model Context Protocol server (stdio / Streamable HTTP) with 29 safety-annotated tools | [English](crates/probex-mcp/README.md) · [简体中文](crates/probex-mcp/README.zh-CN.md) |
| `probex-runtime` | Lib + `probexd` | Shared session engine, client runtime, and multi-tool local daemon `probexd` | — |
| `probex-transport-native` | Library | Native `nusb` USB transport, TCP and Unix stream proxies | [Backend integration](https://github.com/probex-embedded/probex-backend/blob/main/docs/INTEGRATION.md) |
| `probex-core` | Library | ProbeX V2.0 protocol codecs and Arm/RISC-V/WCH/Raw/cJTAG/RTT engines | [INTERFACE.md](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-core/INTERFACE.md) |
| `probex-proto` | Library | Shared host-side protocol, session, target state, electrical, and structured error types | — |
| `probex-cortex` | Library | Portable Cortex-M image, CMSIS DFP/FLM, and flash programming engine | — |
| `probex-devices` | Library | Standalone SPI NOR and FPGA programming engines and offline catalogs | — |
| `probex-symbols` | Library | ELF/DWARF symbol, SEGGER RTT discovery, and CMSIS-SVD peripheral services | — |
| `probex-script` | Library | Device-independent `.hpscript` target script parser and virtual machine | [English](docs/hpscript.md) · [简体中文](docs/hpscript.zh-CN.md) ([HPM Scripts](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.md)) |
| `probex-device-picker` | Library | Shared searchable target selection window for CLI and GDB Server | — |
| `probex-targets` | Library | Shared RISC-V board profiles and connection information | [Catalog](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/boards.json) |
| `rsp` | Library | GDB Remote Serial Protocol server/client codec | — |
| `hpm-rtt` | Library | Software SEGGER RTT transport helper for HPMicro targets | — |
| `rv32-breakpoint-step` | Library | RV32 breakpoint instruction & single-step planner | [README (中文)](https://github.com/probex-embedded/probex-backend/blob/main/crates/rv32-breakpoint-step/README.md) |

---

## Developer & Hardware Reference Notes

Detailed technical notes live in [Developer & Hardware Reference Notes](docs/DEVELOPER-NOTES.md) ([简体中文](docs/DEVELOPER-NOTES.zh-CN.md)) to keep this README concise:

- CI build matrix, Git tag versioning rules, and `BUILD-INFO.json` / `SHA256SUMS` verification
- akaLink Lite VTref level shifters and CH32X315 / CH32V407VET6 SDI ↔ RVSWD handoff behavior
- RV32 / Cortex-M native debug primitives (`STOP_SNAPSHOT`, `DM_READV`, `DM_WALK`, `WAIT_STOP_SNAPSHOT`, `qProbeXContext`)
- JTAG / cJTAG OScan1 packed batching, Linux `nusb-events` IN-buffer pooling, HPM5100 HIL benchmarks, and `RuntimeClient` session lifecycle

---

## License

Original ProbeX code uses [BSD-3-Clause](LICENSE). Third-party code, patches, and programming algorithms retain their respective terms. See [third-party notices](THIRD_PARTY.md).

### SWD link check

With the Cortex-M feature and a batch-capable probe, run
`probex-cli --daemon off --probe tcp://HOST:7799 --transport swd --clock-hz 20000000 swd-check 513`
or use `monitor swd-check 513` in a stopped Cortex-M SWD GDB session.
The check verifies 1–4096 DPIDR samples (default 256) and reports the packet count
and elapsed microseconds. Native TCP can pipeline independent reads. This check
does not benchmark memory writes or flash programming.
