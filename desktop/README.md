# ProbeX Desktop User Guide

[English](README.md) | [简体中文](README.zh-CN.md) · [← Host Tools](../README.md)

**ProbeX Desktop** (`probex-desktop`) connects to probes over USB or TCP on Windows, macOS and Linux. Use it for MCU programming, GDB, RTT, inspection, live sampling and MCP configuration. UART (CDC) uses local serial ports. The standalone `probex-spi-programmer` and `probex-fpga-programmer` applications each have their own USB probe list.

Use **About** in any of the three apps to view or copy the bundle version. Run `probex-desktop --version`, `probex-spi-programmer --version` or `probex-fpga-programmer --version` to check it without opening a window or connecting to a probe.

**ProbeX Lite boards** share a USB product name. Select the probe by serial number. Desktop reads the firmware profile to show HSLink Pro (J1) or akaLink Lite (J103) wiring. SPI programming requires a compatible SPI 1.3 tunnel and instance 0. SPI NOR support alone does not enable FPGA configuration GPIO. Refresh after changing firmware.

On akaLink Lite, SN74LVC1T45 level shifters translate between the 3.3 V probe side and the target side supplied by VTref on J103.1 (1.7–5.0 V for debugging). The firmware advertises read-only Auto (`preset_mask=0x0020`, `supports_preset_config=false`). Target-side `io_mv` follows valid `vref_mv` readings. Older firmware reporting a fixed preset requires an update to advertise Auto.

## Linux desktop integration

The Linux archive includes menu entries for ProbeX Desktop, SPI NOR Programmer and FPGA Programmer. To install them, keep the bundle together and put the three executable names on the desktop session’s `PATH`, for example with symlinks in `/usr/bin`. Install the contents of `share/applications/` and `share/icons/hicolor/128x128/apps/` at the same paths under `/usr` or `~/.local`. Each launcher has its own icon name and uses the bundled ProbeX artwork. Unpacking the archive alone leaves the system menus unchanged.

All three apps first try `PROBEX_CJK_FONT` if set. Otherwise they use Fontconfig’s `fc-match` to find a Simplified Chinese font and its face in a collection. If the override or match is unusable, discovery continues through the remaining options, including common Noto and Droid font paths. On Arch Linux, install `fontconfig` and `noto-fonts-cjk` and restart the app. No wrapper script is needed for fonts.

## Desktop workspace

- **Command palette and split console.** Use **Ctrl+K** (**Cmd+K** on macOS) to search pages, actions, recent targets, and themes. The Help page lists the same shortcuts used by the app. The dock button in the top bar or **Ctrl+Backtick** (**Cmd+Backtick** on macOS) opens the resizable console below the current workspace. The dock and full console share the same RTT and UART sessions, buffer, and selected tab. Sidebar badges show background activity.
- **Direct Watch and AI View.** Direct Watch accepts 32-bit Arm and RISC-V ELF files and allows DWARF expressions such as `g_ctrl.pid.out` alongside raw RAM addresses. Select the RISC-V hart and use the target's JTAG or cJTAG configuration. Choose host polling if probe-timed capture is unavailable. On the plot, scroll to zoom, drag to pan, and double-click to follow live. Click a legend entry to hide its channel. Enable normalization to compare different units or enable cursors and click left or right to place A or B. Direct Watch can arm a single rising or falling edge with 30% pre-trigger history.
- **Inspector.** Choose a target and select its debug link and Hart or MEM-AP in Inspector. GDB Server shares these settings. In Inspector, enter a RAM address or load an ELF and enter a symbol. Read up to 64 KiB per page, choose a little-endian display width, compare snapshots, or export BIN and Intel HEX. Load or drop an SVD to inspect safe-to-read registers. Memory writes and supported SVD edits show the old and proposed value for confirmation, check the old value again, and read back the result. Arm MEM-AP register access in this view supports 32-bit registers and simple SWD/JTAG connections. An explicit SWD TARGETSEL map or full JTAG TAP chain requires GDB Server. SVD registers with read side effects or unsafe write semantics are excluded from those operations.
- **Projects and Watch & Flash.** Use **Open project…** or **Export project…** in Programmer or Settings. You can also drop a `.probex-project.json` file onto Desktop. Schema 1 stores the target, portable file paths, Programmer/GDB/RTT settings, command macros, and Direct Watch variables. Watch & Flash defaults to a notification. Enable automatic programming explicitly for the current image and probe. Changing the Flash bank, programming method or base address cancels queued programming and pauses automatic mode. Check the destination before enabling it again. Desktop debounces the file, checks its CRC32, stages a verified copy, and pauses automatic programming after a failure or an emergency stop. Projects also store the sampling rate, method and explicit architecture, hart and MEM-AP choices. Missing choices use target defaults. The file size limit is 1 MiB.
- **RTT and UART logs.** ANSI SGR colors appear inline. Use the search controls to jump between matches, and the row context menu to copy a line, selected rows, or matching rows. **Record…** streams raw received bytes to disk independently of the visible log capacity. The **Commands** menu stores up to 12 text or hexadecimal macros with optional text line endings.

