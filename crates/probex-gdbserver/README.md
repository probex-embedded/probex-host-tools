# `probex-gdbserver` User Guide

See [device support, Flash bank selection and XPI1](../../docs/flash-support.md).

[English](README.md) | [简体中文](README.zh-CN.md) · [← Host Tools](../../README.md)

`probex-gdbserver` is the **GDB Remote Serial Protocol (RSP)** server for ProbeX. It lets you attach standard GDB clients (`riscv64-unknown-elf-gdb`, `arm-none-eabi-gdb`, or IDE debuggers) directly to **RISC-V and Arm Cortex-M** target boards using a USB or TCP probe, complete with built-in Flash loading and `.hpscript` board initialization hooks.

Both RISC-V and Cortex-M servers enable `TCP_NODELAY` so that sending an RSP acknowledgement does not delay the following reply. This also applies to Desktop’s built-in server.

---

## Quick Start

### 1. Interactive Launch

Run `probex-gdbserver` in a terminal without arguments:

```sh
probex-gdbserver
```

- Opens the shared target picker window so you can search by board name, MCU/SoC part number, or family, then prompts for the debug interface and clock in the terminal.
- **No graphical session**: Falls back to terminal input—just type the board name or part number.

### 2. Direct Launch (Script / IDE Integration)

Pass `--device` (`--board`) or a `.hpscript` file containing a `probex-target:` declaration to start listening right away without prompts:

```sh
# Inspect built-in boards and their default transports
probex-gdbserver --list-devices

# Start listening directly for HPM6E00EVK
probex-gdbserver --device hpm6e00evk --probe any --transport jtag --clock-hz 1000000
```

- **On-demand attachment** — The server listens on `127.0.0.1:3333` by default. It opens the probe and attaches to the target when a GDB client connects, then releases the session on disconnect.

### ProbeX Ethernet

Set `--probe` to the probe’s TCP address. Choose `--device` and `--transport` for the board wired to it. Inspect the probe first, then start the server.

```sh
probex-gdbserver --probe tcp://192.168.11.30:7799 --probe-info
probex-gdbserver --probe tcp://192.168.11.30:7799 \
  --device hpm5100evk --transport jtag --clock-hz 1000000
```

In GDB, run `target remote 127.0.0.1:3333`. `--bind` and `--port` configure the listener for GDB clients. Port `7799` belongs to the probe. `--list-probes` and `any` only use the local USB inventory.

### GD32VW553 RISC-V

Choose the full part number printed on the chip. The `IQ6` and `IQ7` variants have 2 MiB of Flash, and the `MQ6` and `MQ7` variants have 4 MiB. For a two-wire connection, replace `--transport jtag` with `--transport cjtag`.

```sh
probex-gdbserver --device GD32VW553HMQ7 --probe any --transport jtag --clock-hz 1000000
```

Link the image for main Flash at `0x08000000`. Each explicit erase covers complete 4 KiB pages. Bytes in those pages omitted from the download become `0xFF`. Open the ELF in RISC-V GDB and [allow time for erase and verification](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Remote-Configuration.html).

```gdb
set remotetimeout 3600
target remote 127.0.0.1:3333
monitor reset halt
load
monitor reset run
```

For a breakpoint in main Flash, use a hardware trigger such as `hbreak main`.

### PSoC 6 Cortex-M4

Build with the `cortex-m` feature and select the built-in PSoC 6 Cortex-M4 profile. GDB `load` programs main Flash through the CM0+ ROM service, then halts Cortex-M4 for debugging in the same session.

```sh
probex-gdbserver --probe "$PROBEX_SERIAL" --device CY8C624ABZI-S2D44 \
  --vendor 'Infineon (Cypress)' --processor Cortex-M4 --ap 2 \
  --transport swd --clock-hz 30000000
```

After connecting with an Arm GDB client, use `set mem inaccessible-by-default off` to access SRAM outside the reported Flash memory map.

The Cortex-M server checks for an immediate stop after continue, then polls at a nominal 2 ms interval while running.

For the CY8C624ABZI-S2D44 DAP + IOSS chain, replace `--transport swd` with `--transport arm-jtag --bypass-ir-bits 18` to download over JTAG. Select `--processor CM0+ --ap 1` for the M0+. The loader reconnects over JTAG after its programming reset. Route P6.4/5 to SWJ before connecting. If the application assigns these pins to UART on normal boot, restore the SWJ routing over SWD before reconnecting JTAG.

---

## Command-Line Options

