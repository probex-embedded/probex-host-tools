# ProbeX 上位机工具使用指南

[English](USER-GUIDE.md) | [简体中文](USER-GUIDE.zh-CN.md) · [← 返回上位机工具首页](../README.zh-CN.md)

先用 USB 或 TCP 连接探针，确认固件、调试接口和目标供电，再按任务选择烧录、调试、日志、自动化或 AI 协作流程。已下载便携包的用户可直接从[首次连接](#3-5-分钟首次上手自检与认探针)开始。

---

## 目录

1. [30 秒选对工具](#1-30-秒选对工具)
2. [环境准备与编译安装](#2-环境准备与编译安装)
3. [5 分钟首次上手（自检与认探针）](#3-5-分钟首次上手自检与认探针)
   - [通过以太网连接 ProbeX](#probex-ethernet)
4. [常见场景实战](#4-常见场景实战)
   - [场景 A：烧录固件（MCU / 开发板 / SPI NOR / FPGA）](#场景-a烧录固件mcu--开发板--spi-nor--fpga)
   - [场景 B：连接 GDB / VS Code / CLion 断点调试](#场景-b连接-gdb--vs-code--clion-断点调试)
   - [场景 C：查看 SEGGER RTT 实时日志与终端交互](#场景-c查看-segger-rtt-实时日志与终端交互)
   - [场景 D：命令行手调、CI 自动化与硬件测量（`probex-cli`）](#场景-d命令行手调ci-自动化与硬件测量probex-cli)
   - [场景 E：接入 AI 编程助手与人机协同调试（`probex-mcp` + Desktop + `probexd`）](#场景-e接入-ai-编程助手与人机协同调试probex-mcp--desktop--probexd)
   - [场景 F：配合 OpenOCD / `probe-rs` / `openFPGALoader` / Vivado XVC](#场景-f配合-openocd--probe-rs--openfpgaloader--vivado-xvc)
5. [常见问题与故障排查](#5-常见问题与故障排查)
6. [各工具详细手册导航](#6-各工具详细手册导航)

---

## 1. 30 秒选对工具

按任务选择工具。桌面主程序和两个独立烧录器都位于发布包中。

| 我想做什么 | 推荐工具 | 一句话说明 |
|---|---|---|
| 查看引脚图、烧录 MCU、运行 GDB、查看 RTT/UART、采样变量、检视内存或审批 AI 请求 | **`probex-desktop`** | 可选择 USB 或 TCP 探针，UART 使用本机串口 |
| 烧录外部 SPI NOR 或 FPGA、启动 Vivado XVC | **`probex-spi-programmer`** / **`probex-fpga-programmer`** | 独立应用，各自选择本机 USB 探针 |
| 终端里快速读写内存/寄存器、烧录、测 RAM 速度、操作 GPIO 或写 CI/HIL 脚本 | **`probex-cli`** | 支持交互式 Shell，也支持 `--non-interactive` + JSON/JSONL 自动化 |
| 用 GDB 命令行、VS Code、CLion 等 IDE 单步断点调试并 `load` 烧录 | **`probex-gdbserver`** | 支持 USB 与 TCP 探针的标准 GDB RSP 服务，支持 RISC-V 与 Arm Cortex-M |
| 让 Claude Code、Cursor、Antigravity、Codex 等 AI 助手调试真机、看外设与画实时波形 | **`probex-mcp`** | MCP（stdio / Streamable HTTP）服务端，提供 29 个带安全标注的调试工具 |
| 让多个工具（如 Desktop + MCP + CLI）安全共享探针并由人类前台审批高危操作 | **`probexd`** | Unix 上的共享后台服务，可由 Desktop 启动并托管 |
| 继续使用既有 OpenOCD / `probe-rs` / `openFPGALoader` 工作流 | **`patches/`** | 针对上游开源工具的 ProbeX USB V2.0 驱动补丁 |

> **探针连接与共享**
> - USB 或 TCP 决定如何访问探针。直接连接时，请先结束占用同一探针的其他会话。
> - 使用 **Unix 共享模式** 时，Desktop 会先检查已有的 `probexd` 端点，未发现可用端点时尝试启动受管服务。连接外部服务后，须先完成 Human 核验才能审批。CLI 和 MCP 使用 `--daemon auto` 时可通过该服务共享探针、同步实时视图并提交审批。Windows 或 Daemon 不可用时，Desktop 使用进程内运行时。

---

## 2. 环境准备与编译安装

### 2.1 Rust 工具链注意（两个独立工作区）

从源码构建前，在仓库根目录执行 `git submodule update --init --recursive`，获取 `third_party/probex-backend`。根目录和 `desktop/` 工作区各自通过 `rust-toolchain.toml` 锁定 Rust 版本。

| 工作区目录 | 锁定 Rust 版本 | 包含的工具 |
|---|---|---|
| `./` | `1.87.0` | `probex-cli`、`probex-gdbserver`、`probex-mcp`、`probexd` 及底层库 |
| `desktop/` | `1.98.1` | `probex-desktop`、`probex-spi-programmer`、`probex-fpga-programmer` |

> **务必进入对应目录再运行 `cargo`**。

### 2.2 编译核心工具（推荐完整特性组合）

部分功能（如 Arm Cortex-M 烧录目录、MCP HTTP 服务、`probexd` 后台服务）通过 Cargo feature 控制，按需开启即可：

```bash
# 1. 编译 CLI、GDB Server、MCP 与 probexd（在 ./ 目录下执行）

# 仅 RISC-V / WCH 基础版本：
cargo build --release -p probex-cli -p probex-gdbserver -p probex-mcp

# 推荐：启用 Arm Cortex-M 内置烧录目录 + MCP HTTP + probexd 后台服务
cargo build --release -p probex-cli --features cortex-m
cargo build --release -p probex-gdbserver --features cortex-m
cargo build --release -p probex-mcp --features "cortex-m-bundled,http"
cargo build --release -p probex-runtime --bin probexd --features cortex-flash
```

编译产物位于 `./target/release/`（`probex-cli`、`probex-gdbserver`、`probex-mcp`、`probexd`）。

```bash
# 2. 进入独立工作区编译 Desktop。
cd desktop
cargo build --release --locked --bins

# 如需在 Desktop 内置开启可选的本机 Streamable HTTP MCP：
cargo build --release --locked --features embedded-mcp-http
```

三个桌面应用的编译产物位于 `desktop/target/release/`。

> 在 Unix 上，可将 `probexd` 放在 `probex-desktop` 同一目录下，或用 `PROBEX_PROBEXD` 指定可执行文件路径，由 Desktop 启动并托管。

### 2.3 系统 USB 权限配置

只通过 TCP 连接时可以跳过本节。使用 USB 探针或通过 USB 更新探针固件时再配置相应的设备权限。

- **Windows**：ProbeX 使用标准 WinUSB 接口，通常插上即可识别。
- **macOS**：开箱即用，无需额外驱动。
- **Linux**：普通用户默认无权直接访问 USB 裸设备，建议配置一条 udev 规则（ProbeX 固件 USB VID 为 `0x34b7`，运行态 PID 为 `0x8003`，兼容旧版过渡 PID `0xe001`）：

```bash
sudo tee /etc/udev/rules.d/99-probex.rules <<'EOF'
# ProbeX USB V2.0 Debug Probes
SUBSYSTEM=="usb", ATTR{idVendor}=="34b7", ATTR{idProduct}=="8003", MODE="0666", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="34b7", ATTR{idProduct}=="e001", MODE="0666", TAG+="uaccess"
EOF

sudo udevadm control --reload-rules
sudo udevadm trigger
```

配置后重新插拔一次 ProbeX 即可生效。

---

## 3. 5 分钟首次上手（自检与认探针）

### ProbeX Ethernet

把网络探针接入电脑可访问的网络。下文用 `192.168.11.30` 举例，请替换为实际地址。使用有权访问的局域网，并在操作目标板前核对探针地址。

1. 打开 Desktop 的 **调试器** 页，切换到 **TCP**。已知地址时输入 IPv4 地址或可解析的主机名，点击 **连接**。默认端口为 `7799`，其他端口请填写 `主机名:端口`。
2. 地址未知时，点击 **扫描局域网**。默认同时扫描 **所有网卡** 的 TCP `7799`，也可选择单张网卡。大网段仅扫描各网卡所在的 `/24`。在合并列表中核对产品名和地址，点击对应行的 **连接**。
3. 在 **连接与固件** 中确认网络地址和固件信息。再按目标板的接线选择 JTAG、cJTAG 或 SWD。详见 [Desktop 连接示例](../desktop/README.zh-CN.md#tcp-连接与局域网发现)。

![Desktop 在所选网段发现两台网络探针（模拟数据）](../desktop/docs/screenshots/discovery.zh-CN.png)

命令行使用带协议和端口的完整地址。以下命令读取探针信息，无需连接目标芯片。

```sh
probex-cli --probe tcp://192.168.11.30:7799 probe-info
```

| 连接方向 | 默认端口或示例 | 设置位置 |
|---|---|---|
| 上位机或 `probexd` → 以太网探针 | `192.168.11.30:7799` | Desktop 的 TCP 地址或 `--probe tcp://192.168.11.30:7799` |
| GDB / IDE → GDB Server | `127.0.0.1:3333` | GDB 的 `target remote`，服务端的 `--bind` 与 `--port` |
| AI 客户端 → 可选的 MCP HTTP 服务 | `http://127.0.0.1:8765/mcp` | MCP 客户端配置，使用 stdio 时无需此端口 |

`probex-cli probes`、`probex-gdbserver --list-probes`、MCP 的 `list` 和 `--probe any` 只使用 USB 列表。TCP 可用于目标调试与烧录。探针自身的 [UF2 固件更新](../cli/README.zh-CN.md#通过-usb-更新-probex-ethernet-固件) 需要 USB。

### USB 探针与接线检查

1. 将探针通过 USB 连接到电脑，打开 `probex-desktop` 的 **调试器** 页。
2. 在 **USB** 模式下选择探针。设备未出现时，点击 **刷新探针** 或顶栏刷新按钮。
3. 核对探针与目标板信息。
   - 在 **连接与固件** 中确认型号、序列号、固件版本与接口时钟。
   - 对于有接线图的板型，点击 **引脚分布…** 并选择接口，按高亮引脚核对接线。
   - **目标电压与电平**：支持电平调节的探针（如 HSLink Pro）会实时显示目标板 **VTref**。确认电压正常且无掉压告警；需要切换固定电平或自动跟随 VTref 时，调整后点击 **应用电平**。

### 在终端检查 USB 探针

```bash
# 1. 列出本机 USB 探针及其序列号和句柄
probex-cli probes

# 2. 查看探针详细能力、固件版本、VTref/IO 电压和 USB 诊断（JSON 格式）
probex-cli --probe any probe-info

# 3. 查看内置支持的目标开发板列表
probex-cli devices
```

### 选择多台 USB 探针中的一台

当电脑插着多台 ProbeX 时，建议通过 `--probe` 指定探针：

- **推荐填完整 USB 序列号**（例如 `--probe PXLITE-FB71D740`）：即使拔插或换 USB 口也能自动重新定位。
- **若两台探针恰好序列号相同**：工具会列出冲突的 `BUS:ADDR` 句柄并拒绝误连，改用 `--probe 1:17`（替换为 `probes` 输出的实际句柄）即可。
- **只有一台探针时**：用 `--probe any`（也是默认值）会自动选中。

---

## 4. 常见场景实战

### 场景 A：烧录固件（MCU / 开发板 / SPI NOR / FPGA）

#### 1. 图形化烧录（推荐）

根据目标类型打开相应的应用。`probex-desktop` 的 **烧录器** 使用顶栏选中的 USB 或 TCP 探针。两个独立烧录器各自选择 USB 探针。

- **MCU / 开发板（Programmer 页面）**：
  1. 按厂商（中英文均可）、芯片型号或开发板名搜索（内置覆盖先楫 HPMicro、STM32、NXP i.MX RT/MCX/LPC、Renesas RA、GD32/GD32VF、WCH CH32、Nordic nRF、Infineon PSoC 6、ArteryTek、NSING、XHSC 等）。多核芯片可切换目标核。
  2. 选择镜像文件：直接支持 `.elf` / `.axf`（自动按 Load Segment 物理地址写入）、`.hex` 和 `.bin`（可手动改写基址）。
  3. 需要目录外的 Cortex-M 芯片或外部 QSPI/Data Flash 时，展开 **导入设备包** 加载本地 CMSIS `.pack` / `.zip` / `.pdsc` / `.flm` / J-Link XML。
  4. 点击 **检查镜像** 在本机核对文件和地址范围。确认目标与烧录范围后再点击 **烧录并校验**。成功后可打开 GDB 服务器或停靠 RTT、UART 控制台。
  5. 反复编译时可勾选 **监视固件文件**。文件变化默认只提示。**镜像变更后自动烧录** 需要单独勾选，烧录失败或急停后自动暂停。自动烧录成功后显示通知并继续监视。取消也会暂停自动模式。切换 Flash Bank、烧录方式或基址会取消排队中的烧录并暂停自动模式。请核对写入位置后再启用。传输结束后按 **Esc** 关闭结果窗。
  6. 在烧录器或设置页点击 **导出项目…** 保存 `.probex-project.json`。迁移时请一并保留引用的镜像、脚本和符号文件。点击 **打开项目…** 或拖入文件即可恢复。点击复位并运行、擦除扇区或擦除整片或整区后，操作立即执行。项目保留本地实时采样中手动选择的架构、Hart 和 MEM-AP。
- **外部 SPI NOR Flash（`probex-spi-programmer`）**：无需经过 MCU，直接读取 JEDEC ID 与 SFDP 自动匹配芯片，支持擦写校验以及 QE / 区块保护位设置。
- **FPGA（`probex-fpga-programmer`）**：支持 Xilinx/AMD、高云、莱迪思、易灵思、安路、Intel/Altera、GateMate、ForgeFPGA 等开发板的 SRAM 易失性加载或 Flash 持久化烧录，并附带板载下载器隔离提示。

#### 2. 命令行烧录（`probex-cli`）

HPM6E8Y 请指定 `--device hpm6e8y`。4 MiB SiP NOR 使用 XPI0 第二组引脚，地址范围为 `0x80000000–0x803FFFFF`。HPM6E00EVK 的 16 MiB 外置 Flash 配置不适用。

```bash
# 烧录 HPMicro RISC-V 开发板（使用板卡内置 SDK XPI 配置，此例使用 .bin，默认写后校验）
probex-cli --non-interactive --probe any --device hpm5100evk \
  --transport jtag --clock-hz 1000000 \
  flash app.bin --base 0x80000000

# 烧录 Arm Cortex-M（编译 probex-cli 时需开启 cortex-m feature）
probex-cli --non-interactive --probe any --device STM32F030C6 \
  --transport swd --clock-hz 1000000 \
  flash app.bin --base 0x08000000
```

> HPM XPI 支持直接烧录 ELF/AXF、Intel HEX 和 BIN。ELF 和 HEX 使用镜像中的地址。多个写入区间必须校验。

---

### 场景 B：连接 GDB / VS Code / CLion 断点调试

先查阅[芯片与 Flash 支持表](flash-support.zh-CN.md)，核对 AP、Bank 和算法。Flash 软断点会擦写代码区，默认关闭。仅在需要时指定新的备份文件。

#### 1. 启动 GDB Server

在 Desktop 的 **GDB 服务器** 页选好目标，按需勾选 **允许 GDB load**，点击 **启动服务** 和 **复制命令**。页面提供内存映射与事件日志。**查看 SVD** 从本地文件列出外设摘要。

如要直接检视目标，请先停止同一探针上的其他操作。

- 在 **在线检视** 中选择调试接口以及 Hart 或 MEM-AP。通过 RAM 地址或 ELF 符号读取内存，每页最多对比 64 KiB，也可加载 SVD 检视寄存器位域。受支持的写入需确认并复核原值。写回并成功回读后，已提交的字段会清空，避免下次编辑时重复清除标志位。
- 在 **实时视图 → 本地实时采样** 中选择 32 位 Arm 或 RISC-V ELF，或输入 RAM 地址。支持定时采样的 SWD 或 RISC-V JTAG/cJTAG 链路可使用探针定时采样，Arm JTAG 请用主机轮询。可用双游标测量时间间隔，或将采样导出为 CSV。指定 SWD TARGETSEL 映射或完整 JTAG TAP 链时请使用 GDB 服务器。

**命令行方式**（`probex-gdbserver`）：

```bash
# 查看支持的板卡（RISC-V）或 Cortex-M 器件
probex-gdbserver --list-devices
probex-gdbserver --transport swd --list-devices

# 交互式启动（无参数时自动弹出搜索窗口）
probex-gdbserver

# 直接启动 RISC-V 调试（以 HPM6E00EVK 为例，默认监听 127.0.0.1:3333）
probex-gdbserver --device hpm6e00evk --probe any --transport jtag --clock-hz 1000000
probex-gdbserver --device hpm6e8y --probe any --transport jtag --clock-hz 1000000

# 直接启动 Arm Cortex-M 调试（以 STM32F030C6 为例）
probex-gdbserver --transport swd --device STM32F030C6 --probe any --clock-hz 1000000

# 多核 Arm Cortex-M（以 PSoC 6 Cortex-M4 为例，通过 --processor 和 --ap 指定核）
probex-gdbserver --probe any --device CY8C624ABZI-S2D44 \
  --vendor 'Infineon (Cypress)' --processor Cortex-M4 --ap 2 \
  --transport swd --clock-hz 30000000
```

> 使用网络探针时，将示例中的 `--probe any` 换为 `--probe tcp://192.168.11.30:7799`。服务端在 GDB 客户端连入后才打开探针，断开后释放会话。[GDB 客户端仍连接本机监听地址](../crates/probex-gdbserver/README.zh-CN.md#probex-ethernet)。

#### 2. 使用 GDB 客户端连接

另开一个终端，用对应架构的 GDB 打开带调试符号的 ELF：

```gdb
# RISC-V 用 riscv64-unknown-elf-gdb，Arm 用 arm-none-eabi-gdb
riscv64-unknown-elf-gdb build/demo.elf

(gdb) target remote 127.0.0.1:3333
(gdb) monitor status
(gdb) load
(gdb) monitor reset halt
(gdb) break main
(gdb) continue
```

> **Cortex-M 实用小技巧**：若访问 Flash 映射表之外的 SRAM 或外设区时被 GDB 拦截，在 GDB 中执行 `set mem inaccessible-by-default off` 即可。

在 **VS Code**（如 Cortex-Debug / Native Debug）或 **CLion**（Embedded GDB Server）中，只需将远程调试目标地址配置为 `127.0.0.1:3333`，并把 `probex-gdbserver` 设为启动命令或手动提前启动即可。

---

### 场景 C：查看 SEGGER RTT 实时日志与终端交互

#### 1. 在 `probex-desktop` 中使用（推荐）

打开 **控制台 → SEGGER RTT**，支持 Arm SWD/JTAG 和 RISC-V JTAG/cJTAG，与烧录器、GDB 服务器和在线检视共享目标选择。

1. **定位控制块**：
   - 有编译产物时，点 **从 ELF 获取…** 直接选中带符号表的 `.elf` / `.axf`，软件内置解析 `_SEGGER_RTT` 地址，无需安装额外工具链。
   - 没有 ELF 时，输入目标 RAM 起始地址与范围进行内存扫描。
2. **查看与桥接**：可直接在内置交互终端查看彩色日志与输入命令，也可开启本地 **Raw TCP**、**Telnet** 或 **Unix PTY** 桥接，用 `nc`、PuTTY 或常用串口助手接入。

TCP 探针不会在本机创建 CDC 串口。终端的 TCP 和 Telnet 桥接用于转发现有日志。

USB 串口日志请打开 **控制台 → UART (CDC)**。两个终端都支持搜索、录制原始字节和发送快捷命令。按 **Ctrl+反引号** 可停靠当前会话，按 **Ctrl+K** 搜索页面与操作。macOS 用 **Cmd** 代替 **Ctrl**。由本地接管输入的 RTT 终端获得焦点后，**Ctrl+C** 和 **Ctrl+D** 发送控制字节。退出时桌面端会等串口读取结束再写完录制文件。

#### 2. 在命令行读取（`probex-cli`）

```bash
# 查看上行通道 0 状态
probex-cli --non-interactive --device hpm5100evk rtt status 0

# 从上行通道 0 读取最多 128 字节
probex-cli --non-interactive --device hpm5100evk rtt read 0 --bytes 128
```

#### 3. 用空闲探针采集 SWO

接好 SWO 和地线，先配置目标引脚复用、跟踪时钟、ITM 和未格式化的 NRZ 输出。关闭探针 CDC 串口并结束其他会话。进入 **调试器 → 探针运维 → SWO / ITM**，检测支持，填写与目标一致的波特率，开始采集时选择新文件。界面实时预览 ITM 端口 0 最近 4096 字节，点**停止采集**收齐尾包。

```bash
probex-cli --daemon off --probe any swo capabilities
probex-cli --daemon off --probe any swo capture --baud 2000000 --itm-port 0 --output trace.swo
```

连接多个探针时将 `any` 换成具体探针 ID。旧版守护进程可用示例中的直连模式。旧固件不支持时返回 `supported: false`。默认被动接收不修改目标寄存器。默认持续采集到 Ctrl-C 或手动停止（0 ms）。定时采集可指定 `--duration-ms 60000` 录制一分钟。原始数据持续写入新文件，请留意磁盘空间。遇到丢包、帧错误、DMA 或写入错误时文件可能不完整。

桌面端和 CLI 按 CAPS 上限校验。宣告 RATES 时，只接受连续区间和列出的离散速率。旧固件的上限不保证区间内每个速率都可用。仅发一次 START，实际接收速率与请求值的偏差不得超过 2%。

**可选临时配置**仅适用于 STM32F103ZE。芯片 ID 和容量无法单独证明封装，请核实型号及 PB3 空闲，连接 SWD AP0 和 SWO，填写实际跟踪时钟（最大 72 MHz）。桌面端勾选临时配置，预检后确认 PB3 可用。以下 CLI 采集命令显式授权写入，时钟请按实际修改。

```sh
probex-cli --daemon off swo preview --baud 2000000 --trace-clock-hz 72000000
probex-cli --daemon off swo capture --baud 2000000 --trace-clock-hz 72000000 --configure-stm32f103ze --confirm-pb3 --itm-port 0 --output itm.swo
```

预检不写目标寄存器。TRCENA 关闭时，在 START 校验通过后才开启并读取 TPIU 原值。仅配置 ITM 端口 0，不停核，不更改 RCC、AFIO 或 ITM 锁。目标程序需自行输出数据。停止或 Ctrl-C 时按字段有条件恢复，共享跟踪门可能保持开启。复位、断连、字段冲突或强制退出可能导致恢复不完整，请核实目标状态后再试。

桌面端每次尝试都会消耗 PB3 确认，取消文件选择或启动失败后需要重新预检。若仅时钟变化，停止采集并在确认身份和复位状态后尝试恢复。共享跟踪门保持开启时 CLI 返回 `trace_retained: true`。使用旧 daemon 时请更新或指定 `--daemon off`，不会自动切换到 JTAG。

---

### 场景 D：命令行手调、CI 自动化与硬件测量（`probex-cli`）

#### 1. 交互式手调

直接运行 `probex-cli` 时，交互向导会列出 USB 探针，再引导选择目标板、调试接口和时钟。使用[网络探针](../cli/README.zh-CN.md#probex-ethernet)时，请显式指定 `--probe`，使用单条命令、`run` 或非交互式 `shell`。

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

#### 2. 自动化脚本与 JSON 输出

在 CI / HIL 脚本中，加上 `--non-interactive` 关掉一切提示，并加上 `--format json`（或 `--json`）让 `stdout` 只输出合法 JSON、诊断信息全部走 `stderr`：

```bash
# 单条命令 + JSON 输出
probex-cli --non-interactive --probe PXLITE-FB71D740 --device hpm5100evk \
  --transport jtag --clock-hz 1000000 --format json regs pc a0

# 同一会话中连续执行多条命令（保留断点、停机快照等上下文）
cat <<'EOF' > session.probex
halt
break 0x80000400 --hw
resume
wait-stop --timeout-ms 2000
regs a0 pc
EOF
probex-cli --non-interactive --device hpm5100evk run session.probex
```

脚本可直接依据退出码判断结果：`0` 成功、`1` 参数/输入错误、`2` 通信失败或超时、`3` 操作被拒绝（如未停核、校验失败）、`4` 探针不可用或被占用。

#### 3. 硬件专项实用命令

- **核级能力探测**（架构、内存通道、硬件断点/观察点槽位）：
  ```bash
  probex-cli --non-interactive --device hpm5100evk core-info --json
  ```
- **SRAM 读写吞吐测速**（备份并校验还原，需指定预留的 4 字节对齐测试 RAM）：
  ```bash
  probex-cli --non-interactive --device hpm5100evk \
    ram-speed 0x00080000 4096 --method sba --runs 3

  # Cortex-M 通过 MEM-AP 测速，请确保其他核心和 DMA 不使用测试区。
  probex-cli --non-interactive --probe "$PROBE" --transport swd --ap 0 \
    ram-speed "$SCRATCH_RAM_ADDR" 4096 --method auto --runs 3
  ```
- **探针独立 GPIO / PIN 测量与脉冲**（无需连接目标 MCU 调试口，定时由固件精确执行）：
  ```bash
  probex-cli gpio capabilities
  probex-cli gpio read --instance 0 --instance 1 --bias pull-up
  probex-cli gpio pulse --instance 0 --level 1 --duration-us 40000
  probex-cli gpio capture --instance 1 --edge both --duration-us 500000
  ```
- **原始 JTAG 位流扫描**：
  ```bash
  probex-cli --non-interactive --mode raw --transport jtag --clock-hz 10000000 scan 8 01 ff
  ```

---

### 场景 E：接入 AI 编程助手与人机协同调试（`probex-mcp` + Desktop + `probexd`）

如果你想让 **Claude Code、Cursor、Antigravity、Codex** 等 AI 助手帮你排查 HardFault、读外设寄存器、刷固件、看 RTT 或画实时变量波形，推荐以下标准配置流程：

#### 第 1 步：把 `probex-mcp` 配进你的 AI 客户端

先在 Desktop 顶栏选中探针，再打开 **AI 控制中心 → 接入 AI 助手（MCP）**，选择 `probex-mcp`，点击 **一键复制配置**。**测试连接** 检查 MCP 握手与工具列表。使用网络探针时，请核对生成的 `--probe` 地址，再用 [`probex_probe_discover` 的 `status` 操作](../crates/probex-mcp/README.zh-CN.md#probex-ethernet)检查探针。

以下手动配置适用于一台 USB 探针。使用以太网时，把 `any` 换成完整地址，例如 `tcp://192.168.11.30:7799`。

```json
{
  "mcpServers": {
    "probex": {
      "command": "/绝对路径/probex-host-tools/target/release/probex-mcp",
      "args": ["--probe", "any"]
    }
  }
}
```

> 如需用 Streamable HTTP 传输，编译时开启 `--features http` 并运行：
> `probex-mcp --transport http --bind 127.0.0.1 --port 8765`（绑定非回环地址时必须附加 `--auth-token`）。

#### 第 2 步：推荐“Desktop + `probexd` + MCP”协同模式

在 Unix 上，让 Desktop 和 AI 助手连接同一个 `probexd`。在 AI 控制中心确认使用的是受管服务，或已对外部服务完成 Human 核验。

1. **人类审批守门**：AI 调用高危操作（修改目标电压 `probex_probe_power_set`、切 Bootloader `probex_probe_bootloader`、整片擦除等）时，Desktop 的 **AI 控制中心** 会弹出强类型审批卡片，由你决定 **允许一次** 或 **拒绝**；全局顶部操作条也支持一键开启 **只读锁** 或 **紧急中止**。
2. **实时视图（Live View）**：当 AI 调用 `probex_view` 或 `probex_cpu_monitor` 采集变量、波形、任务切换与 CPU 占用时，数据会实时推送到 Desktop 的 **实时视图** 页面，支持数字表盘、趋势图、波形图、数字时序、事件时间线、调用栈与异常快照。
3. **共享探针。** Desktop 在本地按探针仲裁独占任务，Daemon 通过租约协调不同客户端。其他客户端持有控制权时，请求可能返回探针忙，待租约释放后再重试。

#### 第 3 步：自定义安全策略（可选）

`probexd` 启动时会读取 `~/.config/ProbeX/daemon-policy.toml`（Linux/macOS 支持 `XDG_CONFIG_HOME`），可持久化限制 AI 权限：

```toml
read_only = false
allow_power_control = false
max_voltage_mv = 3300
allow_bootloader = false
allow_erase_chip = false
allowed_artifact_root = "/home/you/projects"
```

`probex-cli`、`probex-gdbserver` 和 `probex-mcp` 都支持 `--daemon`。使用网络探针时，[共享会话](Linux-Daemon.zh-CN.md)的各客户端请使用相同的 TCP 地址。

- `auto`（默认）尝试连接本机 `probexd`，默认套接字不存在或拒绝连接时回退到进程内运行时。
- `required` 或显式套接字路径要求守护进程可用，连接失败即报错。
- `off` 跳过守护进程，按 `--probe` 指定的 USB 或 TCP 地址直连。

---

### 场景 F：配合 OpenOCD / `probe-rs` / `openFPGALoader` / Vivado XVC

- **Vivado XVC**：无需装驱动，直接在 `probex-fpga-programmer` 的 **Vivado XVC** 标签页启动本地服务，在 Xilinx Vivado Hardware Manager 中执行 **Add Xilinx Virtual Cable (XVC)** 连接即可。
- **OpenOCD / `probe-rs` / `openFPGALoader`**：对应上游源码补丁和说明位于 [`./patches/`](../patches/)：
  - OpenOCD：[`patches/openocd/`](../patches/openocd/)
  - `probe-rs`：[`patches/probe-rs/`](../patches/probe-rs/)
  - `openFPGALoader`：[`patches/openfpgaloader/README.md`](../patches/openfpgaloader/README.md)

---

## 5. 常见问题与故障排查

| 现象 / 报错 | 常见原因 | 解决方法 |
|---|---|---|
| **扫描不到网络探针** | 超出本机所在的 `/24`、达到扫描上限或端口不同 | 刷新网卡，单选探针所在的网卡重试。对于扫描范围外的地址或自定义端口，直接填写 `主机名:端口` |
| **TCP 连接失败** | 地址已变化、主机名无法解析或端口不可达 | 核对 DHCP 分配的 IP 和端口，先用 IP 执行 `probex-cli --probe tcp://192.168.11.30:7799 probe-info`，再检查网络路径和防火墙 |
| **从 USB 切到 TCP 后探针忙** | 其他会话仍持有探针 | 停止调试或采集并关闭原会话。客户端异常退出时，ProbeX Ethernet 可能需要等待 30 秒空闲超时 |
| **USB 接口忙 / Probe busy**（CLI 退出码 `4`） | 另一个进程（Desktop、CLI、GDB Server、MCP）正在直连占用该探针 | 方案 1：关闭或 `disconnect` 占用方；方案 2：用 `probex-desktop` 启动托管 `probexd`，让各工具共享同一探针 |
| **Linux 下提示 Permission denied / 找不到探针** | 缺少 USB 设备访问权限 | 配置第 2.3 节的 `/etc/udev/rules.d/99-probex.rules` 并重插探针 |
| **找到多个相同序列号的探针** | 多台探针烧录了相同序列号 | 运行 `probex-cli probes` 获取每台的 `BUS:ADDR` 句柄，改用 `--probe 1:17` 精确指定 |
| **连不上目标板 / SWD 或 JTAG 通信超时** | 接线错误、未供电、时钟过高、接口或 AP 选错 | 1. 在 Desktop 打开 **引脚分布** 核对接线；2. 用 `probe-info` 确认 **VTref** 正常；3. 把 `--clock-hz` 降到 `100000`–`1000000` 测试；4. 多核 Arm 检查 `--ap` / `--processor` |
| **编译后没有 Cortex-M 烧录或 `probexd` 编不出来** | 漏开 Cargo feature 或在错误目录运行 `cargo` | 在 `./` 下加上 `--features cortex-m` / `cortex-m-bundled` / `cortex-flash`；编译 Desktop 必须在 `desktop/` 下执行 |
| **`watch caps` 报错 / 断点或寄存器写失败** | 目标核仍在运行，未处于停机状态 | 先执行 `halt` 再查询观察点能力或修改寄存器 |
| **Linux 下 Desktop 无法切换简体中文** | 系统缺少可用 CJK 字体 | 安装中文字体包（如 Noto Sans CJK / WenQuanYi），或设置环境变量 `PROBEX_CJK_FONT=/字体路径.ttf` 后重启 |
| **Desktop 顶部出现红色外部 `probexd` 告警** | 端口上已有非本 Desktop 拉起的外部 `probexd` 进程 | 在告警卡片核对 PID/命令行后，输入该外部 `probexd` 终端打印的 Human TTY 挑战码，或点击确认“终止并重启为受管 Daemon” |

---

## 6. 各工具详细手册导航

当你需要查阅某个工具的完整参数表、协议细节或高级功能时，可继续阅读对应专篇手册：

- **桌面客户端**：[`desktop/README.zh-CN.md`](../desktop/README.zh-CN.md)（[English](../desktop/README.md)）
- **命令行工具**：[`cli/README.zh-CN.md`](../cli/README.zh-CN.md)（[English](../cli/README.md)）
- **GDB 调试服务**：[`crates/probex-gdbserver/README.zh-CN.md`](../crates/probex-gdbserver/README.zh-CN.md)（[English](../crates/probex-gdbserver/README.md)）
- **`.hpscript` 脚本完整指南**：[`docs/hpscript.zh-CN.md`](hpscript.zh-CN.md)（[English](hpscript.md)） · [HPM 板级脚本目录](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-script/board/scripts/README.zh-CN.md)
- **AI MCP 服务端**：[`crates/probex-mcp/README.zh-CN.md`](../crates/probex-mcp/README.zh-CN.md)（[English](../crates/probex-mcp/README.md)）
- **HPM XPI NOR Flashloader**：[`flashloader/README.zh-CN.md`](../flashloader/README.zh-CN.md)（[English](../flashloader/README.md)）
