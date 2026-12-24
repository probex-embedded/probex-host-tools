# ProbeX 脚本语言（`.hpscript`）完整使用指南

[English](hpscript.md) | [简体中文](hpscript.zh-CN.md) · [← 返回上位机工具首页](../README.zh-CN.md)

`.hpscript` 是 ProbeX 上位机套件内置的**安全、资源受限、设备无关**的类 C 目标初始化与生命周期脚本引擎（实现于 [`third_party/probex-backend/crates/probex-script`](../third_party/probex-backend/crates/probex-script/)）。脚本由纯 Rust 内存解释器执行，**绝不会**编译或作为本地机器码运行，无需依赖 OpenOCD Tcl 解释器或第三方动态库。

通过编写 `.hpscript`，开发者可以在**连接目标、复位、暂停/恢复运行、Flash 烧录前后以及内存读写前后**插入自定义逻辑，完成时钟/外设初始化、XPI NOR Flash 参数绑定、自定义 CSR 暴露、多核释放以及 Arm Cortex-M 自定义 DP/AP 接入等任务。

---

## 目录

1. [适用工具与内建脚本资源](#1-适用工具与内建脚本资源)
2. [快速上手与加载方式](#2-快速上手与加载方式)
3. [生命周期钩子与执行时序](#3-生命周期钩子与执行时序)
4. [语言语法与语义规范](#4-语言语法与语义规范)
5. [内置 `PROBEX_*` API 完整参考](#5-内置-probex_-api-完整参考)
6. [沙箱安全与资源配额](#6-沙箱安全与资源配额)
7. [实战示例](#7-实战示例)
8. [离线验证与常见报错排查](#8-离线验证与常见报错排查)

---

## 1. 适用工具与内建脚本资源

| 工具 / 模块 | 支持的架构 | 脚本用途 |
|---|---|---|
| **`probex-gdbserver`** | RISC-V（HPMicro 等）、Arm Cortex-M | 通过 `--script` 加载目标初始化、复位、XPI Flash 配置、CSR 暴露与内存/烧录钩子 |
| **`probex-desktop`** | RISC-V、Arm Cortex-M | 在 **Programmer（烧录器）** 与 **GDB 服务器** 页面选择或拖入 `.hpscript`；支持从器件档案导出 `.hpscript`；HPM XPI 页可一键复制 `PROBEX_ConfigureFlash(...)` 语句 |
| **`probex-cortex`** | Arm Cortex-M | 烧录/附加期间执行用户自定义脚本，或执行由 CMSIS-Pack DFP Debug Sequence 自动转换生成的 `.hpscript` |

仓库内已随附大量可直接参考或使用的脚本资源：

- **HPMicro 组合目标脚本（推荐参考）**：[`third_party/probex-backend/crates/probex-script/board/scripts/targets/`](../third_party/probex-backend/crates/probex-script/board/scripts/targets/)（27 个 Board + SoC 组合脚本）
- **HPMicro 板级基础脚本与清单**：[`third_party/probex-backend/crates/probex-script/board/scripts/`](../third_party/probex-backend/crates/probex-script/board/scripts/)（[说明文档](../third_party/probex-backend/crates/probex-script/board/scripts/README.zh-CN.md)）
- **内置 API 原型参考文件**：[`third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript`](../third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript)（运行时已自动预声明，仅供查阅或复制到脚本中做 IDE/语义参考）
- **Arm Cortex-M 示例与板级脚本**：[`desktop/examples/cortex-m-attach.hpscript`](../desktop/examples/cortex-m-attach.hpscript)、[`desktop/tools/scripts/`](../desktop/tools/scripts/)

---

## 2. 快速上手与加载方式

### 2.1 文件基本要求

- **文件扩展名**：强制要求 `.hpscript` 后缀，否则加载时直接拒绝。
- **编码与大小**：必须为有效 UTF-8 文本，单文件上限 **`256 KiB`（`262,144` 字节）**。
- **静态预检**：脚本在解析阶段即完成完整语法、类型、符号与 API 签名校验；任何错误（哪怕位于未执行的死分支中）都会在获取探针租约前被拦截。

### 2.2 首行目标声明头（`// probex-target:`）

如果希望在 `probex-gdbserver` 中**仅传 `--script`** 即可启动，可在脚本顶部的注释区添加一行目标声明：

```c
// probex-target: hpm6p00evk jtag 1000000
```

语法格式为：

```text
// probex-target: <DEVICE> [<TRANSPORT> [<CLOCK_HZ>]]
```

- **`DEVICE`**：板卡目录中的名称或无歧义的芯片型号（如 `hpm6p00evk`、`HPM5151`）。
- **`TRANSPORT`**（可选）：调试接口（如 `jtag`、`cjtag`、`swd`）。
- **`CLOCK_HZ`**（可选）：目标时钟频率，单位 Hz（无符号 32 位整数，如 `1000000`、`25000000`）。
- **规则与优先级**：
  - 声明必须位于文件顶部连续的空行或 `//` 注释行内，且最多只能出现一次（重复声明会报错）。
  - 命令行传入的 `--transport` 与 `--clock-hz` 优先覆盖脚本声明中的默认值。
  - 若命令行同时指定了 `--device`，两者必须解析到同一块板卡/器件，否则报错。
  - 未修改的仓库随附 HPM 脚本（内容与内置脚本逐行一致）即使不写首行声明，也会自动关联对应板卡。
  - 对于 `hpm6e00evk`，`probex-gdbserver` 默认会自动加载内置目标脚本；如需禁用自动加载，传入 `--no-script`。

### 2.3 在 `probex-gdbserver` 中使用

```sh
# 方式 1：脚本顶部已声明 // probex-target:，直接启动
probex-gdbserver --script ./my-board.hpscript

# 方式 2：显式指定设备、接口、时钟与脚本（RISC-V / HPMicro）
probex-gdbserver \
  --device hpm6p00evk \
  --hart 0 \
  --harts 0 \
  --transport jtag \
  --clock-hz 25000000 \
  --script ./third_party/probex-backend/crates/probex-script/board/scripts/targets/hpm6p00evk.hpscript

# 方式 3：Arm Cortex-M 自定义附加脚本
probex-gdbserver \
  --transport swd \
  --device STM32F030C6 \
  --clock-hz 4000000 \
  --script ./desktop/examples/cortex-m-attach.hpscript

# 方式 4：禁用默认内置脚本（例如 hpm6e00evk）
probex-gdbserver --device hpm6e00evk --no-script
```

服务监听后会输出 `target remote HOST:PORT`。在 GDB 客户端连入后，即可触发脚本钩子；在 GDB 中执行 `monitor reset init` 会触发 `PROBEX_ResetInit()`。

### 2.4 在 `probex-desktop` 中使用

- **Programmer（烧录器）页面**：在高级选项中指定“可选 `.hpscript` / 型号档案 `.hpscript`”，或直接将 `.hpscript` 文件拖入窗口；也可点击 **导出档案 `.hpscript`** 获取当前器件的脚本模板再按需修改。
- **GDB 服务器页面**：在“可选 `.hpscript` 覆盖”中加载脚本（支持直接拖入 `.hpscript`）；若自定义脚本引用了辅助 CMSIS DFP 文件，可同时设置辅助目录。
- **HPM XPI 配置辅助**：在 HPM XPI 烧录配置面板中可直接复制生成好的 `PROBEX_ConfigureFlash(...)` 语句粘贴到脚本的 `SetupTarget` / `HandleBeforeFlashProg` 中。

---

## 3. 生命周期钩子与执行时序

所有生命周期钩子都必须遵循以下签名规范：
- **返回值类型**：必须为 `int`（`I32`）。返回 **`>= 0` 表示成功**，返回 **`< 0` 表示失败并中止当前流程**。
- **参数列表**：除 4 个内存访问钩子接收 3 个 32 位整数参数（`U32` 或 `int`）外，其余钩子均为 **`(void)`**（0 参数）。
- **按需定义**：只需实现你需要的钩子，未定义的钩子会被宿主安全跳过。

### 3.1 RISC-V（`probex-gdbserver`）完整钩子表

首个 GDB 客户端连入时，典型执行链路为：

```text
InitEMU → ConfigTargetSettings → [建立探针会话] → InitTarget → [CPU 发现] → SetupTarget → AfterHalt
```

| 阶段 | 钩子名称与签名 | 触发时机与约束 |
|---|---|---|
| 连接前 | `int InitEMU(void)` | 获取探针会话前执行；**严禁任何目标通信** |
| 连接前 | `int ConfigTargetSettings(void)` | 获取探针会话前执行；**唯一允许**调用 `PROBEX_ExposeCSR` 与 `PROBEX_DeclareFlashBank` 的钩子；**严禁目标通信** |
| 连接建立 | `int InitTarget(void)` | 探针已连接、CPU 发现前执行；允许 JTAG/DMI/`PROBEX_TIF_SetSpeed`/`PROBEX_SYS_Sleep`，**禁止 `PROBEX_MEM_*`** |
| 连接建立 | `int SetupTarget(void)` | CPU 发现后主初始化，常用于 `PROBEX_ConfigureFlash(...)`、时钟配置与复位 |
| 复位流程 | `int BeforeResetTarget(void)` | 执行目标复位前触发 |
| 复位流程 | `int ResetTarget(void)` | 自定义复位序列（**覆盖默认复位**）；返回时必须保证目标处于 halted 状态 |
| 复位流程 | `int AfterResetTarget(void)` | 复位完成后立即触发；返回时必须保证目标处于 halted 状态 |
| 复位流程 | `int PROBEX_ResetInit(void)` | GDB 执行 `monitor reset init` 时触发（常用于开启外设时钟、初始化 SDRAM） |
| 运行控制 | `int AfterHalt(void)` | 目标进入 halted 状态后触发 |
| 运行控制 | `int BeforeGo(void)` | 目标恢复运行（`continue` / `step`）前立即触发 |
| 运行控制 | `int OnDisconnectTarget(void)` | GDB 客户端断开、释放会话前触发 |
| Flash 烧录 | `int HandleBeforeFlashProg(void)` | `vFlashDone` 烧录前触发；要求目标处于 halted 状态 |
| Flash 烧录 | `int HandleAfterFlashProg(void)` | Flash 烧录完成后触发（异常清理路径也会尝试调用）；要求 halted |
| 内存拦截 | `int HandleBeforeMemAccessRead(U32 addr, U32 len, U32 flags)` | GDB 读内存前触发；要求 halted；**禁止调用任何 `PROBEX_MEM_*`** |
| 内存拦截 | `int HandleAfterMemAccessRead(U32 addr, U32 len, U32 flags)` | GDB 读内存后触发；要求 halted；**禁止调用任何 `PROBEX_MEM_*`** |
| 内存拦截 | `int HandleBeforeMemAccessWrite(U32 addr, U32 len, U32 flags)` | GDB 写内存前触发；要求 halted；**禁止调用任何 `PROBEX_MEM_*`** |
| 内存拦截 | `int HandleAfterMemAccessWrite(U32 addr, U32 len, U32 flags)` | GDB 写内存后触发；要求 halted；**禁止调用任何 `PROBEX_MEM_*`** |

### 3.2 Arm Cortex-M（`probex-cortex` / `probex-gdbserver --transport swd`）钩子表

Cortex-M 烧录与 GDB 调试的典型执行链路为：

```text
[DfpConfigureLink] → InitEMU → ConfigTargetSettings → [SWD/JTAG 建链或 DfpDebugPortSetup]
  → InitTarget → [DP 上电或 DfpDebugPortStart] → SetupTarget
  → [ResetTarget] → AfterHalt → HandleBeforeFlashProg → [烧录] → HandleAfterFlashProg → OnDisconnectTarget
```

- **推荐用户编写的钩子**：
  - `InitEMU(void)`、`ConfigTargetSettings(void)`：连接前初始化脚本变量。
  - `InitTarget(void)`：SWD/JTAG 建链之后、DP 上电/MEM-AP 访问之前执行，适合执行厂商特定的 `PROBEX_ARM_DPRead/Write`、`PROBEX_ARM_APRead/Write` 或唤醒序列。
  - `SetupTarget(void)`：DP 已上电后执行，可安全切换 AP（`PROBEX_ARM_SelectAP`）并读写目标内存（`PROBEX_MEM_ReadU32/WriteU32`）。
  - `ResetTarget(void)`：自定义复位流程。
  - `AfterHalt(void)`：停核后执行。
  - `HandleBeforeFlashProg(void)` / `HandleAfterFlashProg(void)`：Flash 烧录前后准备与清理。
  - `OnDisconnectTarget(void)`：断开会话前清理。
- **CMSIS DFP 专用钩子**（主要供 CMSIS-Pack Debug Sequence 自动翻译使用）：
  - `DfpConfigureLink(void)`、`DfpDebugPortSetup(void)`、`DfpDebugPortStart(void)`、`DfpFlashInit(void)`、`DfpFlashUninit(void)`、`DfpFlashEraseSector(void)`、`DfpFlashProgramPage(void)`。

---

## 4. 语言语法与语义规范

`.hpscript` 采用 C 语言的一个严格、确定性子集。

### 4.1 词法规则

- **注释**：支持单行注释 `// ...` 与多行注释 `/* ... */`（多行注释不可嵌套，未闭合会报错）。
- **标识符**：以 ASCII 字母或 `_` 开头，后接字母、数字或 `_`，不能与关键字冲突。
- **整数字面量**：
  - 十进制（`123`）、十六进制（`0x1A2B` / `0X1a2b`）、八进制（`0755`）。
  - 后缀支持 `u`/`U`、`l`/`L`（无符号 32 位）以及 `ull`/`ULL`（无符号 64 位 `U64`）。
  - 不带 `ULL` 后缀的整数字面量不得超过 32 位无符号范围（`0xFFFFFFFF`）。
- **字符串字面量**：双引号包裹，支持转义序列 `\n`、`\r`、`\t`、`\\`、`\"`（其他转义字符会报错）。

### 4.2 数据类型与指针

| 类型关键字 | 位宽与符号 | 大小（`sizeof`） | 说明 |
|---|---|---|---|
| `void` | — | 不支持 `sizeof` | 仅用于无返回值辅助函数或空参数列表 `(void)`；不可定义 `void` 变量或 `void *` |
| `I8` / `char` | 8 位有符号 | 1 | `char` 默认为有符号 8 位 |
| `U8` / `unsigned char` | 8 位无符号 | 1 | 常用作字节填充/缓冲区 |
| `I16` / `short` | 16 位有符号 | 2 | |
| `U16` / `unsigned short` | 16 位无符号 | 2 | |
| `I32` / `int` / `long` | 32 位有符号 | 4 | 钩子返回值必须为 `int`/`I32` |
| `U32` / `unsigned` / `unsigned int` / `unsigned long` | 32 位无符号 | 4 | 地址与寄存器值常用类型 |
| `U64` | 64 位无符号 | 8 | 主要用于 64 位字面量（`...ULL`）与 DFP 接口 |
| `enum Tag` / 匿名 `enum` | 32 位（`I32` 或 `U32`） | 4 | 若含超过 `i32::MAX` 的枚举值则底层为 `U32` |
| 单级指针 | 32 位虚拟地址 | 4 | 支持 `T *`、`const T *`、`T *const`、`const char *`（`T` 为 8/16/32 位整数） |
| 定长数组 | 元素数 `1..1024` | `元素数 * sizeof(T)` | 不支持指针数组；支持 `char s[] = "abc";` 字符串初始化 |

- **指针与 `const` 安全**：
  - 支持对变量与数组元素取址（`&x`、`&arr[i]`）、解引用（`*p`）、指针下标（`p[i]`）和指针加减偏移（`p + n`、`p1 - p2`）。
  - 严禁将 `const T *` 赋值或强转为非 `const` 的 `T *`（丢弃 `const` 在静态预检阶段即报错）。
  - 严禁返回或跨作用域解引用已销毁的局部自动变量指针（运行时触发 `expired` 错误）。
  - 整数与指针之间禁止隐式转换（空指针常量 `0` 可用于初始化/赋值指针）。

### 4.3 存储期与作用域

- **全局变量**：在文件顶层声明，**在整个调试会话生命周期内跨钩子持久保留**。
- **`static` 局部变量**：在函数/块内使用 `static` 声明，仅初始化一次并在会话期间跨钩子保留；其初始化表达式必须是编译期常量或静态存储期对象地址。
- **自动局部变量**：块级作用域，进入块时创建，离开块时销毁；未显式初始化时默认为 `0`。
- **枚举作用域**：`enum` 标签与枚举常量遵循词法块作用域；枚举器值必须是 32 位编译期整数常量表达式。

### 4.4 运算符与优先级（从高到低）

| 优先级 | 运算符 | 说明 |
|---|---|---|
| 1（最高） | `()`、`[]`、后缀 `++`/`--` | 函数调用、数组/指针下标、后缀自增/自减 |
| 2 | 前缀 `++`/`--`、单目 `+` `-` `!` `~` `*` `&`、`(type)`、`sizeof(...)` | 单目运算、类型强转、`sizeof`（不求值其操作数） |
| 3 | `*` `/` `%` | 乘、除、取余（除零在运行时报错） |
| 4 | `+` `-` | 加、减（支持指针算术） |
| 5 | `<<` `>>` | 左移、右移 |
| 6 | `<` `<=` `>` `>=` | 关系比较 |
| 7 | `==` `!=` | 相等比较 |
| 8 | `&` | 按位与 |
| 9 | `^` | 按位异或 |
| 10 | `\|` | 按位或 |
| 11 | `&&` | 逻辑与（短路求值） |
| 12 | `\|\|` | 逻辑或（短路求值） |
| 13 | `?:` | 三目条件运算（右结合） |
| 14（最低） | `=` `+=` `-=` `*=` `/=` `%=` `&=` `\|=` `^=` `<<=` `>>=` | 赋值与复合赋值（右结合） |

### 4.5 控制流与函数

- **分支**：`if (...) ... else ...`、`switch (...) { case CONST: ... default: ... }`（支持自然贯穿 fallthrough；`case` 标签必须是编译期常量且不可重复；若 `switch` 跳过局部声明，槽位会被保留但不执行其初始化器）。
- **循环**：`for (init; cond; step) ...`、`while (cond) ...`、`do ... while (cond);`，支持 `break` 与 `continue`。
- **函数**：支持自定义辅助函数（可返回 `void` 或任意标量/指针类型）、函数前置原型声明、以及受限于 64 层深度的递归调用。

### 4.6 静态预检与不支持的 C 特性

解析与预检阶段（连接硬件之前）会自动拒绝：
- 未声明的变量、函数或与内置 `PROBEX_*` 签名冲突的声明；
- 试图重新定义内置 `PROBEX_*` 函数；
- 使用 `JLINK_*` 前缀的函数调用（提示改用 `PROBEX_*`）；
- 传统 Trace 钩子（`OnTraceStart`/`OnTraceStop`、`SWO_*`、`StartETM`/`StopETM`、`StartTPIU`、`StartTMC`、`StartPTM`、`StartTF`、`StartETB`、`StartSTM`、`StartNTRACE*` 等）。

**明确不支持的 C 特性**：
- 预处理器指令（`#include`、`#define`、`#ifdef` 等）——常量请改用 `enum { ... };` 或 `const` 变量；
- `struct` / `union` / `typedef` / `goto` / `volatile` / `extern` / 浮点数 / 变长数组 / 多维数组 / 外部 FFI。

---

## 5. 内置 `PROBEX_*` API 完整参考

所有内置函数均位于 `PROBEX_` 命名空间并**自动预声明**（无需 `#include`）。完整 C 原型可查阅 [`third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript`](../third_party/probex-backend/crates/probex-script/board/hpscript-api.hpscript)。

> **错误返回约定**：
> - 在 RISC-V 宿主中，`PROBEX_RISCV_DMI_*` 失败时返回负数错误码（`-1` 一般错误、`-2` 超时、`-3` 异常/中止/`io_fault`）；`PROBEX_MEM_Write*`、`PROBEX_MEM_Preserve/Restore/Fill`、`PROBEX_TARGET_Halt/IsHalted` 失败时返回 `-1`；其余 API 失败时会直接中止当前钩子并上报错误信息。
> - 在 Arm Cortex-M 宿主中，API 失败通常直接返回错误并中止当前钩子。

### 5.1 内存读写与临时保护

| 函数签名 | 适用宿主 | 说明 |
|---|---|---|
| `U8 PROBEX_MEM_ReadU8(U32 address)` | RISC-V | 读取 8 位目标内存 |
| `U16 PROBEX_MEM_ReadU16(U32 address)` | RISC-V | 读取 16 位目标内存 |
| `U32 PROBEX_MEM_ReadU32(U32 address)` | RISC-V / Cortex-M | 读取 32 位目标内存（Cortex-M 要求 `address % 4 == 0`） |
| `int PROBEX_MEM_WriteU8(U32 address, U8 value)` | RISC-V | 写入 8 位目标内存 |
| `int PROBEX_MEM_WriteU16(U32 address, U16 value)` | RISC-V | 写入 16 位目标内存 |
| `int PROBEX_MEM_WriteU32(U32 address, U32 value)` | RISC-V / Cortex-M | 写入 32 位目标内存（Cortex-M 要求 `address % 4 == 0`） |
| `int PROBEX_MEM_Preserve(U32 address, U32 bytes)` | RISC-V | 备份目标 RAM 区间并返回句柄（单次钩子累计上限 **64 KiB**） |
| `int PROBEX_MEM_Restore(int handle)` | RISC-V | 按句柄恢复备份的 RAM 数据（句柄仅在当前钩子内有效，恢复后失效） |
| `int PROBEX_MEM_Fill(U32 address, U32 bytes, U8 value)` | RISC-V | 用常量字节填充目标 RAM 区间（单次上限 64 KiB） |

> 注意：在 `HandleBeforeMemAccess*` / `HandleAfterMemAccess*` 以及 `InitEMU` / `ConfigTargetSettings` / `InitTarget`（RISC-V）中禁止调用任何 `PROBEX_MEM_*`。

### 5.2 目标、复位、寄存器与 Hart 控制

| 函数签名 | 适用宿主 | 说明 |
|---|---|---|
| `int PROBEX_TARGET_Halt(void)` | RISC-V / Cortex-M | 暂停当前目标核 |
| `int PROBEX_TARGET_IsHalted(void)` | RISC-V / Cortex-M | 查询是否已暂停（非零表示 halted） |
| `int PROBEX_ResetHalt(void)` | RISC-V | 执行 NDM 复位并确保停核 |
| `int PROBEX_SelectHart(U32 hart)` | RISC-V | 切换当前活动 Hart（必须在连接时已声明） |
| `int PROBEX_Hart(void)` | RISC-V | 返回当前活动 Hart 编号 |
| `int PROBEX_HartCount(void)` | RISC-V | 返回当前会话已声明的 Hart 总数 |
| `U32 PROBEX_ReadRegister(U32 number)` | RISC-V | 按 GDB 寄存器编号读取寄存器 |
| `int PROBEX_WriteRegister(U32 number, U32 value)` | RISC-V | 按 GDB 寄存器编号写入寄存器 |

### 5.3 JTAG 与 RISC-V DMI 接口

| 函数签名 | 适用宿主 | 说明 |
|---|---|---|
| `int PROBEX_TIF_SetSpeed(U32 khz)` | RISC-V | 在当前租约下重设 JTAG/cJTAG 频率（`1..100000` kHz） |
| `int PROBEX_JTAG_Reset(void)` | RISC-V | 发送 5 个 `TMS=1` 时钟并回到 Run-Test/Idle |
| `int PROBEX_JTAG_Write(U32 tms, U32 tdi, U32 bits)` | RISC-V | 发送 `1..64` 位原始 JTAG 向量（低位优先） |
| `int PROBEX_JTAG_WriteClocks(U32 bits)` | RISC-V | 发送 `1..64` 个空闲 TCK 时钟 |
| `U32 PROBEX_JTAG_Transfer(U32 tms, U32 tdi, U32 bits)` | RISC-V | 发送原始扫描并返回捕获的 TDO（建议单次 `<= 32` 位） |
| `U32 PROBEX_DMI_Read(U32 address)` | RISC-V | 直接读取单个 RISC-V DMI 寄存器 |
| `int PROBEX_DMI_Write(U32 address, U32 value)` | RISC-V | 直接写入单个 RISC-V DMI 寄存器 |
| `int PROBEX_RISCV_DMI_AutodetectDMISettings(void)` | RISC-V | 自动探测 DTM 地址位宽与所需 Idle 周期 |
| `int PROBEX_RISCV_DMI_SetDMISettings(U32 abits, U32 idle, U32 timeout_ms)` | RISC-V | 显式配置 DMI（`abits`: `1..30`，`idle`: `0..255`，`timeout_ms`: `1..5000`） |
| `int PROBEX_RISCV_DMI_ClearState(int abort_pending)` | RISC-V | 清除粘滞 DMI 错误（`abort_pending` 须为 `0` 或 `1`） |
| `int PROBEX_RISCV_DMI_ReadReg(U32 address, U32 *output)` | RISC-V | 读取 DMI 到脚本指针变量（失败返回 `-1` / `-2` / `-3`） |
| `int PROBEX_RISCV_DMI_WriteReg(U32 address, U32 value)` | RISC-V | 写入 DMI 寄存器（失败返回 `-1` / `-2` / `-3`） |
| `int PROBEX_RISCV_DMI_ReadRegMultiple(U32 address, U32 *output, U32 count)` | RISC-V | 连续读取同一 DMI 地址到缓冲区（访问硬件前整块校验指针与越界） |
| `int PROBEX_RISCV_DMI_WriteRegMultiple(U32 address, const U32 *input, U32 count)` | RISC-V | 从缓冲区连续写入同一 DMI 地址 |

### 5.4 Arm Cortex-M 专用接口（SWD / DP / AP / nRESET）

| 函数签名 | 适用宿主 | 说明 |
|---|---|---|
| `U32 PROBEX_ARM_SwdConnect(void)` | Cortex-M (SWD) | 执行 SWD 建链并返回 DP IDCODE |
| `U32 PROBEX_ARM_PowerUp(void)` | Cortex-M | 为调试域与系统域上电（`CSYSPWRUPREQ` / `CDBGPWRUPREQ`） |
| `U32 PROBEX_ARM_DPRead(U32 addr)` | Cortex-M | 读取 DP 寄存器（如 `0` 为 DPIDR、`4` 为 CTRL/STAT） |
| `int PROBEX_ARM_DPWrite(U32 addr, U32 value)` | Cortex-M | 写入 DP 寄存器 |
| `U32 PROBEX_ARM_APRead(U32 ap, U32 addr)` | Cortex-M | 读取指定 AP 编号与寄存器偏移的值 |
| `int PROBEX_ARM_APWrite(U32 ap, U32 addr, U32 value)` | Cortex-M | 写入指定 AP 编号与寄存器偏移 |
| `int PROBEX_ARM_SelectAP(U32 ap)` | Cortex-M | 切换当前默认 MEM-AP 编号（影响后续 `PROBEX_MEM_*`） |
| `int PROBEX_ARM_NReset(U32 op)` | Cortex-M | 控制/查询硬件复位引脚：`0` = 查询电平，`1` = 拉低复位（Assert），`2` = 释放复位（Release） |

### 5.5 Flash 配置与 CSR 暴露（RISC-V）

| 函数签名 | 适用宿主与阶段 | 说明 |
|---|---|---|
| `int PROBEX_ConfigureFlash(U32 base, U32 controller, [U32 header,] U32 opt0, U32 opt1)` | RISC-V（`SetupTarget` / `HandleBeforeFlashProg`） | 绑定统一 HPM XPI NOR Flashloader 参数。支持 4 参数（省略 `header` 时按 `opt1 == 0 ? 0xfcf90001 : 0xfcf90002` 推导）和 5 参数（显式指定 BootROM `header`） |
| `int PROBEX_DeclareFlashBank(U32 base, U32 bytes, U32 block_size)` | RISC-V（**仅 `ConfigTargetSettings`**） | 向 GDB 内存映射注册自定义 Flash Bank；要求 `bytes > 0`、`block_size > 0`、`base` 与 `bytes` 均按 `block_size` 对齐且不与已有 Bank 重叠 |
| `int PROBEX_ExposeCSR(U32 csr_address)` | RISC-V（**仅 `ConfigTargetSettings`**） | 将 12 位 CSR 地址（`0..4095`）暴露到 GDB Target XML 描述中 |

### 5.6 时间、日志与控制

| 函数签名 | 适用宿主 | 说明 |
|---|---|---|
| `int PROBEX_GetTime(void)` | 通用 | 返回进程/会话已运行时间（毫秒） |
| `int PROBEX_SYS_Sleep(int milliseconds)` | 通用 | 有界延时：RISC-V 宿主单次上限 `5,000 ms`、单钩子累计上限 `10,000 ms`；Cortex-M 宿主单次上限 `1,000 ms` |
| `int PROBEX_SYS_Report(const char *text)` | 通用 | 输出诊断文本到日志/界面进度消息（单钩子总输出上限 `1 MiB`） |
| `int PROBEX_SYS_Report1(const char *text, int value)` | 通用 | 输出诊断文本并追加 `value` 的十六进制表示（如 `0x...`） |
| `int PROBEX_Abort(int code)` | 通用 | 立即以错误码 `code` 中止当前钩子执行 |

### 5.7 高级：CMSIS-Pack DFP 序列专用 API（`PROBEX_DFP_*`）

当 `probex-cortex` 导入外部 CMSIS-Pack（`.pack`/`.pdsc`）并将其 `<sequences>` 转换为 `.hpscript` 时，会使用 `PROBEX_DFP_*` 系列内部桥接 API，包括：
- **底层访问与批处理**：`PROBEX_DFP_Access`、`PROBEX_DFP_AccessEx`、`PROBEX_DFP_BatchBegin` / `BatchEnd` / `BatchValue`、`PROBEX_DFP_SwjSequence`、`PROBEX_DFP_JtagSequence`、`PROBEX_DFP_SwdTargetSelect`、`PROBEX_DFP_Pins`
- **端口与会话信息**：`PROBEX_DFP_Protocol`、`PROBEX_DFP_Connection`、`PROBEX_DFP_JtagPort`、`PROBEX_DFP_DefaultPort`、`PROBEX_DFP_DefaultApV2`、`PROBEX_DFP_TimeUs`、`PROBEX_DFP_DelayUs`、`PROBEX_DFP_HookValue`
- **缓冲区与 Flash 算法**：`PROBEX_DFP_BufferSet` / `BufferGet` / `BufferSize` / `BufferRead` / `BufferWrite` / `BufferStreamIn` / `BufferStreamOut`、`PROBEX_DFP_FlashWriteBuffer`、`PROBEX_DFP_FlashLoadAlgorithm`
- **交互与诊断**：`PROBEX_DFP_Message`、`PROBEX_DFP_Query`、`PROBEX_DFP_QueryValue`、`PROBEX_DFP_FilePathExists`、`PROBEX_DFP_RunApplication`、`PROBEX_DFP_RunPythonScript`、`PROBEX_DFP_Unsupported`

> 日常手写脚本建议优先使用第 5.1–5.6 节的稳定公共 API；`PROBEX_DFP_*` 主要面向 CMSIS-Pack 自动转换与高级调试序列移植。

---

## 6. 沙箱安全与资源配额

为防止脚本死循环或内存耗尽影响主机与探针，解释器与宿主强制执行以下硬性上限：

| 资源项 | 硬性限制 |
|---|---|
| 脚本文件大小 | `256 KiB`（`262,144` 字节），强制 `.hpscript` 扩展名 |
| 单次钩子指令预算（Fuel） | `100,000` 条解释器步进 |
| 单次钩子墙钟超时 | `15` 秒 |
| 单次钩子硬件/宿主 API 调用次数 | `10,000` 次（RISC-V 宿主） |
| `PROBEX_SYS_Sleep` 延时 | RISC-V：单次 `<= 5,000 ms` / 单钩子累计 `<= 10,000 ms`；Cortex-M：单次 `<= 1,000 ms` |
| `PROBEX_MEM_Preserve` 备份容量 | 单钩子累计 `<= 64 KiB` |
| 单数组长度 | `1..1024` 个元素 |
| 全局与局部展开存储总单元数 | `16,384` Cells（且展开符号名总字节数 `<= 4 MiB`） |
| 表达式 / 语法树 / 函数调用嵌套深度 | `64` 层 |
| `PROBEX_SYS_Report*` 文本输出 | 单钩子累计 `<= 1 MiB`（`1,048,576` 字节） |

---

## 7. 实战示例

### 示例 1：RISC-V / HPMicro 完整板级脚本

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
  PROBEX_ExposeCSR(1984); // 自定义 CSR（12 位地址）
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
  // 5 参数显式指定 BootROM Header + Option0 + Option1
  PROBEX_ConfigureFlash(FLASH_BASE, XPI0_BASE, 0xfcf90002, 0x5, 0x1000);
  if (ResetTarget() < 0) return -1;
  return 0;
}

int PROBEX_ResetInit(void) {
  if (ResetTarget() < 0) return -1;
  // 在下载至 SRAM/SDRAM 前开启外设时钟
  PROBEX_MEM_WriteU32(0xf4000800, 0xffffffff);
  PROBEX_SYS_Report1("ResetInit done, total resets = ", s_reset_count);
  return 0;
}
```

### 示例 2：Arm Cortex-M 自定义附加与 AP 切换

```c
// 建链之后、DP 上电之前读取 DPIDR
int InitTarget(void) {
  U32 dp_id = PROBEX_ARM_DPRead(0);
  PROBEX_SYS_Report1("SWD DPIDR = ", (int)dp_id);
  return 0;
}

// DP 上电后切换到 AP1 并校验 Cortex-M CPUID（如 nRF5340 网络核）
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

### 示例 3：安全暂存与恢复目标 RAM（RISC-V）

```c
int SetupTarget(void) {
  U32 scratch = 0x00000000;
  int snap = PROBEX_MEM_Preserve(scratch, 256);
  if (snap < 0) return -1;

  // 在暂存区写入临时数据
  PROBEX_MEM_Fill(scratch, 256, 0x5A);

  // 完成后恢复原 RAM 内容（句柄仅在当前钩子有效）
  if (PROBEX_MEM_Restore(snap) < 0) return -1;
  return 0;
}
```

---

## 8. 离线验证与常见报错排查

### 8.1 离线运行解析器与随附脚本测试

无需连接实物探针，在仓库根目录即可运行完整测试套件验证语法解析、安全边界与全部随附脚本：

```sh
cargo test --manifest-path third_party/probex-backend/Cargo.toml --locked -p probex-script --lib
```

### 8.2 常见报错对照表

| 报错关键词 / 现象 | 常见原因 | 解决方法 |
|---|---|---|
| `target scripts must use the .hpscript extension` | 文件扩展名不是 `.hpscript` | 将脚本重命名为 `*.hpscript` |
| `duplicate probex-target declaration` / `expected // probex-target:` | 首行目标声明格式有误或重复出现 | 保留文件顶部唯一一行 `// probex-target: DEVICE [TRANSPORT [CLOCK_HZ]]` |
| `script functions use the PROBEX_ prefix` | 从 J-Link 脚本迁移时残留 `JLINK_*` 调用 | 替换为对应的 `PROBEX_*` API |
| `trace hooks are not available` | 定义了 `OnTrace*`、`SWO_*`、`StartETM*` 等传统 Trace 钩子 | 删除不支持的 Trace 钩子 |
| `target communication is forbidden in InitEMU/ConfigTargetSettings` | 在 `InitEMU`、`ConfigTargetSettings` 或全局变量初始化器中调用了硬件通信 API | 将硬件通信移至 `InitTarget` 或 `SetupTarget` |
| `PROBEX_ExposeCSR requires ConfigTargetSettings` | 在 `ConfigTargetSettings` 之外调用了 `PROBEX_ExposeCSR` 或 CSR 超出 `0..4095` | 移入 `ConfigTargetSettings` 并检查 12 位 CSR 编号 |
| `MEM APIs are forbidden inside memory callbacks` | 在 `HandleBeforeMemAccess*` / `HandleAfterMemAccess*` 中调用了 `PROBEX_MEM_*` | 避免在内存回调内嵌套发起内存读写 |
| `incompatible types ... (including const qualifiers)` | 指针类型不匹配或丢弃了 `const` 限定符 | 修正目标变量/形参类型为 `const T *` 或匹配的元素类型 |
| `expired`（运行时指针错误） | 跨作用域保存并解引用了局部自动变量地址 | 改用全局变量或 `static` 局部变量 |
| `script instruction budget exhausted` / `time budget exhausted` | 轮询等待没有退避或存在死循环 | 为 `while` 轮询加上重试计数上限（如 `if (retries++ > 1000) return -1;`）或短延时 |
| `Cortex-M script API: unsupported call or arguments` | 在 Cortex-M 宿主调用了仅 RISC-V 支持的 API，或 `PROBEX_MEM_ReadU32/WriteU32` 地址未 4 字节对齐 / `PROBEX_SYS_Sleep` 超过 1000 ms | 核对第 5 节的“适用宿主”列及参数对齐/范围限制 |
