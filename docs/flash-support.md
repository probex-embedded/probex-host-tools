# Device support, Flash algorithms and software breakpoints

[简体中文](flash-support.zh-CN.md)

## Check a target

1. Run `probex-gdbserver --transport swd --list-devices` to check the vendor, device, core and processor. Enable the `cortex-m` feature when building the CLI and GDB server from source.
2. Find the part in the [bank inventory](cortex-debug-flash.tsv). Check its AP, bank, start address, capacity and program page size. Several algorithms can share an address. Erase sectors can differ in size from program pages.
3. Check the [breakpoint inventory](flm-audit/flashloader.tsv) for a candidate bank or a reason for exclusion. Some devices support programming but cannot safely rewrite Flash during debugging.

## Cortex-M catalog

**7,193 device or processor records across 22 vendor labels** have at least one loadable algorithm, with **8,086 bank bindings**. A multicore device can appear several times. Hashing the code loaded into RAM gives 386 distinct digests. The archive contains 7,021 raw bank records and 483 FLM files. The runtime catalog also merges board definitions.

The last three columns show one candidate per record from Insight’s offline review. `dedicated` uses a special algorithm or NVMC, `download` can try the selected bank’s loader, and `blocked` has no eligible path. The AP, target state, protection, work RAM and GDB bank selection can further restrict use. These counts describe catalog coverage, not hardware qualification.

| Vendor label | Records | Bank bindings | Dedicated | Download | Blocked |
|---|---:|---:|---:|---:|---:|
| STMicroelectronics | 3,606 | 4,040 | 876 | 2,717 | 13 |
| NXP | 1,224 | 1,616 | 18 | 1,192 | 14 |
| Silicon Labs | 646 | 646 | 0 | 646 | 0 |
| ArteryTek | 378 | 378 | 76 | 302 | 0 |
| GigaDevice | 375 | 387 | 136 | 239 | 0 |
| Cypress | 222 | 222 | 0 | 222 | 0 |
| Microchip | 185 | 185 | 0 | 185 | 0 |
| NSING | 183 | 183 | 0 | 183 | 0 |
| Toshiba | 130 | 130 | 0 | 127 | 3 |
| Renesas | 85 | 140 | 0 | 71 | 14 |
| Texas Instruments | 71 | 71 | 0 | 71 | 0 |
| XHSC | 30 | 30 | 0 | 30 | 0 |
| Nordic Semiconductor | 20 | 20 | 4 | 16 | 0 |
| SONiX | 15 | 15 | 0 | 15 | 0 |
| AirM2M | 5 | 5 | 0 | 5 | 0 |
| Analog Devices (Maxim) | 5 | 5 | 0 | 1 | 4 |
| Maxim | 4 | 4 | 0 | 4 | 0 |
| WCH | 4 | 4 | 0 | 4 | 0 |
| Infineon (Cypress) | 2 | 2 | 0 | 2 | 0 |
| Analog Devices | 1 | 1 | 0 | 1 | 0 |
| RaspberryPi | 1 | 1 | 0 | 1 | 0 |
| Nuvoton | 1 | 1 | 0 | 1 | 0 |
| **Total** | **7,193** | **8,086** | **1,110** | **6,035** | **48** |

## Pico 2

For a 4 MiB Pico 2 use SWD and AP0. The backend pauses core 1 for Flash operations and preserves its previous run state. Stop DMA and reserve 8 KiB at 0x20070000. Select `--device Pico2-RP2350` in CLI and GDBServer. In an Arm SWD session with a `cortex-m-bundled` MCP build, call `probex_flash` with `action=program` and `device=Pico2-RP2350`. No DFP is required. Use secure privileged thread mode with core 0 halted for Flash points.
In a CLI shell or run file use `break 0x10200004 --flash` and `unbreak 0x10200004` at a valid instruction boundary.
For MCP use `probex_breakpoints` with `kind=software`, `device=Pico2-RP2350`, an address and `set_bp` or `clear_bp`. Permit the complete affected sector.
CLI and MCP direct sessions (`--daemon off`) support multiple points within and across sectors. After a hit, CLI, MCP and GDBServer check the core capabilities, debug state, live BKPT and saved instruction. Host simulation covers eligible Thumb operations including IT blocks, selected DSP instructions and guarded SRAM transfers. STRB and STRH use exact-width writes with readback. Only safe, relocatable instructions may fall back to execution in reserved RAM. Otherwise the debugger restores the sector, steps once and reinserts the breakpoint. Sector restoration and point edits consume Flash erase cycles. Normal detach restores the original sector. A failed restoration retains a JSON backup in the temporary directory.
GDBServer uses `--flash-breakpoints` and a new JSON path. Flash points rewrite 4 KiB sectors. Keep core 1 away from the patched instruction.

## Check an image before programming

This command checks the layout offline. Substitute an image built for the selected part.

```sh
probex-cli --transport swd --device STM32F401CCUx flash app.bin --base 0x08000000 --dry-run
```

