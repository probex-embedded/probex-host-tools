# ProbeX Host Tools User Guide

[English](USER-GUIDE.md) | [简体中文](USER-GUIDE.zh-CN.md) · [← Back to Host Tools](../README.md)

Connect a probe over USB or TCP, check the firmware and target wiring, then choose a workflow for flashing, debugging, logging, automation or AI collaboration. Already have the portable bundle? Start with [your first connection](#3-first-5-minutes-check-probe--wiring).

---

## Contents

1. [Pick the Right Tool in 30 Seconds](#1-pick-the-right-tool-in-30-seconds)
2. [Setup, Build & USB Permissions](#2-setup-build--usb-permissions)
3. [First 5 Minutes (Check Probe & Wiring)](#3-first-5-minutes-check-probe--wiring)
   - [Connect over Ethernet](#probex-ethernet)
4. [Common Workflows](#4-common-workflows)
   - [Workflow A: Flash Firmware (MCU / Board / SPI NOR / FPGA)](#workflow-a-flash-firmware-mcu--board--spi-nor--fpga)
   - [Workflow B: Debug with GDB / VS Code / CLion](#workflow-b-debug-with-gdb--vs-code--clion)
   - [Workflow C: View SEGGER RTT Logs & Interactive Terminal](#workflow-c-view-segger-rtt-logs--interactive-terminal)
   - [Workflow D: CLI Debugging, Automation & Hardware Measurements (`probex-cli`)](#workflow-d-cli-debugging-automation--hardware-measurements-probex-cli)
   - [Workflow E: Connect AI Coding Agents with Human Oversight (`probex-mcp` + Desktop + `probexd`)](#workflow-e-connect-ai-coding-agents-with-human-oversight-probex-mcp--desktop--probexd)
   - [Workflow F: Use OpenOCD / `probe-rs` / `openFPGALoader` / Vivado XVC](#workflow-f-use-openocd--probe-rs--openfpgaloader--vivado-xvc)
5. [Troubleshooting](#5-troubleshooting)
6. [Detailed Tool Manuals](#6-detailed-tool-manuals)

---

## 1. Pick the Right Tool in 30 Seconds

Choose the tool for your task. The portable bundle includes Desktop and both standalone programmers.

| What you want to do | Recommended tool | Summary |
|---|---|---|
| Check pinouts, program MCUs, run GDB, view RTT/UART logs, sample variables, inspect memory or approve AI requests | **`probex-desktop`** | Select a USB or TCP probe. UART uses a local serial port. |
| Program external SPI NOR or FPGAs, or run Vivado XVC | **`probex-spi-programmer` / `probex-fpga-programmer`** | Standalone applications with their own USB probe lists |
| Quick terminal memory/register inspection, flashing, RAM benchmarks, GPIO control, or CI/HIL scripts | **`probex-cli`** | Interactive shell plus `--non-interactive` + JSON/JSONL automation |
| Source-level breakpoint debugging and `load` flashing from GDB, VS Code, or CLion | **`probex-gdbserver`** | USB or TCP probe access via GDB RSP for RISC-V and Arm Cortex-M |
| Let Claude Code, Cursor, Antigravity, or Codex debug hardware, inspect peripherals, and plot live variables | **`probex-mcp`** | MCP server (stdio / Streamable HTTP) exposing 29 safety-annotated debug tools |
| Share one probe across tools (Desktop + MCP + CLI) with foreground human approval for risky actions | **`probexd`** | Unix daemon that Desktop can launch and manage |
| Keep using OpenOCD, `probe-rs`, or `openFPGALoader` | **`patches/`** | Upstream ProbeX USB V2.0 driver patches |

> **Probe connection and sharing**
> - USB or TCP selects the connection to the probe. Close other sessions holding the same probe before opening it directly.
> - For **shared access on Unix**, Desktop checks for an existing `probexd` endpoint and otherwise tries to launch a managed daemon. An external daemon requires Human verification before Desktop can approve requests. With `--daemon auto`, CLI and MCP can share the daemon for probe access, Live View and approvals. Desktop uses an in-process runtime on Windows or if the daemon is unavailable.

---

## 2. Setup, Build & USB Permissions

### 2.1 Rust Toolchains (Two Separate Workspaces)

Before building from source, run `git submodule update --init --recursive` at the repository root to populate `third_party/probex-backend`. The root and Desktop workspaces each pin their own toolchain in `rust-toolchain.toml`.

| Workspace directory | Pinned Rust version | Binaries |
|---|---|---|
| `./` | `1.87.0` | `probex-cli`, `probex-gdbserver`, `probex-mcp`, `probexd`, and shared crates |
| `desktop/` | `1.98.1` | `probex-desktop`, `probex-spi-programmer`, `probex-fpga-programmer` |

> **Always run `cargo` from inside `./` or `desktop/`**.

### 2.2 Building the Binaries (Recommended Feature Sets)

Optional capabilities (Arm Cortex-M flash catalog, MCP HTTP transport, `probexd` daemon) are gated by Cargo features:

```bash
# 1. Build CLI, GDB Server, MCP, and probexd (from ./)

# Base RISC-V / WCH build:
cargo build --release -p probex-cli -p probex-gdbserver -p probex-mcp

# Recommended: include bundled Arm Cortex-M support, MCP HTTP transport, and probexd
cargo build --release -p probex-cli --features cortex-m
cargo build --release -p probex-gdbserver --features cortex-m
cargo build --release -p probex-mcp --features "cortex-m-bundled,http"
cargo build --release -p probex-runtime --bin probexd --features cortex-flash
```

Binaries are emitted to `./target/release/` (`probex-cli`, `probex-gdbserver`, `probex-mcp`, `probexd`).

```bash
# 2. Build Desktop from its own workspace.
cd desktop
cargo build --release --locked --bins

# Optional: include the opt-in embedded loopback Streamable HTTP MCP server
cargo build --release --locked --features embedded-mcp-http
```

All three GUI executables are emitted to `desktop/target/release/`.

> On Unix, place `probexd` next to `probex-desktop` or set `PROBEX_PROBEXD` to its executable path to let Desktop manage it.

### 2.3 USB Permissions

Skip this section for TCP connections. USB probes and USB firmware updates require local device access.

- **Windows**: ProbeX uses standard WinUSB interfaces and is typically recognized out of the box.
- **macOS**: Works out of the box with no extra driver.
- **Linux**: Add a udev rule so your regular user can open ProbeX USB devices without `sudo` (ProbeX firmware uses VID `0x34b7`, active PID `0x8003`, and legacy transitional PID `0xe001`):

```bash
sudo tee /etc/udev/rules.d/99-probex.rules <<'EOF'
# ProbeX USB V2.0 Debug Probes
SUBSYSTEM=="usb", ATTR{idVendor}=="34b7", ATTR{idProduct}=="8003", MODE="0666", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="34b7", ATTR{idProduct}=="e001", MODE="0666", TAG+="uaccess"
EOF

sudo udevadm control --reload-rules
sudo udevadm trigger
```

Unplug and replug the probe after reloading udev rules.

---

## 3. First 5 Minutes (Check Probe & Wiring)

### ProbeX Ethernet

Connect the probe to a network reachable from your computer. Replace `192.168.11.30` with the probe’s actual address. Use a LAN you have permission to access and verify the endpoint before working on the target.

1. In Desktop, open **Debugger** and switch to **TCP**. If you know the IPv4 address or resolvable hostname, enter it and click **Connect**. The default port is `7799`. Use `host:port` for other ports.
2. Click **Scan LAN**. Desktop checks TCP `7799` on **All interfaces** by default. You can also select a single interface. On large networks, discovery covers only the local `/24` of each adapter. Check the model and address in the combined list, then click **Connect** on that row.
3. Check the endpoint and firmware under **Connection & firmware**. Choose JTAG, cJTAG or SWD according to the target wiring. See the [Desktop connection guide](../desktop/README.md#tcp-connection-and-lan-discovery).

![Desktop displaying two probes on the selected subnet using simulated data](../desktop/docs/screenshots/discovery.png)

The CLI needs the full address including scheme and port. This command reads probe information without attaching to a target.

```sh
probex-cli --probe tcp://192.168.11.30:7799 probe-info
```

| Connection | Default port or example | Where to configure it |
|---|---|---|
| Host tool or `probexd` → Ethernet probe | `192.168.11.30:7799` | Desktop TCP field or `--probe tcp://192.168.11.30:7799` |
| GDB / IDE → GDB Server | `127.0.0.1:3333` | GDB `target remote` and server `--bind` / `--port` |
| AI client → optional MCP HTTP server | `http://127.0.0.1:8765/mcp` | MCP client configuration. Stdio needs no HTTP port. |

`probex-cli probes`, `probex-gdbserver --list-probes`, MCP `list` and `--probe any` use the USB inventory only. TCP supports target debugging and programming. [UF2 updates of the probe itself](../cli/README.md#update-probex-ethernet-firmware-over-usb) require USB.

### USB probes and wiring

1. Connect the probe to the computer by USB and open **Debugger** in `probex-desktop`.
2. Select the probe in **USB** mode. Use **Refresh probes** or the top refresh button if needed.
3. Check the probe and target.
   - Verify the model, serial number, firmware version and supported clocks under **Connection & firmware** and **Debug interfaces**.
   - On boards with a wiring diagram, click **Pinout…** and select your interface to highlight its pins.
   - **Target Voltage & Logic Level**: On adapters with voltage sensing/level control (such as HSLink Pro), check live **VTref** and undervoltage status; pick a fixed voltage or **Auto-follow VTref** and click **Apply Level**.

### Check a USB probe from a terminal

```bash
# 1. List local USB probes, serial numbers and handles
probex-cli probes

# 2. Print full probe capabilities, firmware build, VTref/IO telemetry, and USB diagnostics as JSON
probex-cli --probe any probe-info

# 3. List built-in supported target boards
probex-cli devices
```

### Selecting among multiple USB probes

When more than one ProbeX is connected, pass `--probe`:

- **Prefer the full USB serial number** (e.g., `--probe PXLITE-FB71D740`): automatically re-resolves to the new USB address after replugging.
- **If two adapters share a duplicate serial**: the tool lists matching `BUS:ADDR` handles and refuses to guess; pass `--probe 1:17` (using the handle from `probex-cli probes`).
- **Single adapter**: `--probe any` (the default) selects it automatically.

---

## 4. Common Workflows

### Workflow A: Flash Firmware (MCU / Board / SPI NOR / FPGA)

#### 1. Graphical Flashing (Recommended)

Choose the application for your target. The **Programmer** page in `probex-desktop` uses the selected USB or TCP probe. Each standalone programmer uses its own USB selection.

- **MCU / Development Board (Programmer tab)**:
  1. Search by vendor, chip model, or board name (built-in profiles cover HPMicro, STM32, NXP i.MX RT/MCX/LPC, Renesas RA, GD32/GD32VF, WCH CH32, Nordic nRF, Infineon PSoC 6, ArteryTek, NSING, XHSC, and more). Multi-core parts let you pick the target core.
  2. Pick an image: `.elf` / `.axf` (programmed automatically by load segments), `.hex`, or `.bin` (editable base address).
  3. For unlisted Cortex-M devices or extra Flash regions (e.g., external QSPI / Data Flash), expand **Import a device pack** to load a local CMSIS `.pack` / `.zip` / `.pdsc` / `.flm` or J-Link XML.
  4. Click **Check image** to validate the file and address ranges locally. Confirm the target and Flash range before choosing **Program & Verify**. After success you can open GDB Server or dock RTT or UART.
  5. For repeated builds, enable **Watch file**. Changes trigger a notification by default. **Automatically program changed image** requires explicit opt-in and pauses after a programming failure or emergency stop. Automatic success shows a notification and keeps watching. Cancellation pauses automatic mode. Changing the Flash bank, programming method or base address cancels queued programming and pauses automatic mode. Check the destination before enabling it again. Press **Esc** to close a finished transfer.
  6. Use **Export project…** in Programmer or Settings to save a `.probex-project.json` file. Keep its referenced images, scripts and symbols with the project. Reopen the file with **Open project…** or drop it onto Desktop. Reset and erase actions start with one click. Projects retain explicit Direct Watch architecture, hart and MEM-AP selections.
- **Standalone SPI NOR Flash (`probex-spi-programmer`)**: Reads JEDEC ID and SFDP directly without an MCU, supports erase/program/verify, generic 3-/4-byte SFDP flashing, and QE / Block Protection status bits.
- **FPGA (`probex-fpga-programmer`)**: Supports AMD/Xilinx, Gowin, Lattice, Efinix, Anlogic, Intel/Altera, GateMate, and ForgeFPGA boards for volatile SRAM load or persistent Flash programming, with onboard-debugger isolation reminders.

#### 2. Command-Line Flashing (`probex-cli`)

Use `--device hpm6e8y` for HPM6E8Y debugging and programming. Its 4 MiB SiP NOR uses XPI0 pin group 2 at `0x80000000–0x803FFFFF`. The HPM6E00EVK profile targets 16 MiB of external NOR.

```bash
# Flash an HPMicro RISC-V board (uses built-in SDK XPI profile, BIN example, verifies by default)
probex-cli --non-interactive --probe any --device hpm5100evk \
  --transport jtag --clock-hz 1000000 \
  flash app.bin --base 0x80000000

# Flash an Arm Cortex-M MCU (requires probex-cli built with --features cortex-m)
probex-cli --non-interactive --probe any --device STM32F030C6 \
  --transport swd --clock-hz 1000000 \
  flash app.bin --base 0x08000000
```

> HPM XPI accepts ELF/AXF, Intel HEX and BIN directly. ELF and HEX supply their own addresses. Multiple write ranges require verification.

---

### Workflow B: Debug with GDB / VS Code / CLion

Check the AP, bank and algorithm in the [Flash support guide](flash-support.md). Flash software breakpoints rewrite code sectors and are disabled by default. Supply a new journal path only when needed.

#### 1. Start the GDB Server

Open **GDB Server** in Desktop, select the target, optionally enable **Allow GDB load**, then click **Start server** and **Copy command**. The page shows the memory map and event log. **Inspect SVD** lists peripherals from a local SVD file.

To inspect a target directly, stop other operations on the same probe first.

- In **Inspector**, set the debug link and hart or MEM-AP. Read a RAM address or ELF symbol, compare up to 64 KiB per page, or load an SVD for register fields. Supported writes require confirmation and a fresh check of the original value. After successful readback the submitted fields are cleared to avoid repeating flag clears on the next edit.
- In **Live View → Direct Watch**, select a 32-bit Arm or RISC-V ELF or a RAM address. Use probe-timed sampling on supported SWD or RISC-V JTAG/cJTAG links. Choose host polling for Arm JTAG. Use dual cursors to measure intervals or export the samples as CSV. Use GDB Server for explicit SWD TARGETSEL maps or full JTAG TAP chains.

**CLI (`probex-gdbserver`)**:

```bash
# List supported RISC-V boards or Arm Cortex-M devices
probex-gdbserver --list-devices
probex-gdbserver --transport swd --list-devices

# Interactive setup (opens searchable device window when no device is given)
probex-gdbserver

# Start directly for RISC-V (listens on 127.0.0.1:3333 by default)
probex-gdbserver --device hpm6e00evk --probe any --transport jtag --clock-hz 1000000
probex-gdbserver --device hpm6e8y --probe any --transport jtag --clock-hz 1000000

# Start directly for Arm Cortex-M
probex-gdbserver --transport swd --device STM32F030C6 --probe any --clock-hz 1000000

# Multi-core Arm Cortex-M (e.g., PSoC 6 Cortex-M4 via --processor and --ap)
probex-gdbserver --probe any --device CY8C624ABZI-S2D44 \
  --vendor 'Infineon (Cypress)' --processor Cortex-M4 --ap 2 \
  --transport swd --clock-hz 30000000
```

> For Ethernet, replace `--probe any` with `--probe tcp://192.168.11.30:7799`. The server opens the probe when GDB connects and releases the session on disconnect. [GDB still connects to the local listener](../crates/probex-gdbserver/README.md#probex-ethernet).

#### 2. Connect a GDB Client

In another terminal, open your ELF with an architecture-matched GDB:

```gdb
# Use riscv64-unknown-elf-gdb for RISC-V, arm-none-eabi-gdb for Arm
riscv64-unknown-elf-gdb build/demo.elf

(gdb) target remote 127.0.0.1:3333
(gdb) monitor status
(gdb) load
(gdb) monitor reset halt
(gdb) break main
(gdb) continue
```

> **Cortex-M tip**: Run `set mem inaccessible-by-default off` in GDB if you need to read SRAM or peripherals outside the reported Flash memory map.

In **VS Code** (e.g., Cortex-Debug / Native Debug) or **CLion** (Embedded GDB Server), point the remote target to `127.0.0.1:3333` and either start `probex-gdbserver` manually or configure it as the server launch command.

---

### Workflow C: View SEGGER RTT Logs & Interactive Terminal

#### 1. Using `probex-desktop` (Recommended)

Open **Consoles → SEGGER RTT** for Arm SWD/JTAG or RISC-V JTAG/cJTAG. The target is shared with Programmer, GDB Server and Inspector.

1. **Locate the RTT control block**:
   - Click **From ELF…** and select the matching `.elf`/`.axf` with symbols to resolve `_SEGGER_RTT` automatically (built-in parser, no external toolchain required).
   - Or enter a RAM start address and range to scan memory.
2. **View or bridge**: Use the built-in interactive terminal directly, or enable **Raw TCP**, **Telnet**, or **Unix PTY** bridges for `nc`, PuTTY, or serial terminal tools.

Selecting a TCP probe does not create a local CDC port. TCP and Telnet console bridges forward existing console sessions.

For USB serial logs, open **Consoles → UART (CDC)**. Both terminals support search, recording raw bytes and sending command macros. **Ctrl+Backtick** (**Cmd+Backtick** on macOS) docks the current session. Use **Ctrl+K** (**Cmd+K** on macOS) to find pages and actions. In a focused RTT terminal with local input, **Ctrl+C** and **Ctrl+D** send control bytes. On exit Desktop finishes UART reads before flushing the log.

#### 2. Using `probex-cli`

```bash
# Query up-channel 0 status
probex-cli --non-interactive --device hpm5100evk rtt status 0

# Read up to 128 bytes from up-channel 0
probex-cli --non-interactive --device hpm5100evk rtt read 0 --bytes 128
```

#### 3. Record SWO with an idle probe

Wire SWO and ground. Configure the target's pin mux, trace clock, ITM and unformatted NRZ output first. Close the probe CDC port and end other sessions. In **Debugger → Probe maintenance → SWO / ITM**, check support, match the baud rate, and select a new file when starting capture. The live preview shows the latest 4096 bytes from ITM port 0. Click **Stop** to drain the tail.

```bash
probex-cli --daemon off --probe any swo capabilities
probex-cli --daemon off --probe any swo capture --baud 2000000 --itm-port 0 --output trace.swo
```

Use a specific probe ID when more than one probe is connected. With an older daemon, select direct mode as shown. Unsupported firmware reports `supported: false`. Passive capture leaves target registers alone. The default (0 ms) runs until Ctrl-C or manual stop. Use `--duration-ms 60000` for one minute. Raw data streams to a new file. Check free disk space. A gap, framing error, DMA fault or write error may leave a partial file.

Both interfaces check CAPS. If RATES is advertised, only the continuous interval and listed discrete rates are accepted. A legacy ceiling alone does not guarantee a rate. START is issued once. Actual receiver baud must be within 2% of the request.

**Optional temporary setup** supports STM32F103ZE only. ID and flash size cannot prove the package. Verify the part and PB3 availability, connect SWD AP0 and SWO, then enter the actual trace clock (up to 72 MHz). In the desktop enable temporary setup, preview and confirm PB3. The CLI capture below explicitly authorizes writes. Replace the example clock.

```sh
probex-cli --daemon off swo preview --baud 2000000 --trace-clock-hz 72000000
probex-cli --daemon off swo capture --baud 2000000 --trace-clock-hz 72000000 --configure-stm32f103ze --confirm-pb3 --itm-port 0 --output itm.swo
```

Preview does not write target registers. With TRCENA clear the TPIU snapshot is deferred until START passes validation. Setup uses ITM port 0 without halting or changing RCC, AFIO or the ITM lock. Firmware must emit stimulus. Stop or Ctrl-C for conditional restoration. A shared trace gate may remain enabled. Reset, disconnection, conflicting writes or forced exit can prevent recovery. Check the target before retrying.

Desktop approval expires on every attempt, including cancelling file selection. Clock drift stops capture and permits recovery after identity and reset checks. The CLI reports `trace_retained: true` when TRCENA stays enabled for another consumer. Update older daemons or use `--daemon off`. SWO never falls back to JTAG.

---

### Workflow D: CLI Debugging, Automation & Hardware Measurements (`probex-cli`)

#### 1. Interactive Shell

Run `probex-cli` with no arguments to select a USB probe, target board, debug link and clock. For [Ethernet](../cli/README.md#probex-ethernet), specify `--probe` explicitly with a single command, `run` or a non-interactive `shell`.

```text
probex> halt
probex> regs pc a0
probex> read 0x200000 32
probex> break 0x80000400 --hw
probex> resume
probex> wait-stop --timeout-ms 1000
probex> disconnect
probex> quit
```

#### 2. Scripting & Machine-Readable Output

For CI/HIL automation, pass `--non-interactive` and `--format json` (or `--json`). Valid JSON/JSONL goes to `stdout`; prompts and diagnostics go to `stderr`:

```bash
# Single command with JSON output
probex-cli --non-interactive --probe PXLITE-FB71D740 --device hpm5100evk \
  --transport jtag --clock-hz 1000000 --format json regs pc a0

# Multi-command script in one debug session (keeps breakpoints & stop snapshots)
cat <<'EOF' > session.probex
halt
break 0x80000400 --hw
resume
wait-stop --timeout-ms 2000
regs a0 pc
EOF
probex-cli --non-interactive --device hpm5100evk run session.probex
```

Exit codes are stable for automation: `0` success, `1` invalid arguments/input, `2` communication failure/timeout, `3` operation refused (e.g., core not halted or verify failed), `4` probe/session unavailable.

#### 3. Handy Hardware Utilities

- **Probe core debug capabilities** (architecture, memory paths, hardware trigger/breakpoint slots):
  ```bash
  probex-cli --non-interactive --device hpm5100evk core-info --json
  ```
- **SRAM throughput benchmark** (backs up, verifies, and restores a dedicated word-aligned scratch RAM range):
  ```bash
  probex-cli --non-interactive --device hpm5100evk \
    ram-speed 0x00080000 4096 --method sba --runs 3

  # Cortex-M via MEM-AP. Reserve the buffer on all cores.
  probex-cli --non-interactive --probe "$PROBE" --transport swd --ap 0 \
    ram-speed "$SCRATCH_RAM_ADDR" 4096 --method auto --runs 3
  ```
- **Standalone probe GPIO / PIN measurement & pulsing** (no target debug attachment needed; firmware-timed):
  ```bash
  probex-cli gpio capabilities
  probex-cli gpio read --instance 0 --instance 1 --bias pull-up
  probex-cli gpio pulse --instance 0 --level 1 --duration-us 40000
  probex-cli gpio capture --instance 1 --edge both --duration-us 500000
  ```
- **Raw JTAG bitstream scan**:
  ```bash
  probex-cli --non-interactive --mode raw --transport jtag --clock-hz 10000000 scan 8 01 ff
  ```

---

### Workflow E: Connect AI Coding Agents with Human Oversight (`probex-mcp` + Desktop + `probexd`)

To let **Claude Code, Cursor, Antigravity, or Codex** diagnose faults, inspect SVD peripherals, flash firmware, read RTT, or plot live variables safely:

#### Step 1: Register `probex-mcp` in Your AI Client

Select the probe in Desktop first. In **AI Control → Connect an AI assistant (MCP)**, choose the `probex-mcp` executable and click **Copy configuration**. **Test connection** checks the MCP handshake and tool catalog. For Ethernet, verify the generated `--probe` address and check the probe with [`probex_probe_discover` and `status`](../crates/probex-mcp/README.md#probex-ethernet).

This manual configuration assumes one USB probe. For Ethernet, replace `any` with a full address such as `tcp://192.168.11.30:7799`.

```json
{
  "mcpServers": {
    "probex": {
      "command": "/absolute/path/to/probex-host-tools/target/release/probex-mcp",
      "args": ["--probe", "any"]
    }
  }
}
```

> For Streamable HTTP transport, build with `--features http` and launch `probex-mcp --transport http --bind 127.0.0.1 --port 8765` (non-loopback binds require `--auth-token`).

#### Step 2: Recommended Co-Pilot Setup (Desktop + `probexd` + MCP)

On Unix, connect Desktop and the AI agent to the same `probexd`. In AI Control, check that Desktop is using the managed daemon or has completed Human verification for an external daemon.

1. **Human-in-the-loop approvals**: Risky requests (changing target voltage via `probex_probe_power_set`, entering bootloader via `probex_probe_bootloader`, full-chip erase) pop up as typed approval cards in **AI Control** where you choose **Allow Once** or **Deny**. The global shell bar also gives you one-click **Read-Only Lock** and **Emergency Stop**.
2. **Live View dashboards**: When the agent runs `probex_view` or `probex_cpu_monitor`, sampled variables, waveforms, RTOS task/ISR timelines, and call stacks stream live into Desktop's **Live View** tab.
3. **Sharing a probe.** Desktop prevents conflicting local tasks on the same probe. The daemon manages leases across clients. If another client holds control, a request can report that the probe is busy. Retry after the lease is released.

#### Step 3: Optional Policy File (`daemon-policy.toml`)

`probexd` reads `~/.config/ProbeX/daemon-policy.toml` (honoring `XDG_CONFIG_HOME`) on startup to enforce persistent safety limits:

```toml
read_only = false
allow_power_control = false
max_voltage_mv = 3300
allow_bootloader = false
allow_erase_chip = false
allowed_artifact_root = "/home/you/projects"
```

`probex-cli`, `probex-gdbserver` and `probex-mcp` accept `--daemon`. Use the same TCP address in all clients [sharing a network probe](Linux-Daemon.md).

- `auto` (default) tries a local `probexd` and falls back to the in-process runtime if the default socket is absent or refuses connections.
- `required` or an explicit socket path fails if the daemon is unreachable.
- `off` bypasses the daemon and opens the USB or TCP probe specified by `--probe` directly.

---

### Workflow F: Use OpenOCD / `probe-rs` / `openFPGALoader` / Vivado XVC

- **Vivado XVC**: No extra driver needed — start the local XVC server in `probex-fpga-programmer` under **Vivado XVC**, then connect via **Add Xilinx Virtual Cable (XVC)** in Xilinx Vivado Hardware Manager.
- **OpenOCD / `probe-rs` / `openFPGALoader`**: Upstream patches and build notes live in [`./patches/`](../patches/):
  - OpenOCD: [`patches/openocd/`](../patches/openocd/)
  - `probe-rs`: [`patches/probe-rs/`](../patches/probe-rs/)
  - `openFPGALoader`: [`patches/openfpgaloader/README.md`](../patches/openfpgaloader/README.md)

---

## 5. Troubleshooting

| Symptom / Error | Likely Cause | Fix |
|---|---|---|
| **LAN discovery finds nothing** | Outside the local `/24`, scan limit reached or custom port | Refresh interfaces and retry with one adapter. For an address outside the scan range or a custom port, enter `host:port` manually. |
| **TCP connection fails** | Address changed, hostname does not resolve or port unreachable | Check the DHCP address and port. Try the numeric IP with `probex-cli --probe tcp://192.168.11.30:7799 probe-info` and check routing and firewall rules. |
| **Probe busy after switching from USB to TCP** | An active or interrupted session owns the probe | Stop debugging or capture and close the previous session. After a client crash, ProbeX Ethernet may need the 30-second idle timeout. |
| **USB interface busy** (CLI exit code `4`) | Another tool (Desktop, CLI, GDB Server, MCP) holds the probe via direct USB | Either close/`disconnect` the other tool, or run `probex-desktop` with `probexd` so tools share the probe |
| **Linux Permission denied / no probes found** | Missing USB device permissions | Install `/etc/udev/rules.d/99-probex.rules` from Section 2.3 and replug the probe |
| **Duplicate probe serial number** | Multiple attached adapters share the same serial | Run `probex-cli probes` to find each `BUS:ADDR` handle and pass `--probe 1:17` |
| **Cannot attach / SWD or JTAG timeout** | Wiring error, unpowered target, clock too high, or wrong transport/AP | 1. Verify wiring in Desktop **Pinout**; 2. Check **VTref** with `probe-info`; 3. Lower `--clock-hz` to `100000`–`1000000`; 4. Verify `--ap` / `--processor` on multi-core Arm parts |
| **Missing Cortex-M flashing or `probexd` binary** | Cargo feature omitted or wrong workspace directory | Pass `--features cortex-m` / `cortex-m-bundled` / `cortex-flash` from `./`; build Desktop from `desktop/` |
| **`watch caps` fails / register writes rejected** | Target core is still running | Run `halt` before querying watchpoint capabilities or modifying registers |
| **Desktop cannot switch to Chinese on Linux** | No CJK font detected | Install a system CJK font (e.g., Noto Sans CJK) or set `PROBEX_CJK_FONT=/path/to/font.ttf` and restart |
| **Red external `probexd` warning in Desktop** | An external `probexd` process already owns the IPC endpoint | Inspect the reported PID/command line, then enter the external daemon's TTY Human challenge or confirm "Terminate and restart as managed daemon" |

---

## 6. Detailed Tool Manuals

For full flag references, protocol details, and advanced options, see the dedicated manuals:

- **Desktop GUI**: [`desktop/README.md`](../desktop/README.md) ([简体中文](../desktop/README.zh-CN.md))
- **Command-Line Tool**: [`cli/README.md`](../cli/README.md) ([简体中文](../cli/README.zh-CN.md))
- **GDB Server**: [`crates/probex-gdbserver/README.md`](../crates/probex-gdbserver/README.md) ([简体中文](../crates/probex-gdbserver/README.zh-CN.md))
- **`.hpscript` Scripting Guide**: [`docs/hpscript.md`](hpscript.md) ([简体中文](hpscript.zh-CN.md)) · [HPM Board Scripts](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.md)
- **AI MCP Server**: [`crates/probex-mcp/README.md`](../crates/probex-mcp/README.md) ([简体中文](../crates/probex-mcp/README.zh-CN.md))
- **HPM XPI NOR Flashloader**: [`flashloader/README.md`](../flashloader/README.md) ([简体中文](../flashloader/README.zh-CN.md))