These screenshots show the current applications with simulated USB and ProbeX Ethernet devices. Addresses, voltages, clocks, capabilities, images and traces are examples. Check what your own firmware reports.

---

## Quick Start & Navigation

1. Launch ProbeX Desktop. **Debugger** lists local USB probes by default. Switch to **TCP** here or in the top probe menu.
2. Select a USB device or [connect a network probe](#tcp-connection-and-lan-discovery). Check the probe and address under **Connection & firmware** before choosing the target and debug interface.
3. **Switch tasks**: Use the collapsible left sidebar to switch between workflows. The top bar shows the selected probe, VTref when available, the target, and AI status.
   - **Debugger** shows probe status, voltage controls, LED brightness and interactive pinouts.
   - **Programmer** programs MCUs and boards, imports device packs and watches firmware files.
   - **GDB Server** configures the debug connection and shows the CPU memory map, an offline SVD summary and server events.
   - **Consoles** provides SEGGER RTT and UART (CDC) interactive terminals, both with Raw TCP, Telnet and Unix PTY (`termios`) bridges.
   - **Live View** displays local Arm and RISC-V samples or dashboards published by an AI agent.
   - **Inspector** reads memory and SVD registers, compares snapshots and confirms supported writes.
   - **AI Control** manages MCP access, approvals, collaboration and daemon diagnostics.
   - **Settings** manages projects, language, theme and the system title bar.
   - **Help** lists shortcuts and common workflows. **About** lists components and licenses.

   External flash & programmable logic workflows run in two dedicated standalone GUI executables (shared workspace directory: `cargo build --locked --bins`):
   - **`probex-spi-programmer`**: Dedicated SPI NOR Flash utility (preferences persisted separately in `spi-programmer.json`).
   - **`probex-fpga-programmer`**: Dedicated FPGA Board Programmer & Vivado XVC server (preferences persisted separately in `fpga-programmer.json`).

---

## 1. Debugger & Interactive Pinout

### TCP connection and LAN discovery

For ProbeX WiFi or ProbeX Ethernet, make sure your computer can reach the probe’s network. Connect to a known address or look for probes on a local subnet.

- **Known address** — Select **TCP**, enter `192.168.11.30`, a resolvable DHCP hostname such as `probex-abcdef`, or `tcp://192.168.11.30:7799` and press Enter or click **Connect**. The default port is `7799`. For a custom port, enter `host:port` with a port from 1 to 65535.
- **Find probes** — Click **Scan LAN** to check TCP `7799` on **All interfaces** in parallel. Results appear in one list. You can connect while scanning or click **Stop** to keep the results so far. To limit discovery to one adapter, select it under **Interface / subnet**. Click **Refresh** after changing networks.
- **Scan limits** — Desktop checks the local `/24` on each IPv4 network, using the actual subnet if it is smaller. An adapter at `10.23.4.20/8` covers only `10.23.4.0/24`. Across all interfaces, Desktop checks up to 1,024 addresses and stops starting new checks after 12 seconds. If you reach a limit, retry with one adapter. For probes outside the local range, enter their address directly.
- **Choose a result** — Desktop briefly handshakes with idle probes, reads the firmware profile and disconnects. The list shows **ProbeX WiFi** or **ProbeX Ethernet**. Confirmed probes with an unavailable or unknown profile appear as **ProbeX TCP**. Click **Connect** beside the correct address or select a discovered probe in the top probe menu.

![Two ProbeX Ethernet devices discovered on the selected IPv4 subnet](docs/screenshots/discovery.png)

Once connected, the top bar shows the probe model and address, and **Connection & firmware** shows the full endpoint. Click **Reconnect** to read the probe again. Desktop remembers the last successful address but starts in USB mode. Stop active tasks before choosing **Disconnect** or switching back to **USB**. Desktop restores the previous USB selection if available.

![ProbeX Ethernet firmware, interfaces and maintenance controls over TCP](docs/screenshots/ethernet.png)

Programmer, GDB Server, SEGGER RTT, Inspector and Direct Watch use the selected probe. Choose JTAG, cJTAG or SWD according to the target wiring. Use USB to update the probe itself. **Enter UF2 Bootloader…** is disabled over TCP. See [troubleshooting](../docs/USER-GUIDE.md#5-troubleshooting) if the connection fails.

### USB and probe information

In **USB** mode, select a local probe. If it is missing, use **Refresh probes** or the refresh button in the top bar. **Connection & firmware** shows the USB serial and VID:PID. Both modes show advertised interfaces and maximum clocks. Expand **Native debug primitives** to see the operations available for each architecture.

![HSLink Pro selected over USB with serial number and Pinout button](docs/screenshots/debugger.png)

- **Interactive Pinout**: On boards with a supported diagram, click **Pinout…** in the *Connection & firmware* card to open the wiring diagram for your probe board and highlight pins by interface or function (`JTAG`, `cJTAG`, `SWD`, `SDI`, `RVSWD`, `UART`, `SPI`, power, etc.) for quick bench checks.
- **Target Voltage & Level Presets**: Probes with voltage sensing and adjustable I/O (such as HSLink Pro) show the live **Target VTref** reading, level match status, supported voltage range, and VTref loss guard status. Pick a fixed voltage preset or **Follow VTref**, then click **Apply level**. A fixed I/O level requires confirmation. VTref refreshes while the probe is idle on the Debugger page.
- **Probe maintenance**: Click **USB Diagnostics** for firmware retry and watchdog counters. For probes with a UF2 bootloader, select **Enter UF2 Bootloader…** and confirm to reboot the probe into firmware-update mode.
- **Status LED Brightness**: On probes with adjustable status LEDs, drag the **Brightness** slider (`0%–100%`, where `0%` turns the LED off).

![Interactive Pinout](docs/screenshots/pinout.png)

![akaLink Lite J103 pinout for JTAG and SWD + VCOM](docs/akalink-pinout-en.png)

### Four-wire RISC-V JTAG chains

Use a probe with RISC-V tunnel 1.32 or a later 1.x version. Choose **Scan RISC-V JTAG chain** on the **Debugger** page to test the connection. TAPs appear in TDO-to-TDI order, starting with TAP 0 nearest TDO. The test releases the probe when it finishes. Programming, GDB, RTT, Inspector and Direct Watch perform discovery in their own sessions. You can start any of these operations without a separate scan.

- Desktop connects automatically to a single verified DTM that matches the target. If several DTMs respond, choose by TAP index, even when their IDCODEs match. TAPs without an IDCODE appear as BYPASS.
- When IR boundaries are ambiguous, check the device manual, BSDL or board documentation. Pick one of the displayed candidates (up to 12) or type comma-separated widths in TAP order, such as `5,8`. Click **Verify layout** to have the probe test the DTMs. Only verified TAPs matching the selected chip ID are enabled. The limit is 16 TAPs and 64 IR bits in total.
- For GD32VF103 and GD32VW553, Desktop checks the chip profile against both TAP IDs in order and the measured IR boundaries before automatically verifying `5,5`. Some HPMicro board profiles supply only the expected DTM ID, so discovery still determines the layout. Each new session verifies the chain again. Click **Cancel** or press **Esc** to stop the connection.
- Older probe firmware retains the previous connection flow. cJTAG, SWD and WCH interfaces skip this dialog.

### GD32VW553 offline preview

Choose the complete part marking in **Programmer** and **GDB Server**. For H and K packages, `IQ6` and `IQ7` have 2 MiB, while `MQ6` and `MQ7` have 4 MiB. GDB profiles map `GD32VW553H-EVAL` to `GD32VW553HMQ7` and `GD32VW553K-START` to `GD32VW553KMQ7`. Verify the physical marking. The shared DTM ID cannot establish density.

- Select four-wire JTAG or two-wire cJTAG. Start at 1 MHz with hart 0. Enable **Allow GDB load** for downloads and see the [GDB example](../crates/probex-gdbserver/README.md#gd32vw553-risc-v).
- Main Flash starts at `0x08000000`. Partial writes preserve and verify the rest of each 4 KiB page. An explicit GDB erase leaves unwritten bytes in erased pages at `0xFF`. Check the image address against the bootloader and NVDS partitions.
- The [bundled loader](../flashloader/gd32vw553/README.md) has passed offline tests. Hardware watchdog mode, read protection, protected destination pages, encryption and active offset mapping block programming. Physical timing, caches and resets remain unverified.

---

## 2. Chip Programmer

![ProbeX Desktop Programmer](docs/screenshots/programmer.png)

**Programmer** lets you flash either by **development board** or by **MCU / SoC part number**:

1. **Choose a target**: Search by vendor (English or Chinese name), series, MCU part number, or board name. Multi-core devices let you pick the target core; selecting a built-in development board automatically matches its core, Flash bank, and board programming profile.
   - Full board lists: [Development Boards Catalog](assets/development-boards.tsv)
2. **Select a firmware image**: Supports `.bin`, Intel HEX (`.hex`), and ELF / AXF (`.elf` / `.axf`).
   - `.bin` images accept a custom **BIN base address**;
   - `.elf` / `.axf` files are programmed automatically using the physical addresses of their load segments.
3. **Configure interface & initialization**:
   - Switch debug interfaces (SWD, JTAG, cJTAG, or WCH SDI / RVSWD) and debug/algorithm clocks as needed;
   - CH32V407VET6 and CH32X315 offer both WCH SDI and RVSWD. Connect SWCLK as well for RVSWD.
   - Expand the interfaces in debugger information for all 22 SDI references and 27 RVSWD clocks on PLUS RV72. Auto prefers 8 and 30 MHz respectively. GDB, Inspector and Programmer flag unsupported fixed values. Use Identify to check actual Hz and chip ID.
   - Matching `.hpscript` initialization scripts are selected automatically by device and core, or you can supply a custom `.hpscript`, export the bundled profile script, or load sequences from a local device pack.
4. **Check and program the image** — Click **Check image** to validate the file and address ranges locally. The Flash map shows image coverage separately from the selected operation range. Use **Connect / Read ID** to check the target. Confirm the probe, target and address before clicking **Program & Verify** to write and read back the data.
5. **After programming** you can copy the log. On success, choose **Reset & Run…**, **Dock RTT**, **Dock UART** or **Open GDB**. To stop an active transfer, click **Cancel** and wait for the current operation to reach a cancellation point before closing the window. Press **Esc** to dismiss a finished transfer. Successful automatic runs show a notification and keep watching. Cancellation also pauses automatic mode.

The target picker keeps the five most recently used targets. Search and use **↑**, **↓**, and **Enter** to select a result. For a multicore target, choose its core before continuing. Press **Esc** to close the picker. Desktop remembers the firmware path, base address, debug clock, GDB port and script, SVD file, RTT ELF and scan range, and programming image paths by target. Drag firmware, target scripts, SVD files, device packs, or FPGA images into the matching page to fill the file selection.

**Target actions** provides connection and ID checks, Flash readback to a binary file, and reset and erase confirmations. Selecting a Flash bank fills in its base address and a 4 KiB range. Readback and erase show progress and accept cancellation between batches or sectors. Readback replaces the output file after the full range has been read. Erasing a range erases every sector that overlaps it. While a transfer is running, use **Cancel** and wait for cleanup before closing the window. HPM XPI accepts BIN, Intel HEX, and linked RISC-V ELF or AXF images. HEX and ELF addresses must fall within the selected board's declared XPI banks. Close the erase or reset prompt before opening or dropping a project. Changing the probe, target or bank invalidates pending confirmation.

### Built-In Catalog & External Device Pack Import

- **Out-of-the-box coverage**: Built-in algorithms and profiles cover HPMicro, ST (STM32), NXP (i.MX RT / MCX / LPC / Kinetis), Renesas (RA), GigaDevice (GD32 / GD32VF), WCH (CH32), Nordic (nRF), Infineon (PSoC 6), ArteryTek, NSING, XHSC, and more.
- **Import a device pack**: For unlisted Cortex-M parts or extra flash regions (such as external QSPI or Data Flash), expand **Import a device pack** to load a local CMSIS `.pack`, vendor `.zip`, unpacked `.pdsc`, standalone `.flm`, or J-Link device XML. Imported packs are remembered by source path and reloaded automatically on the next launch.

---

## 3. GDB Server

**Cortex-M Flash software breakpoints** require **Allow GDB load**, a bundled FLM bank and a new private `.json` path under **Flash Z0 backup**. Leave it blank for hardware breakpoints. Continue and halt can rewrite Flash. Check [supported devices and recovery](../docs/flash-support.md) first.

![ProbeX Desktop GDB Server](docs/screenshots/gdb-server.png)

Start a local GDB server in a few clicks for GDB CLI, VS Code, or CLion:

- **Network probes** — Select the TCP probe on **Debugger** first. Connect your GDB client to the listener shown here (default `127.0.0.1:3333`). Port `7799` on the probe speaks the ProbeX protocol.
- **Visual configuration**: Pick your vendor, board, or MCU and target core. The app fills in the default initialization script and supported debug interfaces (defaulting to the highest stable clock supported by your probe, or lower it manually).
- Click **Start server** to see the listening address, then **Copy command** to paste the connection command into GDB. The page includes a CPU memory map and a filterable event log.
- **Inspect SVD** loads a local file and lists peripherals, base addresses and register counts without reading the target. **Inspector** uses the same file for register and field access. Stop GDB Server before reading the same probe in Inspector.
- **Direct flashing via GDB (`load`)**: Check **Allow GDB load** so running `load` in GDB triggers erase, program, and verify with a live **Flash program & verify** progress dialog. `monitor reset halt` and `monitor reset init` are also supported.
- For a single RISC-V hart, GDB `detach` clears breakpoints and resumes execution. Closing the connection or stopping the server preserves the current run state.
- For CY8C624ABZI-S2D44 downloads over Arm JTAG, route P6.4/5 to SWJ and set BYPASS IR bits to 18 in GDB Server before selecting main Flash. Restore SWJ routing before reconnecting if the application switches these pins to UART at boot.

On HPM6E00EVK with both harts already available, select four-wire JTAG and Hart 0, then enable **Attach both harts on one port**. This mode skips startup scripts, disables GDB `load`, and presents the harts as threads 1 and 2. Use `info threads` and `thread 2` in GDB. Clients supporting [`qProbeXContext`](../crates/probex-gdbserver/README.md) can batch-read six registers of the selected hart in all-stop mode.

### Inspect memory and peripherals

![Inspector with the shared RTT console docked](docs/screenshots/dock.png)

Select **Inspector → Memory**, set the debug link, and enter an address or open an ELF and enter a symbol. **Read** takes a snapshot. Read the same region again to compare changes. In **Peripherals (SVD)**, select a register to inspect its fields. If Desktop is connected to an external daemon, complete Human verification before writing. Successful readback clears submitted fields so a later edit does not repeat a W1C or W0C command. A regular refresh preserves pending edits.

---

## 4. SEGGER RTT Terminal & Bridges

For Arm JTAG, set **BYPASS IR bits** to the IR length of the extra TAP. Use 18 for the PSoC 6 DAP + IOSS chain and 0 for a single TAP.

![ProbeX Desktop SEGGER RTT](docs/screenshots/rtt.png)

Open **Consoles → SEGGER RTT** for **Arm (SWD / JTAG)** and **RISC-V (JTAG / cJTAG)** targets, or choose **Generic target** to specify memory access settings manually for unlisted chips.
The selected target is shared with **Programmer**, **Inspector** and **GDB Server**, so changing an HPM5100EVK, PSoC 6, or other catalog target in any of those pages immediately updates the RTT architecture, RAM range, core, and interface.

- **Locate the RTT control block**:
  - **From ELF…**: Point to the linked ELF/AXF file matching the firmware running on the target (retaining symbols) to resolve `_SEGGER_RTT` or `SEGGER_RTT` automatically with no external ELF tools needed;
  - **Specify address…**: Enter the control block address directly. If loading the ELF fails, you can still specify an address or scan RAM.
  - **Memory scan**: When symbols are unavailable, specify a RAM start address and range to scan for the control block.
- **Built-in terminal & external bridges**: The integrated terminal handles common cursor, carriage-return, and clear-screen sequences. You can also start local **Raw TCP**, **Telnet**, and **Unix PTY** bridges to attach `nc`, `telnet`, PuTTY, or serial tools to the same RTT stream.

An active bridge or PTY owns terminal input. Both the log and terminal support filtering, timestamps, hex display, and raw log export. In Log mode, press **Enter** to send with the selected line ending. When the built-in RTT terminal has focus and owns input, **Ctrl+C** sends 0x03 and **Ctrl+D** sends 0x04. On macOS use **Cmd+C** to copy.

### UART (CDC)

This page uses serial ports detected by the operating system. Selecting a TCP probe does not create a local CDC port. The TCP / Telnet bridges forward an existing RTT or UART console session.

Open **Consoles → UART (CDC)**. Desktop highlights serial ports associated with the selected probe by USB serial number or reported USB location. Select a standard baud preset (9600 through 3000000) or enter a custom rate, configure serial `termios` framing (`5–8` data bits, `N/O/E` parity, `1/2` stop bits, and `None` / `XON/XOFF` / `RTS/CTS` flow control), then choose **Connect**. Desktop supports both **Log** and interactive **Terminal** modes (sending Enter `CR`/`LF`/`CRLF`, Backspace `DEL`/`BS`, arrow/navigation keys, `Esc`, and `Ctrl+A`–`Ctrl+Z` directly when focused, with optional **Local echo**), **RTS** / **DTR** toggles, a 250 ms **Break** signal, timestamps, hex display, text filtering, raw log export, and lossless streaming recording. On the standalone Console page, you can also attach a **TCP / Telnet bridge** or a Unix **Local PTY** to expose the live CDC-UART stream directly to local `termios` tools (`minicom`, `picocom`, `screen`, `pyserial`) while keeping Desktop logging and recording active. On exit, Desktop waits for the UART reader to finish before flushing the recording. Stop the sender first if you need the complete stream.

---

## 5. Standalone SPI NOR Programmer (`probex-spi-programmer`)

![ProbeX Desktop SPI NOR](docs/screenshots/spi-nor.png)

Launch `probex-spi-programmer` directly (a standalone native workbench) and connect an SPI-capable ProbeX probe to an external SPI NOR flash chip to read, erase, and program it without an MCU in between:

- **Auto-identification**: Read the chip's **JEDEC ID** and **SFDP** table to match candidate models and inspect capacity, page size, erase sector size, address width, and voltage range (nominal supply and separate VIO are shown independently).
- **Part search & generic SFDP programming**: Search the catalog by vendor, model, or JEDEC ID, or program unlisted SFDP-compliant chips directly using generic 3-byte or 4-byte addressing modes with read-back verification.
- **Status register options**: On supported parts (such as W25Q128JV), toggle **QE (Quad Enable)** and configure **Block Protection** bits directly from the UI.

---

## 6. Standalone FPGA Programmer & Vivado XVC (`probex-fpga-programmer`)

Launch `probex-fpga-programmer` directly (a standalone native workbench with **`Board programming`** and **`Vivado XVC`** tabs in the header bar):

### Board Programming

- **Broad FPGA coverage**: Supports popular development boards across AMD/Xilinx (Artix-7, Kintex-7, Spartan, Zynq, etc.), Gowin, Lattice, Efinix, Anlogic, Intel/Altera, Cologne Chip GateMate, and Renesas ForgeFPGA.
- **Clear operation & format guidance**: Search by board name or FPGA part to see supported actions—**volatile loading (SRAM)** or **persistent programming (Flash)**—along with the required cable interface (JTAG or SPI) and file formats (`.bit`, `.bin`, `.fs`, `.svf`, `.hex`, etc.).
- **Wiring & isolation tips**: For boards with onboard FTDI or configuration controllers, the card shows relevant wiring/isolation reminders (such as isolating the onboard programmer or matching target I/O voltage) and boot slot selection.

For JTAG board programming, `probex-fpga-programmer` looks for the packaged `openFPGALoader` backend. A plain `cargo build --bins` only builds the Rust executables; see the [bundle builder](tools/build_all_in_one.py) to package the backend and its resources.

### Vivado XVC

![Vivado XVC listener settings](docs/screenshots/fpga.png)

Start the built-in **Vivado XVC** server (default `127.0.0.1` with configurable max TCK clock) and connect directly from Xilinx Vivado Hardware Manager via **Add Xilinx Virtual Cable (XVC)**—no extra drivers or third-party bridge tools required.

---

## 7. AI Control & Managed `probexd`

On Unix, Desktop can act as the Human approval client for the shared daemon. Windows uses the in-process runtime. Unix builds also fall back to the in-process runtime when a daemon connection cannot be established.

- To use a managed daemon, place `probexd` next to Desktop or set `PROBEX_PROBEXD` to its executable path. Desktop checks the child and peer PIDs during startup.
- If an external `probexd` already owns the endpoint, Desktop refuses to silently trust it and shows a red warning with the kernel PID, executable path, and command line. The operator can enter the daemon's TTY Human challenge or confirm a verified terminate-and-restart-as-managed action.
- Pending Agent approvals are rendered as typed cards with risk, summary, and parameters. `Allow once` and `Deny` are sent back through PXD1; the UI never trusts an Agent-supplied approval scope.
- The task manager schedules exclusive work by probe. USB enumeration and MCP checks can run during an exclusive task. The AI menu includes the read-only lock, Human control, emergency stop, and the activity drawer.
- Blocked approvals from an unverified external daemon appear in a non-blocking warning. **Verify…** opens the challenge field in AI Control. Verified approval dialogs show the time remaining.
- Live `ViewBatch` samples are rendered natively on the **Live View** page. `ViewCreated` is treated as a composable dashboard: `number`, `gauge`, `progress`, `bars`, `status`, `table`, `trend`, `waveform`, `digital`, `xy`, `timeline`, `events`, `call_stack` and `exception` widgets are laid out from `view.rows`, with per-widget signal bindings, units, configured ranges and labelled axes. Trace spans and debug snapshots can accompany the sample batch for event timelines, DTC/freeze-frame details and call stacks. The global toolbar provides live/pause, time-window presets, zoom and left/right pan controls. Both MCP `t_ms/values` batches and simple `time_ms/value` demo samples are accepted.

### Local Direct Watch

![Direct Watch with a RISC-V target](docs/screenshots/live-view.png)

1. Open **Live View → Direct Watch**. Load a 32-bit Arm or RISC-V ELF with debug symbols, reuse the Programmer ELF, or enter a RAM address and scalar type. Choose up to eight variables. Switching targets clears the previous capture, ELF, variables and Hart or MEM-AP selection.
2. Select the MEM-AP for Arm or the hart for RISC-V. **Probe-timed sampling** accepts 4–5000 Hz on supported Arm SWD and RISC-V JTAG/cJTAG links. **Host polling** accepts 4–100 Hz and also works with Arm JTAG. The actual rate depends on the probe, link and variables. Arm JTAG uses the configured bypass IR bit count. Use GDB Server for explicit JTAG TAP chains or SWD TARGETSEL maps.
3. Adjust **Time window** from 2 ms to 60 s. The buffer retains up to 8192 samples. **Pause** freezes the view while capture continues. Use **Single** for an edge trigger or **Export CSV…** to save the retained samples. New samples can overwrite the oldest data while paused. Stop capture to review a fixed snapshot.

### Optional embedded MCP listener

The optional in-process Streamable HTTP MCP listener is disabled by default:

```sh
cargo build --locked --features embedded-mcp-http
```

In **AI Control → Connect an AI assistant (MCP) → Embedded HTTP (Optional)**, choose a local port (default `8765`, range 1024–65535) and optionally enable a Bearer token. The listener uses `127.0.0.1` and the path `/mcp`. Builds without this feature still support external `probex-mcp` over stdio.

---

## 8. AI Assistant Integration (MCP)

![ProbeX Desktop AI assistant integration](docs/screenshots/mcp.png)

The **Connect an AI assistant (MCP)** card inside **AI Control** configures `probex-mcp` for Claude Code, Cursor, Codex, Antigravity, and other MCP-compatible AI assistants:

1. Select a probe in the toolbar and choose the `probex-mcp` executable. The stdio preview passes that selection as `--probe`, for example `tcp://192.168.11.30:7799`. With no selection it uses `any`, which matches a single local USB probe.
2. Review **Configuration preview** and click **Copy configuration** to paste it into your AI client. Copy it again after changing the probe address.
3. **Test connection** checks the local MCP handshake and tool catalog. To check the network probe itself, call `probex_probe_discover` with `{"action":"status","probe":"tcp://192.168.11.30:7799"}`.

The embedded HTTP server defaults to `any`. For Ethernet, pass the `probe` address explicitly when querying a probe or calling `probex_session_open`. See the [MCP Ethernet example](../crates/probex-mcp/README.md#probex-ethernet).

---

## 9. Language & Appearance Settings

![ProbeX Desktop Settings](docs/screenshots/settings.png)

Open **Settings** at any time to customize the workspace:

- **Language**: Switch live between **English** and **简体中文** (on Linux, if Chinese is disabled because no CJK font was detected, install a system CJK font or set `PROBEX_CJK_FONT` and restart).
- **Project** lets you open or export a project file. **Use system title bar** switches to native window controls.
- **Appearance**: Preview and switch between 5 built-in themes—**Warm white**, **Graphite**, **Navy**, **Forest**, and **High contrast**.

---

## Third-Party Notices

Bundled offline device catalogs and algorithms follow their respective open-source licenses:
- FPGA programming backend & device tables: [assets/fpga/NOTICE.txt](assets/fpga/NOTICE.txt)
- Flashloaders & device catalogs: [assets/pyocd-NOTICE.txt](assets/pyocd-NOTICE.txt) · [assets/spi-nor-NOTICE.txt](assets/spi-nor-NOTICE.txt)