| Option | Default | Description |
|---|---|---|
| `--device <NAME>` (alias `--board`) | None | Target board name or unambiguous part number |
| `--list-probes` | — | List USB handles and serials without attaching to a target |
| `--probe-info` | — | Print JSON capabilities, WCH rates and recommendations for `--probe` and exit. Once attached, use `monitor info` for actual Hz, chip ID and clock tables. |
| `--non-interactive` | Off | Report missing settings without prompting in an IDE |
| `--list-devices` | — | Print supported targets and their default interfaces, then exit |
| `--daemon` | `auto` | `auto`, `required`, `off`, [Linux socket](../../docs/Linux-Daemon.md) |
| `--probe <SELECTOR>` | `any` | `tcp://HOST:PORT` for Ethernet, or a serial number, `BUS:ADDR` handle or `any` for a single USB probe |
| `--transport <WIRE>` | Board default | Physical interface: `jtag`, `cjtag`, `wch-sdi`, `wch-rvswd` for RISC-V/WCH (plus `jtag4_wire`, `cjtag2_wire_oscan1`, `wch_sdi`, `wch_rvswd`), and `swd` or `arm-jtag` for Arm Cortex-M |
| `--clock-hz <HZ>` | From configuration | Decimal Hz, `auto` or `0`. Nonzero WCH values must match an advertised rate. |
| `--port <PORT>` | `3333` | TCP port GDB connects to |
| `--bind <ADDR>` | `127.0.0.1` | Listen address. **Security note**: RSP carries no authentication; only bind a routable address on trusted networks |
| `--hart <N>` | `0` | Initial active RISC-V hart index (must be included in `--harts` if both are given) |
| `--harts <LIST>` | All board harts | Comma-separated RISC-V hart indexes (e.g. `0,1`). Multi-hart targets disable software breakpoints automatically because memory is shared across harts |
| `--script <PATH>` | Built-in script | Custom `.hpscript` target initialization file (conflicts with `--no-script`) |
| `--no-script` | Off | Disable the board's built-in initialization script |
| `--bypass-ir-bits <N>` | Catalog default (STM32F1 `5`), fallback `0` | Arm JTAG only. IR length of the extra TAP in BYPASS (0–28). Use 18 for the PSoC 6 DAP + IOSS chain. |
| `--ap <N>` | Catalog profile | Cortex-M MEM-AP index (cannot be combined with `--harts`) |
| `--processor <NAME>` | None | Processor name for multi-core Cortex-M targets (cannot be combined with `--harts`) |
| `--vendor <NAME>` | None | Vendor filter when the bundled Cortex-M catalog has duplicate part names |
| `--dfp <PATH>` | None | Local CMSIS device pack (`.pack` / `.pdsc`) for a Cortex-M part |
| `--flash-breakpoints <file.json>` | Off | Enable Flash software breakpoints for bundled Cortex-M devices. Conflicts with `--dfp` and `--no-flash`. |
| `--flash-base <HEX>` | Profile default | Select a Cortex-M Flash bank by hex start address with `0x` (conflicts with `--no-flash`) |
| `--no-flash` | Off | Disable built-in Flash programming for RISC-V or Cortex-M |

> To inspect the clock frequencies supported by a single USB probe before launching, run `probex-cli --probe any probe-info`.

---

## Connecting with GDB

Load your target ELF in RISC-V GDB and connect to the listening port:

```gdb
riscv64-unknown-elf-gdb build/demo.elf
(gdb) target remote 127.0.0.1:3333
(gdb) monitor status
(gdb) load
(gdb) info registers
(gdb) break main
(gdb) continue
```

- On boards with Flashloader support, `load` automatically erases affected sectors, writes the program, and prepares the target to debug.

---

## RISC-V stop replies

When GDB Server connects directly to the probe, it can include RV32 registers in stop replies if it is the only event subscriber and there is no `AfterHalt` hook. On capable JTAG and cJTAG probes the runtime checks each hart separately. `WAIT_STOP_SNAPSHOT` observes the selected RV32 hart. A switch first uses `SELECT_HART`, whose reply already reports running status. All-stop still reports the hart that hit and halts its peers. For snapshot sessions, a successful ordinary resume triggers an immediate stop check. Subsequent running polls use a 2 ms interval plus scheduling and wire time.

When the snapshot PC matches the stop, the RSP `T` reply includes available `sp`, `ra`, `s0`, `a0` and `a1` using the register numbers from the target description. Explicit `p` and `g` requests still read live registers. Brokered events and sessions with an `AfterHalt` hook retain ordinary stop replies.

