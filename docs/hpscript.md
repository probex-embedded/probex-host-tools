# ProbeX Script Language (`.hpscript`) User Guide

[English](hpscript.md) | [简体中文](hpscript.zh-CN.md) · [← Back to Host Tools](../README.md)

`.hpscript` is the **safe, resource-bounded, device-independent** C-like target initialization and lifecycle scripting engine embedded in ProbeX Host Tools (implemented in [`third_party/probex-backend/crates/probex-script`](../third_party/probex-backend/crates/probex-script/)). Scripts run inside an in-memory pure-Rust interpreter—they are **never** compiled to or executed as native machine code, and require no external OpenOCD Tcl interpreter or native shared libraries.

With `.hpscript`, you can customize target attach, reset, halt/resume, flash programming, and memory access hooks to configure clocks and peripherals, bind HPM XPI NOR flash parameters, expose custom CSRs, release secondary cores, or run custom Arm Cortex-M DP/AP attach sequences.

---

## Table of Contents

1. [Supported Tools & Bundled Scripts](#1-supported-tools--bundled-scripts)
2. [Quick Start & Loading](#2-quick-start--loading)
3. [Lifecycle Hooks & Execution Order](#3-lifecycle-hooks--execution-order)
4. [Language Syntax & Semantics](#4-language-syntax--semantics)
5. [Built-in `PROBEX_*` API Reference](#5-built-in-probex_-api-reference)
6. [Sandbox & Safety Budgets](#6-sandbox--safety-budgets)
7. [Practical Examples](#7-practical-examples)
8. [Offline Verification & Troubleshooting](#8-offline-verification--troubleshooting)

---

## 1. Supported Tools & Bundled Scripts

| Tool / Crate | Target Architectures | Script Usage |
|---|---|---|
| **`probex-gdbserver`** | RISC-V (HPMicro, etc.), Arm Cortex-M | Load target initialization, reset, XPI flash setup, CSR exposure, and memory/flash hooks via `--script` |
| **`probex-desktop`** | RISC-V, Arm Cortex-M | Pick or drag-and-drop `.hpscript` files in the **Programmer** and **GDB Server** pages; export device profile `.hpscript` templates; copy `PROBEX_ConfigureFlash(...)` snippets from the HPM XPI panel |
| **`probex-cortex`** | Arm Cortex-M | Execute user-authored attach/flash scripts or `.hpscript` sequences translated from CMSIS-Pack DFP Debug Sequences |

Bundled script resources in this repository:

- **Composed HPMicro Target Scripts (recommended reference)**: [`third_party/probex-backend/crates/probex-script/board/scripts/targets/`](../third_party/probex-backend/crates/probex-script/board/scripts/targets/) (27 Board + SoC composed scripts)
- **Board-Level HPMicro Scripts & Manifest**: [`third_party/probex-backend/crates/probex-script/board/scripts/`](../third_party/probex-backend/crates/probex-script/board/scripts/) ([README](../third_party/probex-backend/crates/probex-script/board/scripts/README.md))
- **Built-in API Declarations**: [`third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript`](../third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript) (all built-ins are predeclared automatically; copy-paste only if desired for reference)
- **Arm Cortex-M Examples & Device Scripts**: [`desktop/examples/cortex-m-attach.hpscript`](../desktop/examples/cortex-m-attach.hpscript), [`desktop/tools/scripts/`](../desktop/tools/scripts/)

---

## 2. Quick Start & Loading

### 2.1 File Requirements

- **Extension**: Must use the `.hpscript` file extension.
- **Encoding & Size**: Valid UTF-8 text, maximum **`256 KiB` (`262,144` bytes)**.
- **Strict Preflight**: Full syntax, type, symbol, and API signature checks run before acquiring any probe lease—even inside unreachable/dead branches.

### 2.2 Target Declaration Header (`// probex-target:`)

To launch `probex-gdbserver` with `--script` alone, add a target declaration in the leading comment block at the top of the file:

```c
// probex-target: hpm6p00evk jtag 1000000
```

Format:

```text
// probex-target: <DEVICE> [<TRANSPORT> [<CLOCK_HZ>]]
```

- **`DEVICE`**: A catalog board name or unambiguous part number (e.g., `hpm6p00evk`, `HPM5151`).
- **`TRANSPORT`** (optional): Debug interface (e.g., `jtag`, `cjtag`, `swd`).
- **`CLOCK_HZ`** (optional): Target clock frequency in Hz (unsigned 32-bit integer, e.g., `1000000`, `25000000`).
- **Rules & Precedence**:
  - Must appear in the leading blank/comment (`//`) lines of the file, at most once (duplicates fail preflight).
  - CLI `--transport` and `--clock-hz` override the script's defaults.
  - If `--device` is also passed on the CLI, both must resolve to the same board/device.
  - Unmodified bundled HPM scripts automatically select their matching catalog board even without a header line.
  - For `hpm6e00evk`, `probex-gdbserver` automatically loads its bundled target script unless `--no-script` is passed.

### 2.3 Using with `probex-gdbserver`

```sh
# 1. Script with // probex-target: header
probex-gdbserver --script ./my-board.hpscript

# 2. Explicit device, interface, clock, and script (RISC-V / HPMicro)
probex-gdbserver \
  --device hpm6p00evk \
  --hart 0 \
  --harts 0 \
  --transport jtag \
  --clock-hz 25000000 \
  --script ./third_party/probex-backend/crates/probex-script/board/scripts/targets/hpm6p00evk.hpscript

# 3. Arm Cortex-M custom attach script
probex-gdbserver \
  --transport swd \
  --device STM32F030C6 \
  --clock-hz 4000000 \
  --script ./desktop/examples/cortex-m-attach.hpscript

# 4. Disable automatic bundled script (e.g. hpm6e00evk)
probex-gdbserver --device hpm6e00evk --no-script
```

Once listening, the server prints `target remote HOST:PORT`. Hooks execute when a GDB client connects; running `monitor reset init` in GDB invokes `PROBEX_ResetInit()`.

### 2.4 Using with `probex-desktop`

- **Programmer Page**: Select an **Optional `.hpscript` / Device profile `.hpscript`** in Advanced options, or drag and drop a `.hpscript` file onto the window. You can also click **Export profile `.hpscript`** to save a starting template for the selected device.
- **GDB Server Page**: Set **Optional `.hpscript` override** (or drag and drop a `.hpscript` file). If your script references auxiliary CMSIS DFP files, configure the auxiliary DFP folder in the same panel.
- **HPM XPI Helper**: Copy ready-to-use `PROBEX_ConfigureFlash(...)` calls directly from the HPM XPI configuration panel into `SetupTarget` or `HandleBeforeFlashProg`.

---

## 3. Lifecycle Hooks & Execution Order

All lifecycle hooks must follow these rules:
- **Return Type**: `int` (`I32`). Returning **`>= 0` indicates success**; returning **`< 0` aborts** the current operation with an error.
- **Parameters**: `(void)` (0 arguments), except the 4 memory access hooks which accept 3 32-bit integer arguments (`U32` or `int`).
- **Optional**: Implement only the hooks you need; undefined hooks are safely skipped.

### 3.1 RISC-V (`probex-gdbserver`) Hooks

On the first GDB client connection, the typical execution sequence is:

```text
InitEMU → ConfigTargetSettings → [Attach Probe Session] → InitTarget → [CPU Discovery] → SetupTarget → AfterHalt
```

| Phase | Hook Signature | Timing & Constraints |
|---|---|---|
| Pre-attach | `int InitEMU(void)` | Runs before probe attach; **target communication forbidden** |
| Pre-attach | `int ConfigTargetSettings(void)` | Runs before probe attach; **only hook allowed** to call `PROBEX_ExposeCSR` and `PROBEX_DeclareFlashBank`; **target communication forbidden** |
| Attach | `int InitTarget(void)` | Runs after probe attach, before CPU discovery; JTAG/DMI/`PROBEX_TIF_SetSpeed`/`PROBEX_SYS_Sleep` allowed; **`PROBEX_MEM_*` forbidden** |
| Attach | `int SetupTarget(void)` | Primary post-discovery initialization (`PROBEX_ConfigureFlash(...)`, clocks, reset) |
| Reset | `int BeforeResetTarget(void)` | Runs immediately before target reset |
| Reset | `int ResetTarget(void)` | Custom reset sequence (**overrides default reset**); must leave target halted |
| Reset | `int AfterResetTarget(void)` | Runs immediately after reset; must leave target halted |
| Reset | `int PROBEX_ResetInit(void)` | Triggered by GDB `monitor reset init` (extra clock/SDRAM init) |
| Execution | `int AfterHalt(void)` | Runs after target halts |
| Execution | `int BeforeGo(void)` | Runs immediately before resume (`continue` / `step`) |
| Execution | `int OnDisconnectTarget(void)` | Runs before releasing the session on client disconnect |
| Flash | `int HandleBeforeFlashProg(void)` | Runs before `vFlashDone` programming; requires halted target |
| Flash | `int HandleAfterFlashProg(void)` | Runs after flash programming (also attempted on error cleanup); requires halted target |
| Memory | `int HandleBeforeMemAccessRead(U32 addr, U32 len, U32 flags)` | Runs before GDB memory read; requires halted target; **`PROBEX_MEM_*` forbidden** |
| Memory | `int HandleAfterMemAccessRead(U32 addr, U32 len, U32 flags)` | Runs after GDB memory read; requires halted target; **`PROBEX_MEM_*` forbidden** |
| Memory | `int HandleBeforeMemAccessWrite(U32 addr, U32 len, U32 flags)` | Runs before GDB memory write; requires halted target; **`PROBEX_MEM_*` forbidden** |
| Memory | `int HandleAfterMemAccessWrite(U32 addr, U32 len, U32 flags)` | Runs after GDB memory write; requires halted target; **`PROBEX_MEM_*` forbidden** |

### 3.2 Arm Cortex-M (`probex-cortex` / `probex-gdbserver --transport swd`) Hooks

Typical execution order during Cortex-M programming and GDB attach:

```text
[DfpConfigureLink] → InitEMU → ConfigTargetSettings → [SWD/JTAG Link or DfpDebugPortSetup]
  → InitTarget → [DP Power-Up or DfpDebugPortStart] → SetupTarget
  → [ResetTarget] → AfterHalt → HandleBeforeFlashProg → [Program] → HandleAfterFlashProg → OnDisconnectTarget
```

- **User-facing hooks**:
  - `InitEMU(void)`, `ConfigTargetSettings(void)`: Pre-attach script state setup.
  - `InitTarget(void)`: Runs after SWD/JTAG link establishment and before DP power-up / MEM-AP access. Ideal for vendor `PROBEX_ARM_DPRead/Write`, `PROBEX_ARM_APRead/Write`, or wake sequences.
  - `SetupTarget(void)`: Runs after DP power-up. Safe to switch AP (`PROBEX_ARM_SelectAP`) and access memory (`PROBEX_MEM_ReadU32/WriteU32`).
  - `ResetTarget(void)`: Custom reset sequence.
  - `AfterHalt(void)`: Post-halt hook.
  - `HandleBeforeFlashProg(void)` / `HandleAfterFlashProg(void)`: Pre/post flash programming setup and cleanup.
  - `OnDisconnectTarget(void)`: Cleanup before disconnect.
- **CMSIS DFP sequence hooks** (primarily generated by CMSIS-Pack DFP translation):
  - `DfpConfigureLink(void)`, `DfpDebugPortSetup(void)`, `DfpDebugPortStart(void)`, `DfpFlashInit(void)`, `DfpFlashUninit(void)`, `DfpFlashEraseSector(void)`, `DfpFlashProgramPage(void)`.

---

## 4. Language Syntax & Semantics

`.hpscript` implements a strict, deterministic subset of C.

### 4.1 Lexical Rules

- **Comments**: Line comments (`// ...`) and block comments (`/* ... */`, non-nesting).
- **Identifiers**: ASCII letters or `_`, followed by ASCII alphanumerics or `_`; reserved keywords are rejected.
- **Integer Literals**:
  - Decimal (`123`), hexadecimal (`0x1A2B` / `0X1a2b`), octal (`0755`).
  - Suffixes: `u`/`U`, `l`/`L` (unsigned 32-bit), and `ull`/`ULL` (unsigned 64-bit `U64`).
  - Literals without `ULL` must fit in 32-bit unsigned range (`0xFFFFFFFF`).
- **String Literals**: Double-quoted strings supporting `\n`, `\r`, `\t`, `\\`, and `\"` (other escapes are rejected).

### 4.2 Types & Pointers

| Type Keywords | Width & Signedness | `sizeof` | Notes |
|---|---|---|---|
| `void` | — | N/A | Only for helper return types or empty `(void)` parameter lists; no `void` variables or `void *` |
| `I8` / `char` | 8-bit signed | 1 | `char` is signed 8-bit |
| `U8` / `unsigned char` | 8-bit unsigned | 1 | Byte buffers and fills |
| `I16` / `short` | 16-bit signed | 2 | |
| `U16` / `unsigned short` | 16-bit unsigned | 2 | |
| `I32` / `int` / `long` | 32-bit signed | 4 | Required return type for all hooks |
| `U32` / `unsigned` / `unsigned int` / `unsigned long` | 32-bit unsigned | 4 | Standard type for addresses and register values |
| `U64` | 64-bit unsigned | 8 | Used with `...ULL` literals and DFP APIs |
| `enum Tag` / anonymous `enum` | 32-bit (`I32` or `U32`) | 4 | Uses `U32` if any enumerator exceeds `i32::MAX` |
| Single-level pointers | 32-bit virtual address | 4 | `T *`, `const T *`, `T *const`, `const char *` (`T` is 8/16/32-bit integer) |
| Fixed-size arrays | `1..1024` elements | `N * sizeof(T)` | No arrays of pointers; supports `char s[] = "abc";` string initialization |

- **Pointer & `const` Safety**:
  - Supports address-of (`&x`, `&arr[i]`), dereference (`*p`), indexing (`p[i]`), and pointer arithmetic (`p + n`, `p1 - p2`).
  - Dropping `const` via assignment or cast is rejected at preflight.
  - Dereferencing a pointer to an exited automatic local variable fails at runtime (`expired`).
  - Implicit integer-to-pointer conversions are forbidden (null pointer constant `0` is allowed).

### 4.3 Storage Duration & Scope

- **Global variables**: Declared at file scope; persist across hooks for the entire debug session.
- **`static` local variables**: Declared with `static` inside a function/block; initialized once and persist across hooks. Initializers must be compile-time constant expressions or static-storage addresses.
- **Automatic local variables**: Block-scoped, default-initialized to `0`, destroyed upon leaving their block.
- **Enums**: Follow lexical block scoping; enumerator values must be 32-bit compile-time integer constant expressions.

### 4.4 Operators & Precedence (Highest to Lowest)

| Precedence | Operators | Notes |
|---|---|---|
| 1 (Highest) | `()`, `[]`, postfix `++`/`--` | Calls, indexing, postfix inc/dec |
| 2 | prefix `++`/`--`, unary `+` `-` `!` `~` `*` `&`, `(type)`, `sizeof(...)` | Unary ops, casts, unevaluated `sizeof` |
| 3 | `*` `/` `%` | Division/modulo by zero fails at runtime |
| 4 | `+` `-` | Arithmetic and pointer arithmetic |
| 5 | `<<` `>>` | Bit shifts |
| 6 | `<` `<=` `>` `>=` | Relational |
| 7 | `==` `!=` | Equality |
| 8 | `&` | Bitwise AND |
| 9 | `^` | Bitwise XOR |
| 10 | `\|` | Bitwise OR |
| 11 | `&&` | Short-circuit logical AND |
| 12 | `\|\|` | Short-circuit logical OR |
| 13 | `?:` | Ternary conditional (right-associative) |
| 14 (Lowest) | `=` `+=` `-=` `*=` `/=` `%=` `&=` `\|=` `^=` `<<=` `>>=` | Assignment & compound assignment (right-associative) |

### 4.5 Control Flow & Functions

- **Branching**: `if`/`else`, `switch`/`case`/`default` (supports fallthrough; `case` labels must be unique compile-time constants; skipped local declarations reserve storage without running initializers).
- **Loops**: `for`, `while`, `do`/`while`, `break`, `continue`.
- **Functions**: Custom helper functions (`void` or scalar/pointer return), forward prototypes, and bounded recursion (up to 64 levels).

### 4.6 Preflight Checks & Unsupported C Features

Preflight rejects the following before touching hardware (even inside dead branches):
- Undefined variables/functions or incompatible `PROBEX_*` prototypes;
- Redefining any built-in `PROBEX_*` function;
- Calls using the `JLINK_*` prefix;
- Legacy trace hooks (`OnTrace*`, `SWO_*`, `StartETM`/`StopETM`, `StartTPIU`, `StartTMC`, `StartPTM`, `StartTF`, `StartETB`, `StartSTM`, `StartNTRACE*`, etc.).

**Unsupported C features**:
- Preprocessor directives (`#include`, `#define`, `#ifdef`, etc.) — use `enum { ... };` or `const` variables instead;
- `struct`, `union`, `typedef`, `goto`, `volatile`, `extern`, floating-point types, VLAs, multidimensional arrays, and external FFI.

---

## 5. Built-in `PROBEX_*` API Reference

All built-in APIs live in the `PROBEX_` namespace and are **predeclared automatically** (no `#include` needed). See [`third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript`](../third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript) for copyable C prototypes.

> **Error Return Conventions**:
> - On the RISC-V host, `PROBEX_RISCV_DMI_*` returns negative status codes on failure (`-1` general error, `-2` timeout, `-3` exception/abort/`io_fault`); `PROBEX_MEM_Write*`, `PROBEX_MEM_Preserve/Restore/Fill`, and `PROBEX_TARGET_Halt/IsHalted` return `-1` on failure; other APIs abort the hook immediately with an error message.
> - On the Arm Cortex-M host, API failures generally abort the hook immediately with an error message.

### 5.1 Memory Access & Scratch Buffers

| Signature | Host | Description |
|---|---|---|
| `U8 PROBEX_MEM_ReadU8(U32 address)` | RISC-V | Read 8-bit target memory |
| `U16 PROBEX_MEM_ReadU16(U32 address)` | RISC-V | Read 16-bit target memory |
| `U32 PROBEX_MEM_ReadU32(U32 address)` | RISC-V / Cortex-M | Read 32-bit target memory (Cortex-M requires `address % 4 == 0`) |
| `int PROBEX_MEM_WriteU8(U32 address, U8 value)` | RISC-V | Write 8-bit target memory |
| `int PROBEX_MEM_WriteU16(U32 address, U16 value)` | RISC-V | Write 16-bit target memory |
| `int PROBEX_MEM_WriteU32(U32 address, U32 value)` | RISC-V / Cortex-M | Write 32-bit target memory (Cortex-M requires `address % 4 == 0`) |
| `int PROBEX_MEM_Preserve(U32 address, U32 bytes)` | RISC-V | Snapshot target RAM range and return a handle (**64 KiB** total per hook) |
| `int PROBEX_MEM_Restore(int handle)` | RISC-V | Restore snapshot from `PROBEX_MEM_Preserve` (valid for one hook, consumed on restore) |
| `int PROBEX_MEM_Fill(U32 address, U32 bytes, U8 value)` | RISC-V | Fill target RAM range with a constant byte (up to 64 KiB) |

> `PROBEX_MEM_*` calls are forbidden inside `HandleBeforeMemAccess*`, `HandleAfterMemAccess*`, `InitEMU`, `ConfigTargetSettings`, and (on RISC-V) `InitTarget`.

### 5.2 Target, Reset, Register & Hart Control

| Signature | Host | Description |
|---|---|---|
| `int PROBEX_TARGET_Halt(void)` | RISC-V / Cortex-M | Halt the active core/hart |
| `int PROBEX_TARGET_IsHalted(void)` | RISC-V / Cortex-M | Returns non-zero if the active core/hart is halted |
| `int PROBEX_ResetHalt(void)` | RISC-V | Assert NDM reset and verify halted state |
| `int PROBEX_SelectHart(U32 hart)` | RISC-V | Switch active hart (must be declared at attach) |
| `int PROBEX_Hart(void)` | RISC-V | Query active hart index |
| `int PROBEX_HartCount(void)` | RISC-V | Query declared hart count |
| `U32 PROBEX_ReadRegister(U32 number)` | RISC-V | Read register by GDB register number |
| `int PROBEX_WriteRegister(U32 number, U32 value)` | RISC-V | Write register by GDB register number |

### 5.3 JTAG & RISC-V DMI

| Signature | Host | Description |
|---|---|---|
| `int PROBEX_TIF_SetSpeed(U32 khz)` | RISC-V | Update JTAG/cJTAG clock speed under session lease (`1..100000` kHz) |
| `int PROBEX_JTAG_Reset(void)` | RISC-V | Drive 5 `TMS=1` clocks + Run-Test/Idle |
| `int PROBEX_JTAG_Write(U32 tms, U32 tdi, U32 bits)` | RISC-V | Shift `1..64` raw bits (LSB-first) |
| `int PROBEX_JTAG_WriteClocks(U32 bits)` | RISC-V | Emit `1..64` idle TCK cycles |
| `U32 PROBEX_JTAG_Transfer(U32 tms, U32 tdi, U32 bits)` | RISC-V | Raw scan returning captured TDO (`<= 32` bits recommended) |
| `U32 PROBEX_DMI_Read(U32 address)` | RISC-V | Direct single-word RISC-V DMI read |
| `int PROBEX_DMI_Write(U32 address, U32 value)` | RISC-V | Direct single-word RISC-V DMI write |
| `int PROBEX_RISCV_DMI_AutodetectDMISettings(void)` | RISC-V | Auto-detect DTM address bits and idle cycles |
| `int PROBEX_RISCV_DMI_SetDMISettings(U32 abits, U32 idle, U32 timeout_ms)` | RISC-V | Explicit DMI config (`abits`: `1..30`, `idle`: `0..255`, `timeout_ms`: `1..5000`) |
| `int PROBEX_RISCV_DMI_ClearState(int abort_pending)` | RISC-V | Clear sticky DMI error state (`abort_pending`: `0` or `1`) |
| `int PROBEX_RISCV_DMI_ReadReg(U32 address, U32 *output)` | RISC-V | Read DMI register into script pointer (`-1` / `-2` / `-3` on error) |
| `int PROBEX_RISCV_DMI_WriteReg(U32 address, U32 value)` | RISC-V | Write DMI register (`-1` / `-2` / `-3` on error) |
| `int PROBEX_RISCV_DMI_ReadRegMultiple(U32 address, U32 *output, U32 count)` | RISC-V | Repeated buffered DMI reads (buffer validated before hardware access) |
| `int PROBEX_RISCV_DMI_WriteRegMultiple(U32 address, const U32 *input, U32 count)` | RISC-V | Repeated buffered DMI writes |

### 5.4 Arm Cortex-M (SWD / DP / AP / nRESET)

| Signature | Host | Description |
|---|---|---|
| `U32 PROBEX_ARM_SwdConnect(void)` | Cortex-M (SWD) | Connect SWD link and return DP IDCODE |
| `U32 PROBEX_ARM_PowerUp(void)` | Cortex-M | Power up debug and system domains (`CSYSPWRUPREQ` / `CDBGPWRUPREQ`) |
| `U32 PROBEX_ARM_DPRead(U32 addr)` | Cortex-M | Read DP register (e.g., `0` = DPIDR, `4` = CTRL/STAT) |
| `int PROBEX_ARM_DPWrite(U32 addr, U32 value)` | Cortex-M | Write DP register |
| `U32 PROBEX_ARM_APRead(U32 ap, U32 addr)` | Cortex-M | Read AP register at `(ap, addr)` |
| `int PROBEX_ARM_APWrite(U32 ap, U32 addr, U32 value)` | Cortex-M | Write AP register at `(ap, addr)` |
| `int PROBEX_ARM_SelectAP(U32 ap)` | Cortex-M | Select default MEM-AP index for subsequent `PROBEX_MEM_*` calls |
| `int PROBEX_ARM_NReset(U32 op)` | Cortex-M | Control/query nRESET pin: `0` = query, `1` = assert, `2` = release |

### 5.5 Flash Configuration & CSR Exposure (RISC-V)

| Signature | Host & Phase | Description |
|---|---|---|
| `int PROBEX_ConfigureFlash(U32 base, U32 controller, [U32 header,] U32 opt0, U32 opt1)` | RISC-V (`SetupTarget` / `HandleBeforeFlashProg`) | Bind unified HPM XPI NOR flashloader parameters. Accepts 4 arguments (derives header as `opt1 == 0 ? 0xfcf90001 : 0xfcf90002`) or 5 arguments (explicit BootROM `header`) |
| `int PROBEX_DeclareFlashBank(U32 base, U32 bytes, U32 block_size)` | RISC-V (**`ConfigTargetSettings` only**) | Register custom GDB flash bank geometry (`bytes > 0`, `block_size > 0`, aligned, non-overlapping) |
| `int PROBEX_ExposeCSR(U32 csr_address)` | RISC-V (**`ConfigTargetSettings` only**) | Expose a 12-bit CSR (`0..4095`) in the GDB target description XML |

### 5.6 Time, Logging & Control

| Signature | Host | Description |
|---|---|---|
| `int PROBEX_GetTime(void)` | Both | Elapsed session/process time in milliseconds |
| `int PROBEX_SYS_Sleep(int milliseconds)` | Both | Bounded delay (RISC-V: `<= 5,000 ms`/call, `<= 10,000 ms`/hook; Cortex-M: `<= 1,000 ms`/call) |
| `int PROBEX_SYS_Report(const char *text)` | Both | Emit diagnostic message (`<= 1 MiB` total per hook) |
| `int PROBEX_SYS_Report1(const char *text, int value)` | Both | Emit diagnostic message followed by `value` formatted as hex (`0x...`) |
| `int PROBEX_Abort(int code)` | Both | Abort the current hook immediately with error code `code` |

### 5.7 Advanced: CMSIS-Pack DFP Sequence APIs (`PROBEX_DFP_*`)

When `probex-cortex` translates CMSIS-Pack `<sequences>` into `.hpscript`, it emits `PROBEX_DFP_*` bridge calls:
- **Low-level Access & Batching**: `PROBEX_DFP_Access`, `PROBEX_DFP_AccessEx`, `PROBEX_DFP_BatchBegin` / `BatchEnd` / `BatchValue`, `PROBEX_DFP_SwjSequence`, `PROBEX_DFP_JtagSequence`, `PROBEX_DFP_SwdTargetSelect`, `PROBEX_DFP_Pins`
- **Port & Session State**: `PROBEX_DFP_Protocol`, `PROBEX_DFP_Connection`, `PROBEX_DFP_JtagPort`, `PROBEX_DFP_DefaultPort`, `PROBEX_DFP_DefaultApV2`, `PROBEX_DFP_TimeUs`, `PROBEX_DFP_DelayUs`, `PROBEX_DFP_HookValue`
- **Buffers & Flash Algorithms**: `PROBEX_DFP_BufferSet` / `BufferGet` / `BufferSize` / `BufferRead` / `BufferWrite` / `BufferStreamIn` / `BufferStreamOut`, `PROBEX_DFP_FlashWriteBuffer`, `PROBEX_DFP_FlashLoadAlgorithm`
- **Interaction & Diagnostics**: `PROBEX_DFP_Message`, `PROBEX_DFP_Query`, `PROBEX_DFP_QueryValue`, `PROBEX_DFP_FilePathExists`, `PROBEX_DFP_RunApplication`, `PROBEX_DFP_RunPythonScript`, `PROBEX_DFP_Unsupported`

> For hand-written scripts, prefer the public APIs in Sections 5.1–5.6. `PROBEX_DFP_*` is primarily intended for CMSIS-Pack sequence translation and advanced porting.

---

## 6. Sandbox & Safety Budgets

| Resource | Hard Limit |
|---|---|
| Script file size | `256 KiB` (`262,144` bytes), `.hpscript` extension required |
| Instruction fuel per hook call | `100,000` interpreter steps |
| Wall-clock execution time per hook call | `15` seconds |
| Hardware/host API calls per hook call | `10,000` operations (RISC-V host) |
| `PROBEX_SYS_Sleep` | RISC-V: `<= 5,000 ms`/call, `<= 10,000 ms`/hook; Cortex-M: `<= 1,000 ms`/call |
| `PROBEX_MEM_Preserve` | `<= 64 KiB` total per hook |
| Array length | `1..1024` elements per array |
| Aggregate storage cells | `16,384` cells (and expanded symbol names `<= 4 MiB`) |
| Expression / AST / call nesting depth | `64` levels |
| `PROBEX_SYS_Report*` output | `<= 1 MiB` (`1,048,576` bytes) per hook |

---

## 7. Practical Examples

### Example 1: RISC-V / HPMicro Target Script

```c
// probex-target: hpm6p00evk jtag 1000000

enum {
  FLASH_BASE = 0x80000000,
  XPI0_BASE  = 0xF3000000,
  FLASH_SIZE = 0x02000000,
  SECTOR_SZ  = 0x00001000,
};

static int s_reset_count = 0;

int ConfigTargetSettings(void) {
  PROBEX_DeclareFlashBank(FLASH_BASE, FLASH_SIZE, SECTOR_SZ);
  PROBEX_ExposeCSR(1984); // Custom 12-bit CSR
  return 0;
}

int ResetTarget(void) {
  PROBEX_SelectHart(0);
  PROBEX_ResetHalt();
  PROBEX_SYS_Sleep(1);
  PROBEX_TARGET_Halt();
  s_reset_count += 1;
  return 0;
}

int SetupTarget(void) {
  // 5-argument form with explicit BootROM header, option0, option1
  PROBEX_ConfigureFlash(FLASH_BASE, XPI0_BASE, 0xfcf90002, 0x5, 0x1000);
  if (ResetTarget() < 0) return -1;
  return 0;
}

int PROBEX_ResetInit(void) {
  if (ResetTarget() < 0) return -1;
  // Enable peripheral clocks before downloading to SRAM/SDRAM
  PROBEX_MEM_WriteU32(0xf4000800, 0xffffffff);
  PROBEX_SYS_Report1("ResetInit done, total resets = ", s_reset_count);
  return 0;
}
```

### Example 2: Arm Cortex-M Custom Attach & AP Switch

```c
// Runs after SWD link is established and before DP power-up / MEM-AP access.
int InitTarget(void) {
  U32 dp_id = PROBEX_ARM_DPRead(0);
  PROBEX_SYS_Report1("SWD DPIDR = ", (int)dp_id);
  return 0;
}

// Runs after DP power-up; select AP1 and verify Cortex-M CPUID (e.g. nRF5340 network core).
int SetupTarget(void) {
  if (PROBEX_ARM_SelectAP(1) != 0) {
    PROBEX_SYS_Report("Failed to select MEM-AP 1");
    return -1;
  }
  U32 cpuid = PROBEX_MEM_ReadU32(0xE000ED00);
  PROBEX_SYS_Report1("Target CPUID = ", (int)cpuid);
  return 0;
}

int HandleBeforeFlashProg(void) {
  PROBEX_SYS_Report("Preparing target before flash programming...");
  return 0;
}
```

### Example 3: Preserve and Restore Target RAM (RISC-V)

```c
int SetupTarget(void) {
  U32 scratch = 0x00000000;
  int snap = PROBEX_MEM_Preserve(scratch, 256);
  if (snap < 0) return -1;

  PROBEX_MEM_Fill(scratch, 256, 0x5A);

  // Restore original RAM contents (handle is valid only within this hook)
  if (PROBEX_MEM_Restore(snap) < 0) return -1;
  return 0;
}
```

---

## 8. Offline Verification & Troubleshooting

### 8.1 Verify Parser & Bundled Scripts Offline

Run the script engine test suite from the repository root without any hardware connected:

```sh
cargo test --manifest-path third_party/probex-backend/Cargo.toml --locked -p probex-script --lib
```

### 8.2 Common Errors

| Error Message / Symptom | Likely Cause | Fix |
|---|---|---|
| `target scripts must use the .hpscript extension` | File does not end with `.hpscript` | Rename the script to `*.hpscript` |
| `duplicate probex-target declaration` / `expected // probex-target:` | Malformed or repeated header line | Keep a single `// probex-target: DEVICE [TRANSPORT [CLOCK_HZ]]` at the top |
| `script functions use the PROBEX_ prefix` | Leftover `JLINK_*` calls from migrated scripts | Replace with the matching `PROBEX_*` API |
| `trace hooks are not available` | Legacy `OnTrace*`, `SWO_*`, or `StartETM*` hooks defined | Remove unsupported trace hooks |
| `target communication is forbidden in InitEMU/ConfigTargetSettings` | Hardware API called in `InitEMU`, `ConfigTargetSettings`, or global initializers | Move hardware access into `InitTarget` or `SetupTarget` |
| `PROBEX_ExposeCSR requires ConfigTargetSettings` | `PROBEX_ExposeCSR` called outside `ConfigTargetSettings` or CSR out of `0..4095` | Move into `ConfigTargetSettings` and use a 12-bit CSR address |
| `MEM APIs are forbidden inside memory callbacks` | `PROBEX_MEM_*` called inside `HandleBeforeMemAccess*` / `HandleAfterMemAccess*` | Do not issue nested memory accesses inside memory hooks |
| `incompatible types ... (including const qualifiers)` | Pointer mismatch or dropping `const` | Use matching pointee types and preserve `const` qualifiers |
| `expired` (runtime pointer error) | Pointer to an exited automatic local variable was dereferenced | Use global or `static` local storage instead |
| `script instruction budget exhausted` / `time budget exhausted` | Unbounded polling loop | Add a retry counter cap (e.g. `if (retries++ > 1000) return -1;`) or short sleep |
| `Cortex-M script API: unsupported call or arguments` | RISC-V-only API called on Cortex-M host, unaligned `ReadU32/WriteU32`, or sleep `> 1000 ms` | Check the Host column and alignment/range rules in Section 5 |
