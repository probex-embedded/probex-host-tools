# ProbeX Host Tools — Developer & Hardware Reference Notes

[English](DEVELOPER-NOTES.md) | [简体中文](DEVELOPER-NOTES.zh-CN.md) · [← Back to Host Tools](../README.md)

This document collects release packaging rules, board-specific hardware notes, low-level debug protocol details, HIL bench commands, and runtime lifecycle notes moved out of the root [README](../README.md).

---

## 1. CI, Release Packaging & Versioning

- **CI workflow**: Pull requests run tests on all four runners. Pushes to `main` and manual runs also build, extract, verify, and upload Actions artifacts. Pushing a version tag beginning with `v` and a digit (such as `v1.2.3`) publishes a GitHub Release with `SHA256SUMS` only after all four jobs pass. Tags containing a hyphen produce prereleases.
- **Version derivation**:
  - Bundles built on `main` use the nearest reachable Git tag starting with `v` and a digit, without the leading `v`, plus the 12-character commit ID (e.g. `0.2.1+661a8aab384f`). Use a full checkout with tags for local packaging.
  - Tagged releases use only the tag version (e.g. `v1.2.3-rc.1` → `1.2.3-rc.1`).
  - Other branch bundles use the Desktop version. Direct Cargo builds use each crate's own version. The third-party `openFPGALoader` helper keeps its upstream version.
- **Consistency check**: The top-level `BUILD-INFO.json` version, the About screens in Desktop and both standalone programmers, and each ProbeX executable's `--version` share this value. Packaging verifies each executable and blocks publication on a mismatch.

---

## 2. Board & Target Hardware Notes

### ProbeX Ethernet

- `firmware.profile_id = 7` identifies `hpm5e00evk`. `probex-transport-native` resolves `tcp://HOST:PORT` without USB enumeration. `probexd` keys network probes by URI. Different hostnames, IPs and a USB serial can refer to one device, so use the same URI across clients.
- [Desktop discovery](../desktop/src/app/tcp/lan.rs) checks TCP `7799` on all active IPv4 interfaces by default or on one selected interface. It skips local addresses, limits each subnet to the local `/24` or smaller and takes one address per interface per round. Up to 32 workers share 1,024 checks and a 12-second deadline for starting new checks. Manual connections are independent of discovery and can use other ports.
- From `desktop/`, run `cargo test --locked --bin probex-desktop tcp` to check address parsing, USB/TCP switching, protocol replies and UI behavior. Hardware tests are ignored by default. To check a known, idle ProbeX Ethernet, substitute its IP in `PROBEX_TCP_HIL=tcp://192.168.11.30:7799 cargo test --locked --bin probex-desktop desktop_tcp_inspect -- --ignored`.

### ProbeX Lite Family & akaLink Lite Level Shifters

- **ProbeX Lite** is a USB product family. Check `firmware.profile_id` in `probe-info` for the board (`3` for HSLink Pro v1.2.1, `6` for akaLink Lite). Use the connected firmware's tunnel list and per-instance capabilities to decide which operations are available.
- On **akaLink Lite**, SN74LVC1T45 level shifters translate between the 3.3 V probe side and the target side supplied by `VTref` on `J103.1` (1.7–5.0 V for debugging). The firmware advertises read-only Auto (`preset_mask=0x0020`, `supports_preset_config=false`). Target-side `io_mv` follows valid `vref_mv` readings. Older firmware reporting a fixed preset requires an update to advertise Auto.

### CH32X315 and CH32V407VET6 Debugging (`wch-sdi` / `wch-rvswd`)