An extension-aware RV32 client in all-stop mode can select hart 1 with `Hg2` and send `qProbeXContext:2` after receiving `OK`. The thread ID is the hart number plus one, in hexadecimal. The reply starts with `thread:2;` followed by 48 hex digits for one live batch of `pc, ra, sp, s0, a0, a1`, each a little-endian 32-bit value. A mismatched selection returns `E01` without reading the other hart.

## Arm Cortex-M Mode

**Flash software breakpoints consume erase cycles.** For supported bundled devices, pass `--flash-breakpoints ./board.json` or enter the backup path on the Desktop GDB page. Use a new file per board in a private writable directory. Select the bank with `--flash-base` if needed. GDB may select hardware breakpoints for read-only Flash. Even with `set breakpoint auto-hw off`, the client may refuse to send `Z0`.

In the selected code region, `Z0` and `z0` update the requested points. On continue, the server groups edits by sector, checks the target, saves the originals and installs Thumb BKPT instructions. On halt or disconnect it attempts to restore and verify the original bytes. If a crash leaves a `.json` or `.pending` file, retain it and inspect the target and firmware before continuing. The server does not automatically replay stale backups. `Z1` always uses hardware.

By default, on probes advertising both native point actions, `Z0` and `Z1` use FPB. `Z2`, `Z3` and `Z4` request DWT write, read and access watchpoints respectively. Use an aligned power-of-two byte range supported by the target. The server removes points by token on clear or disconnect. Older probes retain direct FPB programming and report watchpoints as unsupported. A successful monitor reset invalidates cached handles. An unavailable point type returns an empty RSP reply. Cleanup errors still propagate.

For a unique owned DWT match, continue and single-step report `T05watch`, `T05rwatch` or `T05awatch` with the watched base address. Ambiguous or missing evidence falls back to `S05`. The server releases its points before `vFlashDone` starts programming. Reinstall them after loading.

Pass `--transport swd` or `--transport arm-jtag` to debug and flash Arm Cortex-M devices:

```sh
# List Cortex-M devices (optionally include a local --dfp pack)
probex-gdbserver --transport swd --list-devices

# Start listening for STM32F030C6 over SWD
probex-gdbserver --transport swd --device STM32F030C6 --probe any --clock-hz 1000000
```

Attach from `arm-none-eabi-gdb`:

```gdb
arm-none-eabi-gdb build/app.elf
(gdb) target remote 127.0.0.1:3333
(gdb) load
(gdb) monitor status
(gdb) break main
(gdb) continue
```

- On multi-core Cortex-M parts, select a single core using `--ap` or `--processor` rather than `--harts`. Pass `--flash-base 0x...` to target a specific Flash bank, or `--no-flash` for attach-only debugging.

---

## Supported `monitor` Commands

Use these commands inside GDB (`monitor ...`). Commands are **case-sensitive** and limited to this fixed set of 7:

| Command | Behavior |
|---|---|
| `monitor reset halt` | Reset the target and leave it halted immediately for debugging |
| `monitor reset run` | Reset the target and let it run freely |
| `monitor reset init` | Run the initialization sequence defined by the active `.hpscript` |
| `monitor reset <profile>` | Execute a named reset profile declared by the board or script |
| `monitor status` | Show full target state including the reason for the last stop |
| `monitor info` | Show probe identity, firmware version, session state, and active transport speed |
| `monitor last-error` | Print the full last backend error message verbatim for troubleshooting |

---

## Board Initialization Scripts (`.hpscript`)

Boards such as `HPM6E00EVK` ship with a qualified built-in initialization script loaded automatically on connect:

- Pass `--script custom.hpscript` to use your own attach/reset/Flash hooks;
- Pass `--no-script` to skip built-in board hooks altogether;
- See the [Board Initialization Script Guide](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.md) ([简体中文](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.zh-CN.md)) for syntax rules and `probex-target:` header examples.

---

## Troubleshooting

- **USB interface busy**: Another frontend (`ProbeX Desktop`, `probex-cli`, or `probex-mcp`) is holding the probe. Close or disconnect it before connecting GDB.
- **Unexpected error on `load` or step**: Run `monitor last-error` in GDB to inspect the exact reason returned by the server.
- **Software breakpoints rejected on multi-hart launch**: When driving multiple harts via `--harts`, use hardware breakpoints (`hbreak`) instead of software `break` patches.
