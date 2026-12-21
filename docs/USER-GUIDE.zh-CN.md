# ProbeX 上位机工具使用指南

[English](USER-GUIDE.md) | [简体中文](USER-GUIDE.zh-CN.md) · [← 返回上位机工具首页](../README.zh-CN.md)

这是一份面向日常开发者的 **ProbeX 上位机全家桶使用指南**。无论你是第一次插上 ProbeX 调试器，还是想用它烧录芯片、接 GDB/VS Code 断点调试、看 SEGGER RTT 日志、写自动化测试脚本，或者让 AI 编程助手安全地操作真机，都可以从这里按场景直接上手。

---

## 目录

1. [30 秒选对工具](#1-30-秒选对工具)
2. [环境准备与编译安装](#2-环境准备与编译安装)
3. [5 分钟首次上手（自检与认探针）](#3-5-分钟首次上手自检与认探针)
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

`./` 提供了 5 个核心可执行程序，以及面向第三方开源调试器的补丁。日常使用只需按你的目标挑选即可：

| 我想做什么 | 推荐工具 | 一句话说明 |
|---|---|---|
| 查看引脚图、烧录 MCU/SPI NOR/FPGA、运行 GDB、查看 RTT/UART 日志、采样变量、检视内存或审批 AI 请求 | **`probex-desktop`** | 跨平台桌面客户端，支持项目文件和固件监视 |
| 终端里快速读写内存/寄存器、烧录、测 RAM 速度、操作 GPIO 或写 CI/HIL 脚本 | **`probex-cli`** | 支持交互式 Shell，也支持 `--non-interactive` + JSON/JSONL 自动化 |
| 用 GDB 命令行、VS Code、CLion 等 IDE 单步断点调试并 `load` 烧录 | **`probex-gdbserver`** | 直连 USB 的标准 GDB RSP 服务，支持 RISC-V 与 Arm Cortex-M |
| 让 Claude Code、Cursor、Antigravity、Codex 等 AI 助手调试真机、看外设与画实时波形 | **`probex-mcp`** | MCP（stdio / Streamable HTTP）服务端，提供 29 个带安全标注的调试工具 |
| 让多个工具（如 Desktop + MCP + CLI）安全共享探针并由人类前台审批高危操作 | **`probexd`** | Unix 上的共享后台服务，可由 Desktop 启动并托管 |
| 继续使用既有 OpenOCD / `probe-rs` / `openFPGALoader` 工作流 | **`patches/`** | 针对上游开源工具的 ProbeX USB V2.0 驱动补丁 |

> **关于探针独占与共享的小知识**
> - 使用 **USB 直连** 时，同一时刻只能有一个进程占用探针接口。其他工具尝试打开已占用的接口时会提示繁忙。
> - 使用 **Unix 共享模式** 时，Desktop 会先检查已有的 `probexd` 端点，未发现可用端点时尝试启动受管服务。连接外部服务后，须先完成 Human 核验才能审批。CLI 和 MCP 使用 `--daemon auto` 时可通过该服务共享探针、同步实时视图并提交审批。Windows 或 Daemon 不可用时，Desktop 使用进程内运行时。

---

## 2. 环境准备与编译安装

### 2.1 Rust 工具链注意（两个独立工作区）

仓库内有两个独立的 Cargo 工作区，各自通过 `rust-toolchain.toml` 锁定了不同的 Rust 版本：

| 工作区目录 | 锁定 Rust 版本 | 包含的工具 |
|---|---|---|
| `./` | `1.87.0` | `probex-cli`、`probex-gdbserver`、`probex-mcp`、`probexd` 及底层库 |
| `desktop/` | `1.98.1` | `probex-desktop` 桌面客户端 |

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
cargo build --release --locked

# 如需在 Desktop 内置开启可选的本机 Streamable HTTP MCP：
cargo build --release --locked --features embedded-mcp-http
```

编译产物位于 `desktop/target/release/probex-desktop`。

> 在 Unix 上，可将 `probexd` 放在 `probex-desktop` 同一目录下，或用 `PROBEX_PROBEXD` 指定可执行文件路径，由 Desktop 启动并托管。

### 2.3 系统 USB 权限配置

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

插上 ProbeX USB 线后，先确认电脑已识别到探针、固件正常、目标板电压（VTref）无误。

### 方式一：用 `probex-desktop`（最直观）

1. 启动 `probex-desktop`，默认进入 **调试器（Debugger）** 页面。
2. 在设备列表中选中你的探针（如果未立刻出现，点击 **刷新 USB**）。
3. 重点检查三项信息：
   - **连接与固件**：确认产品名、序列号、固件版本与支持的接口/最高时钟。
   - **引脚分布（Pinout）**：点击 **引脚分布…**，选择你准备使用的接口（如 `SWD`、`JTAG`、`cJTAG`、`WCH SDI`、`UART`、`SPI`），对照高亮引脚核对杜邦线。
   - **目标电压与电平**：支持电平调节的探针（如 HSLink Pro）会实时显示目标板 **VTref**。确认电压正常且无掉压告警；需要切换固定电平或自动跟随 VTref 时，调整后点击 **应用电平**。

### 方式二：用 `probex-cli`（最快终端自检）

```bash
# 1. 列出当前接入的 ProbeX 探针（产品名、序列号、USB BUS:ADDR 句柄）
probex-cli probes

# 2. 查看探针详细能力、固件版本、VTref/IO 电压和 USB 诊断（JSON 格式）
probex-cli --probe any probe-info

# 3. 查看内置支持的目标开发板列表
probex-cli devices
```

### 多台探针同时接入时怎么选？

当电脑插着多台 ProbeX 时，建议通过 `--probe` 指定探针：

- **推荐填完整 USB 序列号**（例如 `--probe PXLITE-FB71D740`）：即使拔插或换 USB 口也能自动重新定位。
- **若两台探针恰好序列号相同**：工具会列出冲突的 `BUS:ADDR` 句柄并拒绝误连，改用 `--probe 1:17`（替换为 `probes` 输出的实际句柄）即可。
- **只有一台探针时**：用 `--probe any`（也是默认值）会自动选中。

---

## 4. 常见场景实战

### 场景 A：烧录固件（MCU / 开发板 / SPI NOR / FPGA）

#### 1. 图形化烧录（推荐）

打开 `probex-desktop`，按目标类型选择页面：

- **MCU / 开发板（Programmer 页面）**：
  1. 按厂商（中英文均可）、芯片型号或开发板名搜索（内置覆盖先楫 HPMicro、STM32、NXP i.MX RT/MCX/LPC、Renesas RA、GD32/GD32VF、WCH CH32、Nordic nRF、Infineon PSoC 6、ArteryTek、NSING、XHSC 等）。多核芯片可切换目标核。
  2. 选择镜像文件：直接支持 `.elf` / `.axf`（自动按 Load Segment 物理地址写入）、`.hex` 和 `.bin`（可手动改写基址）。
  3. 需要目录外的 Cortex-M 芯片或外部 QSPI/Data Flash 时，展开 **导入设备包** 加载本地 CMSIS `.pack` / `.zip` / `.pdsc` / `.flm` / J-Link XML。
  4. 点击 **校验配置**，再点 **烧录并校验**。成功后可点 **打开 GDB** 进入服务配置，或通过 **停靠 RTT**、**停靠 UART** 在烧录器下方打开控制台。
  5. 反复编译时可勾选 **监视固件文件**。文件变化默认只提示。**镜像变更后自动烧录** 需要单独勾选，烧录失败或急停后自动暂停。自动烧录成功后显示通知并继续监视。取消也会暂停自动模式。切换 Flash Bank、烧录方式或基址会取消排队中的烧录并暂停自动模式。请核对写入位置后再启用。传输结束后按 **Esc** 关闭结果窗。
  6. 在烧录器或设置页点击 **导出项目…** 保存 `.probex-project.json`。迁移时请一并保留引用的镜像、脚本和符号文件。点击 **打开项目…** 或拖入文件即可恢复。请先关闭擦除或复位确认窗。项目保留本地实时采样中手动选择的架构、Hart 和 MEM-AP。
- **外部 SPI NOR Flash（SPI NOR 页面）**：无需经过 MCU，直接读取 JEDEC ID 与 SFDP 自动匹配芯片，支持擦写校验以及 QE / 区块保护位设置。
- **FPGA（FPGA 页面）**：支持 Xilinx/AMD、高云、莱迪思、易灵思、安路、Intel/Altera、GateMate、ForgeFPGA 等开发板的 SRAM 易失性加载或 Flash 持久化烧录，并附带板载下载器隔离提示。

#### 2. 命令行烧录（`probex-cli`）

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

# 直接启动 Arm Cortex-M 调试（以 STM32F030C6 为例）
probex-gdbserver --transport swd --device STM32F030C6 --probe any --clock-hz 1000000

# 多核 Arm Cortex-M（以 PSoC 6 Cortex-M4 为例，通过 --processor 和 --ap 指定核）
probex-gdbserver --probe any --device CY8C624ABZI-S2D44 \
  --vendor 'Infineon (Cypress)' --processor Cortex-M4 --ap 2 \
  --transport swd --clock-hz 30000000
```

> **按需占用特性**：`probex-gdbserver` 启动后只绑定监听端口，**直到 GDB 客户端真正连入时才打开 USB 探针**，断开 GDB 后即自动释放。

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

USB 串口日志请打开 **控制台 → UART (CDC)**。两个终端都支持搜索、录制原始字节和发送快捷命令。按 **Ctrl+反引号** 可停靠当前会话，按 **Ctrl+K** 搜索页面与操作。macOS 用 **Cmd** 代替 **Ctrl**。由本地接管输入的 RTT 终端获得焦点后，**Ctrl+C** 和 **Ctrl+D** 发送控制字节。退出时桌面端会等串口读取结束再写完录制文件。

#### 2. 在命令行读取（`probex-cli`）

```bash
# 查看上行通道 0 状态
probex-cli --non-interactive --device hpm5100evk rtt status 0

# 从上行通道 0 读取最多 128 字节
probex-cli --non-interactive --device hpm5100evk rtt read 0 --bytes 128
```

---

### 场景 D：命令行手调、CI 自动化与硬件测量（`probex-cli`）

#### 1. 交互式手调

直接运行 `probex-cli` 会按序引导选择探针、目标板（有桌面环境弹搜索框，纯终端切回命令行输入）、调试口与时钟，然后进入交互 Shell：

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

最简单的方法是打开 `probex-desktop` → 进入 **AI 控制中心（AI Control）** → 在 **接入 AI 助手（MCP）** 卡片中选好本机 `probex-mcp` 路径，点击 **复制配置** 并点击 **测试连接** 验证握手。

也可以手动在 AI 客户端的 MCP 配置中加入：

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

此外，`probex-cli` 与 `probex-mcp` 均支持 `--daemon auto|required|off|<路径>`：
- `auto`（默认）：如果已有 `probexd` 在运行就接入，没有则回退到进程内直连 USB（不会自动拉起 `probexd`）。
- `required`：强制必须经由 `probexd`，连不上直接以退出码 `2` 报错，绝不静默回退。
- `off`：强制跳过 `probexd`，直接独占 USB。

---

### 场景 F：配合 OpenOCD / `probe-rs` / `openFPGALoader` / Vivado XVC

- **Vivado XVC**：无需装驱动，直接在 `probex-desktop` 的 **FPGA → Vivado XVC** 标签页启动本地服务，在 Xilinx Vivado Hardware Manager 中执行 **Add Xilinx Virtual Cable (XVC)** 连接即可。
- **OpenOCD / `probe-rs` / `openFPGALoader`**：对应上游源码补丁和说明位于 [`./patches/`](../patches/)：
  - OpenOCD：[`patches/openocd/`](../patches/openocd/)
  - `probe-rs`：[`patches/probe-rs/`](../patches/probe-rs/)
  - `openFPGALoader`：[`patches/openfpgaloader/README.md`](../patches/openfpgaloader/README.md)

---

## 5. 常见问题与故障排查

| 现象 / 报错 | 常见原因 | 解决方法 |
|---|---|---|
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
- **`.hpscript` 脚本完整指南**：[`docs/hpscript.zh-CN.md`](hpscript.zh-CN.md)（[English](hpscript.md)） · [HPM 板级脚本目录](../crates/probex-script/board/scripts/README.zh-CN.md)
- **AI MCP 服务端**：[`crates/probex-mcp/README.zh-CN.md`](../crates/probex-mcp/README.zh-CN.md)（[English](../crates/probex-mcp/README.md)）
- **HPM XPI NOR Flashloader**：[`flashloader/README.zh-CN.md`](../flashloader/README.zh-CN.md)（[English](../flashloader/README.md)）