ELF and Intel HEX carry addresses. Use `--base` for BIN. The CLI’s `--flash-bank` and the GDB server’s `--flash-base` lock selection to a bank by start address. Automatic selection can split adjacent regions. Sparse images may skip holes. If data crosses an unmapped gap, aliases the same physical bytes or matches conflicting algorithms, check the linker script, AP and bank. Offline checks cannot confirm live protection settings.

## Cortex-M Flash software breakpoints

In a direct CLI or MCP session, edit all software points while halted. The list reflects the requested addresses immediately. The next step or resume applies the combined patch for each changed sector. A loader failure can therefore surface on step or resume. Clearing every point before first execution cancels the pending patch without writing Flash. Removing the last point from an armed sector restores it immediately. Keep execution under the same session until restoration completes. Running between edits or stepping over an instruction that requires hardware fallback can cause additional writes.

Hardware breakpoints are the default. To enable software breakpoints, start the server in a private writable directory with a new backup path per board.

```sh
probex-gdbserver --transport swd --device nRF52840_xxAA --probe any --flash-breakpoints ./board.json
```

Use `any` with a single probe. Specify a serial number if several probes are connected. In Desktop, enable **Allow GDB load**, select a bundled FLM bank and enter a **Flash Z0 backup** path. Leave it blank to disable patching. The CLI shell’s `break` still uses FPB.

GDB may select hardware breakpoints for read-only Flash. Even with `set breakpoint auto-hw off`, the client may refuse to send `Z0`. In an isolated test session after `load`, run `set remote software-breakpoint-packet on`, `delete mem` and `mem START END rw` before disabling auto-hw and setting breakpoints. Substitute the backed-up test range with an exclusive end address. This replaces the GDB memory map. Avoid downloads and direct Flash writes until you run `delete breakpoints` and `mem auto` before detaching.

In the selected code area, `Z0` and `z0` update the requested points. `Z1` retains hardware behavior. Before continuing, the server checks the target, backs up whole sectors, groups edits by sector and writes Thumb BKPT instructions. It attempts to restore and verify the original bytes on halt or disconnect. Reinstall points after `load`.

On Cortex-M, the server temporarily removes its own DWT watchpoints while patching or restoring Flash and reinstalls them afterward. External trace settings can still block Flash operations. If watchpoint removal or reinstallation fails, the server ends the session to avoid resuming without the requested watchpoints.

**Installation and restoration consume erase cycles.** Generic download algorithms may affect clocks or watchdogs and may lack a unique device ID check. If a power loss, disconnect or verification failure leaves a `.json` or `.pending` file, keep it and check the board, firmware and sector contents before resuming. The server does not replay stale journals automatically. Protect backups because they contain original firmware bytes.

## HPM XPI

The [XPI1 configuration](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/xpi-secondary.json) covers `hpm6300evk`, `hpm6750evk`, `hpm6750evk2`, `hpm6750evkmini`. The 32 MiB window at `0x90000000` describes address space. Confirm the second Flash chip’s wiring and capacity. HPM XPI accepts BIN, ELF/AXF and HEX/IHEX. Sparse images spanning XPI controllers are planned by address. Multiple write ranges require verification.

A single-hart GDB session can set software breakpoints in existing XPI code before `load`. The server selects a unique bank from the board profile and breakpoint address. **Installing and clearing points rewrites NOR Flash.** Start the server with `--no-flash` to disable XPI patching. Clear Flash software breakpoints before switching controllers.

Consecutive XPI software breakpoint requests (`Z0`, `z0`) are grouped by erase sector. An `OK` acknowledges the request. The server commits changes before processing the next command of another type, including a hardware breakpoint, continue or step. Removing the last requested point commits removals immediately. A failed commit returns `E01` and blocks execution. Use `monitor last-error` to inspect the failure. Detach discards pending additions and restores installed points in one batch.

[HPM5100EVK and STM32F103ZET6 hardware regression report (Chinese)](hil-hpm5100-stm32f103-20261221.md)

## Inventory sources

The breakpoint paths come from ProbeX Insight `a8f4ba1`. Reproduce the bank inventory from the repository root with the commands below. See the [page review](flm-audit/page-debug-review.tsv), [STM32 sector review](stm32-sector-admission.tsv) and [algorithm notices](dfp-flash-NOTICE.txt).

```sh
PROBEX_PATCH_AUDIT="$PWD/banks.tsv" cargo test --locked -p probex-cortex --all-features audit_debug_loaders
cmp banks.tsv docs/cortex-debug-flash.tsv
```

## Unexpected server exit

If the server terminates while a Flash breakpoint is installed, the patched instruction can remain on the board. Keep the target halted and preserve the recovery record and original firmware. Verify the board identity and affected sectors before using a board-specific recovery procedure. HPM XPI recovery blocks execution when a transaction remains pending. Automatic restoration is disabled because global reset cannot guarantee that every hart stays halted. Verify the restored sectors before resuming. See the [dual-board test report](hil-hpm5100-stm32f103-20261221.md).