- Both targets support `wch-sdi` and `wch-rvswd`. If the first RVSWD attach returns an I/O fault, the host checks the interface and chip ID over SDI before switching to RVSWD. When supported, the host selects 8 MHz for the SDI handoff and uses the same reference on return. Normal release restores SDI only if this session switched protocols.
- `core-info` reports trigger capabilities by chip and core identity. The tested V407 supports execution breakpoints and data watchpoints; only execution breakpoints are enabled on the tested X315. Both boards passed halted RTT echo tests. See the [CLI guide](../cli/README.md).
- All four frontends require an exact nonzero WCH clock. Direct runtime callers keep floor selection under the requested ceiling by default and can opt into exact matching with `SessionConfig.exact_wch_clock`. After discovery, `clock_hz` reports the probe setting and `wch` carries identity, requested and recommended rates, and the SDI handoff reference if used.
- [WCH core families](WCH-cores.md) lists 53 series from WCH's chart. Catalog labels do not change detected debug capabilities.

---

## 3. Native Debugging & Breakpoint Context

- **Shared operation model**: Cortex-M and RV32 share operation names for status, stop snapshots, run control, hardware points, and receipt lookup. Check the negotiated profile before using extensions. Old JSON names remain readable. Use matching client and daemon builds for guarded stepping and point queries.
- **MCP stop & breakpoint context**: In a RISC-V session, request `context="brief"` or `context="fault"` on `probex_core_control` to get stopped registers in the same tool call. Bind a matching ELF with `probex_symbols_load` and select `context="breakpoint"` for a stop reason, source lines, call stack, parameters, local variables, and selected globals. Request caller scopes with `callers`, expand nested values with `name.**`, and enable explicit pointer reads only within `pointer_ranges`.
- **Firmware primitives (`STOP_SNAPSHOT`, `DM_READV`, `DM_WALK`, `WAIT_STOP_SNAPSHOT`)**:
  - RV32 breakpoint context requires probe support for `STOP_SNAPSHOT` and `DM_READV`. JTAG, cJTAG, WCH SDI, and RVSWD share DM commands. Check `probe_native_operations` in `core-info --json`. Older WCH firmware retains the base debug commands.
  - DWARF rules limit stack prefetching. With `DM_WALK`, the probe follows up to three pointer hops within declared RAM ranges and a byte budget.
  - For the currently selected hart with verified RV32 width (including in a multi-hart session), `WAIT_STOP_SNAPSHOT` (`0x3E`, bit 63) returns registers and authorized stack pairs in the USB exchange that detects the halt. Repeated requests can include a bounded pointer walk when registers and stack pairs match. Each capture reads fresh target data.
- **GDBServer multi-hart context**: After switching RV32 harts, clients can use the [GDBServer `qProbeXContext` extension](../crates/probex-gdbserver/README.md) to read six live registers in one request.

---

## 4. RISC-V Primitive Reads, JTAG/cJTAG Batching & HIL Benchmarks

### TAP Resynchronization & Dual-Mode Handoff

- For compatibility with older probes, initial four-wire JTAG discovery retries once after a TAP synchronization if `GET_INTERFACE_INFO` returns `IO_FAULT` or `VERSION_MISMATCH` and the raw JTAG tunnel is available. A second failure is reported to the caller.
- On an initial RISC-V four-wire JTAG discovery `IoFault`, probes with a raw JTAG tunnel receive 24 clocks to resynchronize the TAP before one more discovery attempt. This does not reset the CPU.
- On a dual-mode RISC-V target supporting 30 MHz cJTAG and 100 kHz / 30 MHz JTAG, run the following from `./` with exclusive access to the probe. The test checks the first IDCODE read after each handoff without host recovery:

```sh
PROBEX_HIL_PROBE='YOUR_PROBE_SERIAL' cargo test --manifest-path third_party/probex-backend/Cargo.toml --locked -p probex-transport-native --test session_sampler_hil cjtag_to_jtag_first_read_hil -- --ignored
```

