# ProbeX Host Tools

[English](README.md) | [简体中文](README.zh-CN.md)

[![Host tools](https://github.com/probex-embedded/probex-host-tools/actions/workflows/host-tools.yml/badge.svg)](https://github.com/probex-embedded/probex-host-tools/actions/workflows/host-tools.yml)

**ProbeX Host Tools 支持通过 USB 或以太网（TCP）连接调试探针。**
Desktop、CLI、GDB Server 和 MCP 共用调试引擎，可用于 Arm Cortex-M、RISC-V 和 WCH 目标的烧录、调试、日志与实时采样。便携包还包含独立的 SPI NOR 与 FPGA 烧录器。

![ProbeX Desktop 通过 TCP 连接 ProbeX Ethernet，显示网卡、已发现的探针和接口能力（模拟数据）](desktop/docs/screenshots/ethernet.zh-CN.png)

> [首次连接指南](docs/USER-GUIDE.zh-CN.md#3-5-分钟首次上手自检与认探针) · [扫描局域网和手动连接](desktop/README.zh-CN.md#tcp-连接与局域网发现) · [命令行示例](cli/README.zh-CN.md#probex-ethernet)

---

## 为什么选择 ProbeX Host Tools？

连接本机 USB 探针，或在同一套工具中通过 TCP 访问 ProbeX Ethernet。可用的调试接口、时钟与采样能力取决于探针固件。

- **一套工具打通全栈硬件目标**  
  无需在多个厂商工具间来回切换：单个工具包原生支持 **Arm Cortex-M**（SWD / JTAG）、**RISC-V**（JTAG / cJTAG OScan1）、**WCH**（SDI / RVSWD）、**免 MCU 直连 SPI NOR Flash**（JEDEC / SFDP 识别与烧录）、**多厂商 FPGA**（SRAM/Flash 烧录 + Vivado XVC）、**SEGGER RTT / UART 终端**以及**探针独立 GPIO 控制**。
- **原生 AI 协同调试 + 人机安全审批（`probex-mcp` + `probexd` + Desktop）**  
  内置 `probex-mcp`（支持 stdio 与 Streamable HTTP），提供 **29 个带类型约束与风险标注的 MCP 工具**，可直接接入 Claude Code、Cursor、Antigravity、Codex 等 AI 编程助手。配合本地租约守护进程 `probexd`，Desktop、CLI、GDB 与 AI 助手可共享同一支探针；涉及供电切换、进入 Bootloader 或擦写 Flash 等高风险操作时，由 Desktop 在前台进行人工确认与实时波形观测。
- **USB V2.0 固件级加速与硬件定时采样**  
  将高频调试动作下沉至探针固件执行（如 `STOP_SNAPSHOT`、`DM_READV`、`DM_WALK`、`WAIT_STOP_SNAPSHOT` 以及 OScan1 / JTAG / SBA 合包批处理），显著减少 USB 往返开销；支持固件精准定时的多区域变量采集（Live View / Direct Watch），无需停机即可实时观测运行态变量波形。
- **开箱即用、低摩擦的日常研发体验**  
  提供 Windows / Linux / macOS 便携包，解压即用；内置随板型自动匹配的**交互式引脚图**与实时 `VTref` 电平诊断、主流 MCU/开发板离线烧录目录（支持导入外部 CMSIS `.pack` / `.flm` / J-Link XML）、**Watch & Flash** 自动监视烧录、在线 **SVD/内存检视器**以及可随代码库分享的 `.probex-project.json` 工程文件。
- **开放生态，无厂商锁定**  
  既可使用原生工具链，也可继续沿用熟悉的开发环境：标准 **GDB RSP** 无缝接入 VS Code 与 CLion，支持 **Vivado XVC**，并在本仓库持续维护 **OpenOCD**、**`probe-rs`** 与 **`openFPGALoader`** 的 ProbeX USB V2.0 上游补丁。

---

## 快速开始

### 方式一：下载便携发行包（推荐）

前往 [GitHub Releases](https://github.com/probex-embedded/probex-host-tools/releases) 下载对应平台压缩包：
- **Windows x86_64**（`.zip`）
- **Linux x86_64**（`.tar.gz`）
- **macOS arm64 / x86_64**（`.tar.gz`）

解压后请**保持目录结构完整**。每个便携包均包含 `probex-desktop`、独立 SPI / FPGA 烧录器、`probex-cli`、`probex-gdbserver`、`probex-mcp` 及 FPGA 后端（Linux 与 macOS 另含 `probexd`）。当前构建未做发行签名或公证。

> Linux 下通过 USB 连接时，请先配置 [USB 权限](docs/USER-GUIDE.zh-CN.md#23-系统-usb-权限配置)。仅通过 TCP 连接无需配置 udev。

### 方式二：源码快速体验（无需连接探针）

在仓库根目录初始化锁定版本的 `probex-backend` 子模块后，编译并查看 CLI 帮助。

```sh
git submodule update --init --recursive
cargo build --locked -p probex-cli
./target/debug/probex-cli --help
```

### 连接探针

打开 `probex-desktop` 的 **调试器** 页。USB 模式会列出本机探针。使用 ProbeX WiFi 或 ProbeX Ethernet 时，切换到 **TCP**，点击 **扫描局域网**，默认查找所有网卡上的探针。也可以单选网卡，或直接输入 IPv4 地址或可解析的主机名。默认端口为 `7799`。

也可在终端按连接方式任选一条命令检查固件与接口。请将示例 IP 换成探针的实际地址。以下示例假设 `probex-cli` 已在 `PATH` 中。若使用上一步的编译产物，请将命令名换为 `./target/debug/probex-cli`。

```sh
# 仅接入一台 USB 探针
probex-cli --probe any probe-info

# ProbeX Ethernet
probex-cli --probe tcp://192.168.11.30:7799 probe-info
```

`probex-cli probes` 和 `any` 只查找 USB 探针。通过 TCP 调试时仍按目标接线选择 JTAG 或 SWD。探针自身的 [UF2 固件更新](cli/README.zh-CN.md#通过-usb-更新-probex-ethernet-固件) 需要 USB。

---

## 工具一览与文档入口

| 工具 | 形态 | 适用场景 | 详细手册 |
|---|---|---|---|
| **`probex-desktop`** | 桌面 GUI（`desktop/`） | 探针诊断与引脚图、MCU 烧录、工程与固件监视、GDB 服务、RTT/UART 终端、Arm/RISC-V 实时波形、SVD/内存检视与 AI 审批 | [简体中文](desktop/README.zh-CN.md) · [English](desktop/README.md) |
| **`probex-spi-programmer`** | 独立 SPI GUI（`desktop/`） | 无需 MCU 直接识别外部 SPI NOR Flash、读取 SFDP、`.bin` 烧录校验与 QE/区块保护控制 | [简体中文](desktop/README.zh-CN.md#5-独立-spi-nor-烧录器probex-spi-programmer) · [English](desktop/README.md#5-standalone-spi-nor-programmer-probex-spi-programmer) |
| **`probex-fpga-programmer`** | 独立 FPGA GUI（`desktop/`） | 通过 Raw JTAG / `openFPGALoader` 与 SPI 隧道烧录多厂商 FPGA 开发板，并提供本地 Vivado XVC 服务 | [简体中文](desktop/README.zh-CN.md#6-独立-fpga-烧录与-vivado-xvcprobex-fpga-programmer) · [English](desktop/README.md#6-standalone-fpga-programmer--vivado-xvc-probex-fpga-programmer) |
| **`probex-cli`** | 命令行工具（`cli/`） | 终端交互调试、内存/寄存器读写、Flash 烧录、RAM 测速、周期采集、RTT、独立 GPIO 与 CI/HIL JSON 自动化 | [简体中文](cli/README.zh-CN.md) · [English](cli/README.md) |
| **`probex-gdbserver`** | GDB RSP 服务端 | 接入 `riscv64-unknown-elf-gdb`、`arm-none-eabi-gdb`、VS Code 或 CLion 进行断点调试与 `load` 烧录 | [简体中文](crates/probex-gdbserver/README.zh-CN.md) · [English](crates/probex-gdbserver/README.md)（[`.hpscript` 完整指南](docs/hpscript.zh-CN.md)） |
| **`probex-mcp`** | AI MCP 服务端 | 让 Claude Code、Cursor、Antigravity、Codex 等 AI 助手安全调试真机、读外设、烧录与采集实时波形 | [简体中文](crates/probex-mcp/README.zh-CN.md) · [English](crates/probex-mcp/README.md) |
| **`probexd`** | 本地共享守护进程（`probex-runtime`） | 通过租约协调多工具共享同一探针，并由 Desktop 提供前台人工审批 | [Linux 共享调试指南](docs/Linux-Daemon.zh-CN.md) · [完整使用指南](docs/USER-GUIDE.zh-CN.md#场景-e接入-ai-编程助手与人机协同调试probex-mcp--desktop--probexd) |

> **共享探针**　USB 或 TCP 决定如何连接探针。Linux 和 macOS 上的 [`probexd`](docs/Linux-Daemon.zh-CN.md) 通过本机套接字协调多个客户端的访问。共享网络探针时，各客户端请使用相同的 TCP 地址和端口。

---

## 支持的硬件与生态组件

- **探针**包括 ProbeX Ethernet（HPM5E00EVK，`profile_id = 7`）、ProbeX PLUS、板载 ProbeX OB，以及共用 ProbeX Lite USB 产品名的 HSLink Pro v1.2.1（`3`）和 akaLink Lite（`6`）。
- **芯片与板卡覆盖**：
  - **MCU / SoC**：HPMicro、STM32、NXP（i.MX RT / MCX / LPC / Kinetis）、Renesas RA、GD32 / GD32VF、WCH CH32（支持 `wch-sdi` / `wch-rvswd`，见 [WCH 内核分类](docs/WCH-cores.zh-CN.md)）、Nordic nRF、Infineon PSoC 6、[Zynq-7000](flashloader/zynq7000/README.md)（仅支持在 Desktop 中烧录 PS QSPI）、ArteryTek、NSING、XHSC 等，并支持导入外部 CMSIS-Pack / `.flm` / J-Link XML。
  - **外部存储与可编程逻辑**：通用 SPI NOR Flash（JEDEC / SFDP），以及 AMD/Xilinx、Gowin、Lattice、Efinix、Anlogic、Intel/Altera、GateMate、ForgeFPGA 等 FPGA 开发板。
- **[芯片、Flash 算法与软断点](docs/flash-support.zh-CN.md)**：内置 7,193 条可加载算法的器件或处理器记录、8,086 条 Bank 绑定，支持按地址规划多区域烧录。GDB Flash 软断点默认关闭。
- **HPM XPI NOR Flashloader（[`flashloader/`](flashloader/)）**：
  - 架构与接口说明：[简体中文](flashloader/README.zh-CN.md) · [English](flashloader/README.md)
  - 统一 Loader 函数表与编译构建：[简体中文](flashloader/unified/README.zh-CN.md) · [English](flashloader/unified/README.md)
  - 芯片 Profile 指南：[HPM5151](flashloader/targets/hpm5151/README.md) · [HPM6880](flashloader/targets/hpm6880/README.md) · [HPM6P81](flashloader/targets/hpm6p81/README.md)
- **上游调试器补丁（[`patches/`](patches/)）**：
  - [`patches/openocd/`](patches/openocd)：ProbeX USB V2.0 OpenOCD 补丁 `0001`–`0021`
  - [`patches/probe-rs/`](patches/probe-rs)：ProbeX USB V2.0 `probe-rs` 补丁 `0001`–`0015`
  - [`patches/openfpgaloader/`](patches/openfpgaloader)：[openFPGALoader Raw JTAG 支持指南](patches/openfpgaloader/README.md)

---

## 源码编译、检查与测试

`./`（Rust `1.87.0`）与 `desktop/`（Rust `1.98.1`）是两个独立的 Cargo 工作区，请在各自目录内执行 `cargo`：

```bash
# 在 ./ 目录下执行
git submodule update --init --recursive
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 编译核心可执行文件（产物位于 target/release/）
cargo build --release -p probex-cli -p probex-gdbserver -p probex-mcp

# 可选特性：开启内置 Arm Cortex-M 烧录目录、MCP HTTP 传输与 probexd 守护进程
cargo build --release -p probex-cli --features cortex-m
cargo build --release -p probex-gdbserver --features cortex-m
cargo build --release -p probex-mcp --features "cortex-m-bundled,http"
cargo build --release -p probex-runtime --bin probexd --features cortex-flash
```

```bash
# 在 desktop/ 目录下执行
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked --bins
```

> 硬件相关测试均已标记 `#[ignore]`，无需连接实物探针即可安全运行 `cargo test`。

---

## Rust 工作区与后端模块

根 [Cargo 工作区](Cargo.toml) 和 [Desktop 工作区](desktop/Cargo.toml) 都依赖 [probex-backend](https://github.com/probex-embedded/probex-backend) 子模块。下表同时列出前端与后端的主要组件。

| Crate | 类型 | 职责说明 | 文档 |
|---|---|---|---|
| `probex-cli` | 可执行程序 | 探针诊断、交互式/自动化调试、内存读写、Flash 烧录、RTT 与 GPIO | [简体中文](cli/README.zh-CN.md) · [English](cli/README.md) |
| `probex-gdbserver` | 可执行程序 + 库 | 支持 USB 与 TCP 探针的 GDB RSP 调试服务，内置 Flash 烧录引擎与 `.hpscript` 板级脚本 | [简体中文](crates/probex-gdbserver/README.zh-CN.md) · [English](crates/probex-gdbserver/README.md) |
| `probex-mcp` | 可执行程序 + 库 | 面向 AI 的 MCP 服务端（stdio / Streamable HTTP），提供 29 个安全标注工具 | [简体中文](crates/probex-mcp/README.zh-CN.md) · [English](crates/probex-mcp/README.md) |
| `probex-runtime` | 库 + `probexd` | 统一会话引擎、客户端运行时与本地多工具共享守护进程 `probexd` | — |
| `probex-transport-native` | 库 | 基于 `nusb` 的 USB 传输、TCP 和 Unix 流代理 | [后端集成](https://github.com/probex-embedded/probex-backend/blob/main/docs/INTEGRATION.md) |
| `probex-core` | 库 | ProbeX V2.0 协议编解码与 Arm / RISC-V / WCH / Raw / cJTAG / RTT 调试引擎 | [INTERFACE.md](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-core/INTERFACE.md) |
| `probex-proto` | 库 | 上位机共享协议、会话、目标状态、电气控制与结构化错误类型 | — |
| `probex-cortex` | 库 | 可移植 Cortex-M 镜像解析、CMSIS DFP / FLM 与 Flash 烧录引擎 | — |
| `probex-devices` | 库 | 独立 SPI NOR 与 FPGA 烧录引擎及离线器件目录 | — |
| `probex-symbols` | 库 | ELF/DWARF 符号、SEGGER RTT 符号定位与 CMSIS-SVD 外设解析服务 | — |
| `probex-script` | 库 | 器件无关的 `.hpscript` 目标初始化脚本解析器与虚拟机 | [简体中文](docs/hpscript.zh-CN.md) · [English](docs/hpscript.md)（[HPM 板级脚本](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.zh-CN.md)） |
| `probex-device-picker` | 库 | CLI 与 GDB Server 共用的图形化目标搜索选择窗口 | — |
| `probex-targets` | 库 | CLI / GDB / Desktop 共用的 RISC-V 目标板卡目录与连接配置 | [目录](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/boards.json) |
| `rsp` | 库 | GDB Remote Serial Protocol (RSP) 服务端/客户端编解码器 | — |
| `hpm-rtt` | 库 | HPMicro 目标芯片软件 SEGGER RTT 辅助传输库 | — |
| `rv32-breakpoint-step` | 库 | RV32 断点替换与单步指令规划库 | [说明文档](https://github.com/probex-embedded/probex-backend/blob/main/crates/rv32-breakpoint-step/README.md) |

---

## 开发者与硬件参考细则

以下深入技术说明已整理至 [开发者与硬件参考笔记](docs/DEVELOPER-NOTES.zh-CN.md)（[English](docs/DEVELOPER-NOTES.md)），便于日常阅读与维护分离：

- CI 构建、版本号生成规则与 `BUILD-INFO.json` / `SHA256SUMS` 发版校验
- akaLink Lite 电平转换（VTref 跟随）与 CH32X315 / CH32V407VET6 的 SDI ↔ RVSWD 切换机制
- RV32 / Cortex-M 原生调试原语（`STOP_SNAPSHOT`、`DM_READV`、`DM_WALK`、`WAIT_STOP_SNAPSHOT`、`qProbeXContext`）
- JTAG / cJTAG OScan1 合包批处理、Linux `nusb-events` 预提交策略、台架 HIL 性能测试命令与 `RuntimeClient` 会话生命周期说明

---

## 许可证

ProbeX 原创代码采用 [BSD-3-Clause](LICENSE)。第三方代码、补丁及编程算法保留各自的许可条款。详见 [第三方说明](THIRD_PARTY.md)。

### SWD 链路检查

启用 Cortex-M 功能并连接支持批处理的探针后，执行
`probex-cli --daemon off --probe tcp://HOST:7799 --transport swd --clock-hz 20000000 swd-check 513`，
或在暂停的 Cortex-M SWD GDB 会话中执行 `monitor swd-check 513`。
命令校验 1 至 4096 次 DPIDR 读取（默认 256 次），显示包数与耗时（微秒）。
原生 TCP 连接可以预读独立请求。结果仅衡量链路读取，不代表内存写入或烧录速度。