- The CLI, shell, and scripts support [`primitive-read`](../cli/README.md#primitive-read) over direct USB with `--daemon off`.

### Packed Primitive Reads & OScan1 Windowing

- **Primitive read packing**: Use `UsbTransport::exchange_primitive_reads` for independent `DMCONTROL`, `DMSTATUS`, hart status, GPR, DPC, and DCSR reads. It packs up to 16 tagged requests into at most 504 bytes per OUT transfer and checks each response in order. Halt the hart before register reads. Hart status can acknowledge a pending reset. Requests in one window may all execute if one fails. Keep dependent operations and writes on the scalar path.
- **OScan1 packed windows**: Pass the independent OScan1 scans currently ready to `Session::cjtag_execute_packed_window`. The host validates the entire list first (1–256 cycles per scan). An empty list does nothing. Direct USB sends one scan immediately, packs two or three into one OUT, and admits up to four at a time for longer lists, replacing two after two replies. No call waits for more work. The host checks each tag in order and drains pending replies on a firmware refusal. Up to three later scans may already execute. End the list at a dependency and check the reply before issuing the next scan. `Session::cjtag_execute_packed_pair` remains available for exactly two independent scans.
- **OScan1 reply pairing**: Direct USB negotiates OScan1 reply pairing with `HELLO` bit 0. When supported, two independent responses may share one IN transfer. Legacy probes and transports that do not request pairing continue to use separate replies. The host still verifies every tag, status, and cycle count.
- **Linux USB IN pooling**: On Linux, the shared USB transport posts four bulk IN transfers when opening the probe. The independent `nusb-events` thread delivers completed buffers and rearms IN from a bounded pool. Periodic capture still selects a depth of 64. The caller verifies tags and checks OUT completion. This keeps the receive path active while the caller is descheduled, though it cannot guarantee a host response deadline.

### HPM5100 Bench Examples

- **Primitive latency**: On an HPM5100 bench, run `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example primitive_latency -- BUS:ADDR` from `./` with the probe ID. The default is 50 MHz JTAG; append `cjtag 30000000` for 30 MHz OScan1. The example temporarily halts a running hart, checks replies, restores the run state, and reports window latency and requests per second separately.
- **SBA word write latency**: On the reserved HPM5100EVK fixture, `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example sba_word_latency -- BUS:ADDR BUILD_UTC NEW_OUTPUT_DIR 8192 --allow-scratch` measures individual 25 MHz JTAG writes through `Session::write_memory_via`. The example temporarily halts hart 0 and overwrites one word at `0x011B0000`. Each write is read back outside the timed interval; it restores the word, verifies registers, and restores the initial run state. Output includes `ns.json` in acquisition order after 64 warmups.
- **OScan1 pair/window trend**: On the HPM5100 fixture, run `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example oscan_pairs -- BUS:ADDR BUILD_UTC --trend --auto` with the probe ID and firmware UTC build timestamp. This compares serial and automatic scheduling over groups of 1, 2, 3, 4, 5, 9, and 12 scans at every advertised OScan1 frequency (each JSON time covers the entire group in nanoseconds). The example temporarily halts hart 0, checks its registers, and restores its run state. Use `--trend` alone to compare serial and paired submissions or `--trend --window` for the three-way comparison over 12 scans.

---

## 5. `RuntimeClient` Session Lifecycle & Cancellation

- Frontends use `RuntimeClient` to access USB and TCP probes in process or through the local daemon. `open_target` covers memory and register access. Use `open_cortex_wire` for Cortex scripts, `open_riscv_flash` for loader-backed programming and erase, and `open_spi_port` or `open_jtag_port` for queued transfers. Call `finish()` on target and RISC-V flash sessions to report cleanup errors; early returns also trigger cleanup. GDB uses `open_riscv_target` to keep its lease through multi-hart setup and deferred discovery.
- Desktop cancels individual tasks cooperatively. Queued SPI and JTAG transfers stop submitting new packets and drain outstanding replies. Emergency Stop also sends cancellation requests for the shared daemon connection.
- In daemon mode, normal detach releases only the calling client's leases; the last lease closes the engine. If target restoration fails while the engine is still available, use the session ID to retry `detach(session, false)`. A lost engine requires a new attach.
