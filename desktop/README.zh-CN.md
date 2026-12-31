# ProbeX Desktop 使用手册

[English](README.md) | [简体中文](README.zh-CN.md) · [← 返回上位机工具](../README.zh-CN.md)

**ProbeX Desktop**（`probex-desktop`）可在 Windows、macOS 和 Linux 上通过 USB 或 TCP 连接探针，支持 MCU 烧录、GDB 调试、RTT、在线检视、实时采样和 MCP 配置。UART (CDC) 使用本机串口。独立的 `probex-spi-programmer` 和 `probex-fpga-programmer` 使用各自的 USB 探针列表。

可在三个应用的“关于”页查看或复制发布版本。运行 `probex-desktop --version`、`probex-spi-programmer --version` 或 `probex-fpga-programmer --version` 可在不开启窗口、不连接探针的情况下查询相同版本。

**ProbeX Lite 系列**共用 USB 产品名。按序列号选择探针后，Desktop 根据固件板型显示 HSLink Pro（J1）或 akaLink Lite（J103）的接线。SPI 烧录需要兼容的 SPI 1.3 隧道和实例 0。支持 SPI NOR 的探针不一定具备 FPGA 配置 GPIO。更新固件后请刷新设备。

akaLink Lite 的 SN74LVC1T45 将探针侧 3.3 V 信号转换为目标侧电平。目标侧由 J103.1 的 VTref 供电，调试范围为 1.7–5.0 V。固件上报只读 Auto（`preset_mask=0x0020`，`supports_preset_config=false`），目标侧 `io_mv` 跟随有效的 `vref_mv`。仍上报固定档的旧固件需升级后才能显示自动跟随。

## Linux 桌面集成

Linux 压缩包包含 ProbeX Desktop、SPI NOR 烧录器和 FPGA 烧录器的菜单启动项。安装时请保留程序包的目录结构，让桌面会话能通过 `PATH` 找到三个可执行文件，例如在 `/usr/bin` 中创建同名符号链接。将包内 `share/applications/` 和 `share/icons/hicolor/128x128/apps/` 的内容按相同目录结构安装到 `/usr` 或 `~/.local` 下。三个启动项各有独立的图标名称，共用包内的 ProbeX 图案。仅解压不会修改系统菜单。

三个应用都会优先尝试 `PROBEX_CJK_FONT` 指定的字体。未指定或字体不可用时，程序通过 Fontconfig 的 `fc-match` 查找简体中文字体及其在字体集合中的索引，失败后再检查 Noto 和 Droid 的常用安装路径。Arch Linux 用户安装 `fontconfig` 和 `noto-fonts-cjk` 后重启应用即可，无需为字体编写启动脚本。

## 桌面工作流

- **命令面板与分屏控制台。** 用 **Ctrl+K**（macOS 为 **Cmd+K**）搜索页面、操作、最近目标和主题。帮助页的快捷键速查与应用使用同一份定义。点击顶栏停靠按钮或按 **Ctrl+反引号**（macOS 为 **Cmd+反引号**）可打开可调高度的底部控制台。停靠与独立页面共享 RTT/UART 会话、日志及所选标签。导航角标显示后台服务状态。
- **Direct Watch 与 AI 实时视图。** Direct Watch 支持 32 位 Arm 和 RISC-V 的 ELF，也可输入 `g_ctrl.pid.out` 等 DWARF 表达式或 RAM 地址。RISC-V 可选择 Hart，并沿用目标的 JTAG/cJTAG 配置。固件定时采样不可用时可切换主机轮询。波形支持滚轮缩放、拖拽平移、双击恢复跟随、通道显隐、归一化和双游标。开启游标后左键、右键分别放置 A、B。Direct Watch 可用上升沿或下降沿单次触发，保留 30% 预触发采样。
- **在线检视。** 选择目标后，可在在线检视页配置调试接口和 Hart 或 MEM-AP。GDB 服务器页共享这些设置。在线检视页支持按 RAM 地址或 ELF 符号读取，每页最多 64 KiB，可切换小端分组、对比快照并导出 BIN 或 Intel HEX。载入或拖入 SVD 可检视寄存器。内存与受支持位域的写入都先显示旧值和拟写入值，确认后复核旧值并回读。Arm MEM-AP 寄存器检视支持简单 SWD/JTAG 连接下的 32 位访问。指定 SWD TARGETSEL 映射或完整 JTAG TAP 链时请使用 GDB 服务器。有读副作用或不适合整寄存器写回的 SVD 寄存器会限制相应操作。
- **项目文件与固件监视。** 从烧录器或设置页打开、导出项目，也可直接拖入 `.probex-project.json`。版本 1 保存目标、文件相对路径、烧录器/GDB/RTT 设置、命令宏和 Direct Watch 变量。固件变更默认只提示。显式开启自动烧录后，桌面端会对当前探针和镜像进行稳态检测、CRC32 比对并烧录已校验的快照。烧录失败或急停后会暂停自动模式。切换 Flash Bank、烧录方式或基址会取消排队中的烧录并暂停自动模式。请核对写入位置后再启用。项目还保存采样率、采样方式及手动指定的架构、Hart 和 MEM-AP，未指定时沿用目标默认设置。项目文件最大为 1 MiB。
- **RTT 与 UART 日志。** 支持 ANSI SGR 颜色、匹配跳转和通过右键复制单行、选中行或匹配结果。**录制…** 将收到的原始字节持续写入磁盘，不受可见日志容量限制。**快捷命令**可保存最多 12 条文本或十六进制宏，并支持给文本宏设置行尾。

以下截图来自当前桌面程序，使用模拟的 USB 探针和 ProbeX Ethernet。地址、电压、时钟、接口能力、镜像和波形均为示例，请以实际设备上报的信息为准。

---

## 快速上手与界面导览

1. 打开 ProbeX Desktop。**调试器** 页默认列出本机 USB 探针。可在此页或顶栏探针菜单中切换到 **TCP**。
2. 选择 USB 设备，或按下文[连接网络探针](#tcp-连接与局域网发现)。在 **连接与固件** 中核对探针型号和地址，再选择目标板和调试接口。
3. **切换工作区**：从可收起的左侧导航切换工作区。顶栏显示当前探针、可用的 VTref 读数、目标及 AI 状态。
   - **调试器** 显示探针状态、电平控制、状态灯亮度和交互式引脚图。
   - **烧录器** 支持 MCU 与开发板烧录、设备包导入和固件文件监视。
   - **GDB 服务器** 配置调试连接，显示 CPU 内存映射、SVD 离线摘要和服务日志。
   - **控制台** 提供 SEGGER RTT 与 UART (CDC) 交互式终端，两者均支持 Raw TCP、Telnet 与 Unix PTY（`termios`）桥接。
   - **实时视图** 显示本地 Arm、RISC-V 采样波形或 AI 发布的仪表盘。
   - **在线检视（Inspector）** 读取内存与 SVD 寄存器、对比快照，支持经确认的写入。
   - **AI 控制中心** 管理 MCP 接入、审批、人机协同和 Daemon 诊断。
   - **设置** 管理项目文件、界面语言、主题和系统原生标题栏。
   - **帮助** 列出快捷键和常用操作。**关于** 列出组件与许可信息。

   外部 Flash 与 FPGA 工作流位于同一工作区构建的两个独立轻量 GUI 应用中（可用 `cargo build --locked --bins` 一次编译全部 GUI）：
   - **`probex-spi-programmer`**：独立 SPI NOR Flash 烧录器（独立持久化到 `spi-programmer.json`）。
   - **`probex-fpga-programmer`**：独立 FPGA 板卡烧录器与 Vivado XVC 服务（独立持久化到 `fpga-programmer.json`）。

---

## 1. 调试器（Debugger）与交互式引脚图（Pinout）

### TCP 连接与局域网发现

使用 ProbeX WiFi 或 ProbeX Ethernet 时，先确认电脑能访问探针所在的网络。可以直接连接已知地址，也可以在本地网段查找探针。

- **已知地址**　在 **TCP** 输入框填写 `192.168.11.30`、能解析的 DHCP 主机名（如 `probex-abcdef`）或 `tcp://192.168.11.30:7799`，按回车或点击 **连接**。省略端口时使用 `7799`。自定义端口请写成 `主机名:端口`，端口范围为 1–65535。
- **查找探针**　点击 **扫描局域网**，默认并行检查 **所有网卡** 上的 TCP `7799`，将发现的探针合并到同一列表。扫描期间就能连接，点击 **停止** 会保留已发现的探针。也可以在 **网卡 / 网段** 中单选网卡。更换网络后点击 **刷新**。
- **扫描范围**　每个 IPv4 网段最多扫描本机所在的 `/24`，更小的子网按实际掩码扫描。例如，网卡地址为 `10.23.4.20/8` 时仅查找 `10.23.4.0/24` 内的探针。所有网卡合计最多检查 1,024 个地址，12 秒后停止发起新请求。达到上限时可单选网卡重试，范围外的探针请直接输入地址连接。
- **选择探针**　扫描时，Desktop 会与空闲探针短暂握手，读取固件型号后断开。列表会显示 **ProbeX WiFi** 或 **ProbeX Ethernet**。已确认是 ProbeX 但无法识别型号时显示 **ProbeX TCP**。核对地址后点击 **连接**，也可以在顶栏探针菜单选择扫描结果。

![选定网卡后扫描到两台 ProbeX Ethernet](docs/screenshots/discovery.zh-CN.png)

连接成功后，顶栏显示探针型号和地址，**连接与固件** 显示完整网络地址。点击 **重新连接** 可重新读取探针信息。Desktop 会记住上次成功的地址，下次启动仍默认使用 USB。停止当前任务后，可点击 **断开** 或切回 **USB**，之前选中的 USB 探针仍在线时会恢复选择。

![通过 TCP 连接 ProbeX Ethernet 后的固件、调试接口与运维选项](docs/screenshots/ethernet.zh-CN.png)

烧录器、GDB 服务器、SEGGER RTT、在线检视和本地实时采样使用当前探针。JTAG、cJTAG 或 SWD 仍按探针与目标板的接线选择。更新探针自身固件时请改用 USB，TCP 下 **进入 UF2 Bootloader…** 不可用。连接失败时请参阅[故障排查](../docs/USER-GUIDE.zh-CN.md#5-常见问题与故障排查)。

### USB 与探针信息

在 **USB** 模式选择本机探针。若设备未出现，可点击 **刷新探针** 或顶栏刷新按钮。**连接与固件** 显示 USB 序列号和 VID:PID。两种连接方式都可查看固件上报的调试接口与最高时钟。展开 **原生调试原语** 可查看各架构支持的操作。

![通过 USB 连接 HSLink Pro，显示序列号与引脚图入口](docs/screenshots/debugger.zh-CN.png)

- **交互式引脚图（Pinout）**：当固件板型有对应的接线图时，在「连接与固件」卡片中点击 **引脚分布…**，可打开对应探针板卡的接线图，并按调试或外设模式（`JTAG`、`cJTAG`、`SWD`、`SDI`、`RVSWD`、`UART`、`SPI`、电源等）高亮显示实际引脚位置，接线核对非常直观。
- **目标电压与电平设置**：支持电压检测与可调电平的探针（如 HSLink Pro）会实时显示 **目标 VTref** 电压与电平匹配状态，支持检查兼容范围、VTref 掉压保护状态，并可在下拉框中选择固定电平或 **自动跟随 VTref**，点击 **应用电平** 后，固定电平须经确认。探针空闲时，调试器页面会自动刷新 VTref。
- **探针运维**：点击 **USB 诊断** 查看固件重试和看门狗计数。支持 UF2 的探针可在确认后通过 **进入 UF2 Bootloader…** 重启到固件更新模式。
- **状态灯亮度**：支持灯光调节的探针可在 **状态灯** 卡片中拖动滑块调节亮度（`0%–100%`，`0%` 为熄灭）。

![交互式引脚图（Pinout）](docs/screenshots/pinout.zh-CN.png)

![akaLink Lite J103 引脚图（JTAG 和 SWD + VCOM）](docs/akalink-pinout-zh-CN.png)

### 四线 RISC-V JTAG 链

使用支持 RISC-V 隧道 1.32 或更高 1.x 版本的探针。在**调试器**页点**扫描 RISC-V JTAG 链**即可测试连接。扫描结果按 TDO 到 TDI 排列，TAP 0 最靠近 TDO。测试结束后会释放探针。进行烧录、GDB 调试、RTT、在线检视或 Direct Watch 时，桌面端在本次连接中完成探测和选择，无需先单独扫描。

- 只有一个已验证的 DTM 且与所选目标匹配时，桌面端会自动连接。存在多个 DTM 时，按 TAP 编号选择，即使 IDCODE 相同也能区分。没有 IDCODE 的 TAP 显示为 BYPASS。
- 如果 IR 边界有歧义，按芯片手册、BSDL 或板级资料确认布局。弹窗列出最多 12 个候选。可以点选候选，也可以按 TAP 顺序输入逗号分隔的位数，例如 `5,8`。点**验证布局**后，探针才会按该布局检测 DTM。仅已验证且符合所选芯片 ID 的 TAP 可用。支持 1–16 个 TAP，总 IR 最长 64 位。
- 选择 GD32VF103 或 GD32VW553 后，桌面端可用芯片档案核对双 TAP 链。实测 ID 顺序和 IR 边界符合档案时，自动验证 `5,5`。有些 HPMicro 板卡档案只提供预期 DTM ID，布局仍需探测。更换会话后重新验证。**取消**或 **Esc** 会结束本次连接。
- 旧版探针继续沿用原有连接方式。cJTAG、SWD 和 WCH 接口不使用此弹窗。

### GD32VW553 离线预览

在**烧录器**和 **GDB 服务器**页按丝印选择完整料号。H、K 两种封装的 `IQ6` 和 `IQ7` 为 2 MiB，`MQ6` 和 `MQ7` 为 4 MiB。GDB 档案 `GD32VW553H-EVAL` 对应 `GD32VW553HMQ7`，`GD32VW553K-START` 对应 `GD32VW553KMQ7`。共用的 DTM ID 无法核实容量，板上实物有差异时以丝印为准。

- 选择四线 JTAG 或两线 cJTAG，初次验证建议 1 MHz、Hart 0。使用 GDB 下载时开启**允许 GDB load**，参见 [GDB 示例](../crates/probex-gdbserver/README.zh-CN.md#gd32vw553-risc-v)。
- 主 Flash 从 `0x08000000` 开始，按 4 KiB 页擦除。普通局部写入会保留页内其余内容并校验整页。GDB 显式擦除页内未写入的字节为 `0xFF`。请按实际分区选择镜像地址，避免覆盖引导程序和 NVDS。
- [内置下载算法](../flashloader/gd32vw553/README.md) 仅经过离线验证。硬件看门狗、读保护、目标页写保护、加密或活动的地址偏移映射会阻止烧录。实板擦写时序、缓存和复位行为尚未验证。

---

## 2. 芯片烧录（Programmer）

![芯片烧录（Programmer）界面](docs/screenshots/programmer.zh-CN.png)

Programmer 支持按**开发板**或 **MCU / SoC 型号**直接烧录，主要操作流程如下：

1. **选择目标**：支持按厂商（中英文名称均可）、系列、芯片型号或开发板名称搜索。多核芯片可在选中型号后切换目标内核；选定内置开发板档案时，会自动匹配对应内核、Flash 区域（Flash Bank）和板载烧录配置。
   - 完整支持清单可查阅：[开发板目录](assets/development-boards.tsv)
2. **选择固件镜像**：支持 `.bin`、Intel HEX（`.hex`）以及 ELF / AXF（`.elf` / `.axf`）。
   - `.bin` 文件可手动修改烧录基址（BIN 基址）；
   - `.elf` / `.axf` 会自动按各加载段（Load Segment）的物理地址写入，无需手动拆分。
3. **配置调试接口与初始化脚本**：
   - 可按需切换调试接口（如 SWD、JTAG、cJTAG 或 WCH SDI / RVSWD）及调试/算法时钟；
   - CH32V407VET6 和 CH32X315 均可选择 WCH SDI 或 RVSWD，双线模式需另接 SWCLK。
   - 在调试器信息中展开接口查看 PLUS RV72 的全部 22 个 SDI 参考档和 27 个 RVSWD 档。自动优先选择 8 MHz 和 30 MHz。GDB、检查器和编程器保留固定值，若探针不支持，请重新选档。用目标识别核对实际频率和芯片 ID。
   - 软件会按型号和内核自动匹配内置 `.hpscript` 初始化脚本，也支持切换为自定义 `.hpscript`、导出当前档案脚本，或载入本地设备包序列。
4. **检查镜像与烧录**　点击 **检查镜像** 在本机核对文件及地址范围。Flash 映射分别显示镜像覆盖范围和当前操作范围。点击 **连接并读 ID** 可检查目标连接。确认探针、目标板与地址后，点击 **烧录并校验** 写入并回读校验。
5. **烧录结束后**可复制日志。成功后可选择 **复位并运行…**、**停靠 RTT**、**停靠 UART** 或 **打开 GDB**。中途需要退出时，请点击 **取消**，等待当前操作到达可取消的位置并停止，再关闭窗口。传输结束后按 **Esc** 关闭结果窗。自动烧录成功后显示通知，并继续监视下次变更。取消也会暂停自动烧录。

目标选择器显示最近使用的五个目标。搜索后可用 **↑**、**↓** 和 **Enter** 选择，多核目标还需选择内核。按 **Esc** 关闭选择器。桌面端按目标记忆固件路径、基址、调试时钟、GDB 端口和脚本、SVD、RTT ELF 和扫描范围，以及各烧录页使用的镜像路径。可将固件、目标脚本、SVD、设备包或 FPGA 镜像拖到相应页面。

**目标操作** 支持连接读 ID、将 Flash 回读为二进制文件，以及经确认的复位和擦除操作。选择 Flash Bank 后会预填基址和 4 KiB 范围。回读和擦除显示进度，可在读取批次或扇区之间取消。读取完整范围后才会替换输出文件。擦除范围会覆盖与其重叠的整个扇区。传输期间如需关闭窗口，请先点击 **取消** 并等待清理完成。HPM XPI 支持 BIN、Intel HEX 和已链接的 RISC-V ELF / AXF，HEX 和 ELF 的地址须位于所选板卡声明的 XPI 区域。打开或拖入项目前，请先关闭擦除或复位确认窗。切换探针、目标或 Bank 后，之前的确认会失效。

### 内置支持范围与设备包导入

- **开箱即用目录**：内置算法与档案覆盖先楫（HPMicro）、ST（STM32）、NXP（i.MX RT / MCX / LPC / Kinetis）、瑞萨（Renesas RA）、兆易创新（GD32 / GD32VF）、沁恒（WCH CH32）、Nordic（nRF）、英飞凌（PSoC 6）、雅特力（ArteryTek）、国民技术（NSING）、小华半导体（XHSC）等主流芯片与开发板。
- **导入外部设备包**：遇到目录尚未覆盖的 Cortex-M 芯片、或需要烧录额外 Flash 区域（如外部 QSPI / Data Flash）时，点击 **导入设备包**，直接加载本地 CMSIS `.pack`、厂商设备包 `.zip`、解压后的 `.pdsc`、独立 `.flm` 算法文件或 J-Link 设备 XML。导入的设备包会按原始路径记录，下次启动软件时自动重新载入。

---

## 3. GDB Server

**Cortex-M Flash 软断点**：勾选“允许 GDB load”，选择内置 FLM Bank，在“Flash 软断点备份”中填写新的私有 `.json` 路径。留空时使用硬件断点。继续和停机会触发擦写。请先核对[适用芯片和异常恢复说明](../docs/flash-support.zh-CN.md)。

![GDB Server 界面](docs/screenshots/gdb-server.zh-CN.png)

如果你习惯使用 GDB 命令行、VS Code 或 CLion 进行断点调试，可以在这里快速拉起本地 GDB 服务：

- **网络探针**　先在 **调试器** 页选中 TCP 探针。GDB 客户端连接本页显示的监听地址（默认 `127.0.0.1:3333`）。探针端口 `7799` 使用 ProbeX 协议。
- **图形化配置**：按厂商/开发板/型号选择目标与内核，软件会自动带出默认初始化脚本与可用调试接口（默认按当前探针支持能力选择最高稳定时钟，也可手动调低）。
- 点击 **启动服务** 后查看监听地址，再点 **复制命令** 粘贴到 GDB 客户端。页面还提供 CPU 内存映射和可筛选的事件日志。
- **查看 SVD** 只解析本地文件，列出外设、基址和寄存器数量。**在线检视** 复用同一文件读取寄存器和位域。使用同一探针时，请先停止 GDB 服务器。
- **GDB 直接烧录（`load`）**：勾选 **允许 GDB load** 后，在 GDB 客户端执行 `load` 会自动触发擦写与校验，并在桌面端弹出 **Flash 烧录与校验** 进度窗口，同时支持 `monitor reset halt` / `monitor reset init` 复位停核。
- 单核 RISC-V 调试时，GDB 的 `detach` 会清理断点并继续运行。直接关闭连接或停止服务会保留目标当前的运行状态。
- CY8C624ABZI-S2D44 使用 Arm JTAG 下载时，先将 P6.4/5 配置为 SWJ，在 GDB 服务器中把 BYPASS IR 位数设为 18，再选择主 Flash。若应用启动后改用了 UART，重连前须恢复 SWJ 复用。

在 HPM6E00EVK 上，如两颗核均已可调试，选择四线 JTAG 和 Hart 0，再勾选 **单端口附加双核**。此模式跳过启动脚本，禁用 GDB `load`，同一端口以线程 1 和 2 暴露两颗核。可用 GDB 的 `info threads` 和 `thread 2` 查看和切换。支持 [`qProbeXContext`](../crates/probex-gdbserver/README.zh-CN.md) 的客户端可在全停后一次批读选中核的六个寄存器。

### 在线检视内存与外设

![在线检视与底部 RTT 控制台](docs/screenshots/dock.zh-CN.png)

在 **在线检视 → 内存** 选择调试接口，输入地址，或打开 ELF 后输入符号。点击 **读取** 获取快照，再次读取相同区域可对比变化。在 **外设 (SVD)** 中选择寄存器查看位域。连接外部 Daemon 时，写入前需完成 Human 核验。写回并成功回读后，已提交的字段会清空，避免下次编辑时重复提交 W1C、W0C 等清零指令。普通刷新会保留待提交的编辑。

---

## 4. SEGGER RTT 终端与桥接

Arm JTAG 模式下，**BYPASS IR 位数**填写额外 TAP 的 IR 长度。PSoC 6 的 DAP + IOSS 双 TAP 链填 18，单 TAP 填 0。

![SEGGER RTT 终端界面](docs/screenshots/rtt.zh-CN.png)

打开 **控制台 → SEGGER RTT**，可连接 **Arm（SWD / JTAG）** 与 **RISC-V（JTAG / cJTAG）**；如果目标型号不在目录中，可选择 **通用目标** 并手动指定内存访问参数。
目标选择与 **烧录器**、**在线检视** 和 **GDB 服务器** 共享；在任一页面切换到 HPM5100EVK、PSoC 6 或目录中的其他目标后，RTT 的架构、RAM 范围、目标核与接口会立即同步。

- **定位 RTT 控制块**：
  - **从 ELF 获取…**：直接选择与芯片当前固件一致、保留了符号表的 ELF/AXF 文件，软件会自动解析 `_SEGGER_RTT` 或 `SEGGER_RTT` 地址（内置解析，无需安装额外工具链）；
  - **指定地址…** 可直接输入控制块地址。ELF 加载失败后，仍可指定地址或扫描 RAM。
  - **内存扫描**：未知符号地址时，可指定 RAM 起始地址与扫描范围自动搜索控制块。
- **内置终端与外部工具桥接**：内置交互终端支持常见光标控制、回车与清屏序列；同时支持在本地开启 **Raw TCP**、**Telnet** 与 **Unix PTY** 桥接，方便直接用 `nc`、`telnet`、PuTTY 或串口工具接入同一个 RTT 通道。

桥接或 PTY 启用后由其接管输入。终端及日志支持筛选、时间戳、十六进制显示和原始日志导出。日志模式下按 **Enter** 可按选定行尾符发送数据。内置 RTT 终端获得焦点并接管输入时，**Ctrl+C** 发送 0x03，**Ctrl+D** 发送 0x04。macOS 上请用 **Cmd+C** 复制。

### UART（CDC）

此页使用操作系统识别的串口。通过 TCP 选择探针不会在本机创建 CDC 串口。RTT 和 UART 的 TCP / Telnet 桥接选项用于转发已有的终端会话。

打开 **控制台 → UART (CDC)**。桌面端按 USB 序列号或 USB 拓扑高亮与当前探针关联的串口。选择标准波特率预设（9600 至 3000000）或输入自定义速率，并配置串口 `termios` 帧格式（`5–8` 数据位、无/奇/偶校验、`1/2` 停止位及无流控 / `XON/XOFF` / `RTS/CTS` 流控），然后点击 **连接**。控制台支持 **日志** 与交互式 **终端** 两种模式（终端聚焦时直接发送回车 `CR`/`LF`/`CRLF`、退格 `DEL`/`BS`、方向/导航键、`Esc` 与 `Ctrl+A`–`Ctrl+Z`，并可选 **本地回显**），同时提供 **RTS** / **DTR**、250 ms **发送 Break**、时间戳、十六进制显示、文本筛选、原始日志导出与流式录制。在独立控制台页面右侧，还可开启 **TCP / Telnet 桥接** 或 Unix **本地 PTY**，在不中断桌面端日志与录制的前提下将实时 CDC-UART 数据流直接暴露给本机 `termios` 终端程序（如 `minicom`、`picocom`、`screen`、`pyserial`）。退出时先等待串口读取结束，再写完录制文件。如需保留完整数据流，请先停止发送端。

---

## 5. 独立 SPI NOR 烧录器（`probex-spi-programmer`）

![SPI NOR 烧录界面](docs/screenshots/spi-nor.zh-CN.png)

直接启动 **`probex-spi-programmer`**，将支持 SPI 接口的 ProbeX 探针连接到外部 SPI NOR Flash 后即可直接读写闪存，无需经过 MCU：

- **自动识别**：点击识别后读取芯片 **JEDEC ID** 与 **SFDP** 参数，自动匹配候选型号，并展示容量、编程页大小、擦除扇区粒度、地址宽度及工作电压范围（标称电压与独立 VIO 均会分开提示）。
- **芯片搜索与通用烧录**：支持按厂商、型号或 JEDEC ID 手动搜索；对于目录外但支持标准 SFDP 的芯片，可直接以通用 3 字节或 4 字节地址模式执行擦除、烧录与回读校验。
- **状态寄存器配置**：对支持的型号（如 W25Q128JV），页面还提供 **QE（Quad Enable）** 开关与 **区块保护（Block Protection）** 设置。

---

## 6. 独立 FPGA 烧录与 Vivado XVC（`probex-fpga-programmer`）

直接启动 **`probex-fpga-programmer`**，顶部栏内置 **板卡烧录（Board Programming）** 与 **Vivado XVC** 两个工作区视图：

### 板卡烧录

- **广泛生态支持**：覆盖 AMD/Xilinx（Artix-7 / Kintex-7 / Spartan / Zynq 等）、高云（Gowin）、莱迪思（Lattice）、易灵思（Efinix）、安路（Anlogic）、Intel/Altera、Cologne Chip GateMate、瑞萨 ForgeFPGA 等主流开发板。
- **清晰的操作与格式提示**：搜索开发板名称或 FPGA 型号后，界面会明确列出该板支持的模式——**易失性加载（SRAM）** 或 **持久化烧录（Flash）**，以及所需线缆接口（JTAG 或 SPI）和对应镜像格式（如 `.bit`、`.bin`、`.fs`、`.svf`、`.hex` 等）。
- **接线与隔离提示**：部分开发板板载了 FTDI 或片上下载器，页面会在烧录卡片中给出必要的接线隔离提示（如隔离板载调试器或核对目标 IO 电平）和启动分区选择。

通过 JTAG 烧录 FPGA 板卡需要配套的 `openFPGALoader` 后端。单独运行 `cargo build --bins` 仅构建 Rust 可执行文件；打包后端与资源见[整包构建脚本](tools/build_all_in_one.py)。

### Vivado XVC

![Vivado XVC 监听配置](docs/screenshots/fpga.zh-CN.png)

无需额外驱动或第三方桥接程序，在 **Vivado XVC** 标签页设置端口（默认本地 `127.0.0.1`）与最高 TCK 时钟并启动服务后，即可直接在 Xilinx Vivado Hardware Manager 中通过 **Add Xilinx Virtual Cable（XVC）** 连接目标 FPGA 进行在线调试与烧录。

---

## 7. AI 控制中心与受管 `probexd`

在 Unix 系统上，Desktop 可为共享 Daemon 提供 Human 审批界面。Windows 使用进程内运行时。Unix 上无法连接或启动 Daemon 时，也会回退到进程内运行时。

- 要使用受管 Daemon，请将 `probexd` 放在 Desktop 同一目录，或通过 `PROBEX_PROBEXD` 指定可执行文件路径。Desktop 启动时会核对子进程和对端 PID。
- 若端点已被外部 `probexd` 占用，Desktop 不会静默信任，而是显示红色告警，并列出内核 PID、可执行文件路径与命令行。操作者可以输入外部 Daemon 的 TTY Human 挑战码，或明确确认执行“终止并重启为受管 Daemon”。
- Agent 审批以强类型卡片展示风险、摘要和参数；`允许一次` / `拒绝` 通过 PXD1 返回，界面不会信任 Agent 自报的授权范围。
- 任务管理器按探针仲裁独占操作，USB 枚举与 MCP 测试可在独占任务期间运行。顶栏 AI 菜单可设置只读锁、接管控制、紧急中止和打开活动抽屉。
- 外部 Daemon 尚未核验时，待审批请求在非阻塞告警条中显示。点击 **前往核验…** 可定位挑战码输入框。通过核验后的审批弹窗会显示倒计时。
- `ViewBatch` 采样在 **实时视图（Live View）** 页面以可组合仪表盘渲染。Desktop 根据 `ViewCreated.view.rows` 布局 `number`、`gauge`、`progress`、`bars`、`status`、`table`、`trend`、`waveform`、`digital`、`xy`、`timeline`、`events`、`call_stack` 和 `exception` 控件，并按控件绑定显示变量、单位、配置范围和带标签坐标轴。采样批次还可携带 trace 时间区间和调试快照，用于展示事件时间线、DTC/冻结帧和调用栈。全局工具栏提供实时跟随/暂停、时间窗预设、缩放和左右平移。兼容 MCP 的 `t_ms/values` 批次与简单 `time_ms/value` 演示数据。

### 本地实时采样

![RISC-V 本地实时采样配置](docs/screenshots/live-view.zh-CN.png)

1. 打开 **实时视图 → 本地实时采样**。载入带调试符号的 32 位 Arm 或 RISC-V ELF，复用烧录器 ELF，或输入 RAM 地址与标量类型。最多选择 8 个变量。切换目标会清除上一轮采样、ELF、变量和 Hart 或 MEM-AP 选择。
2. Arm 选择 MEM-AP，RISC-V 选择 Hart。支持固件定时的 Arm SWD 和 RISC-V JTAG/cJTAG 链路可选 **探针定时采样**，设置范围为 4–5000 Hz。**主机轮询** 可设置 4–100 Hz，也支持 Arm JTAG。实际速率取决于探针、链路和变量。Arm JTAG 采样沿用已配置的旁路 IR 位数。指定完整 JTAG TAP 链或 SWD TARGETSEL 映射时请使用 GDB 服务器。
3. **时间窗** 可在 2 ms 到 60 s 之间调节，缓冲区最多保留 8192 个采样点。**暂停** 只冻结视图，采集仍在继续。可用 **单次触发** 捕获边沿，或用 **导出 CSV…** 保存保留的采样点。暂停期间新样本仍会覆盖最早的数据。如需查看固定快照，请停止采集。

### 可选的内置 MCP 监听器

可选的进程内 Streamable HTTP MCP 默认关闭：

```sh
cargo build --locked --features embedded-mcp-http
```

在 **AI 控制中心 → 接入 AI 助手（MCP）→ 内嵌 HTTP（可选）** 中可设置本机端口（默认 `8765`，范围 1024–65535）并按需启用 Bearer 令牌。监听地址为 `127.0.0.1`，路径为 `/mcp`。未编译该特性时仍可使用独立 `probex-mcp` 的 stdio 配置。

---

## 8. AI 助手接入（MCP）

![AI 助手 MCP 接入卡片](docs/screenshots/mcp.zh-CN.png)

**AI 控制中心**中的 **接入 AI 助手（MCP）** 卡片用于管理面向 Claude Code、Cursor、Codex、Antigravity 等 AI 编程助手的 `probex-mcp` 服务：

1. 先在顶栏选中探针，再选择 `probex-mcp` 可执行程序。stdio 配置中的 `--probe` 使用当前探针标识，例如 `tcp://192.168.11.30:7799`。未选择时使用 `any`，只匹配本机单台 USB 探针。
2. 核对 **配置预览**，点击 **一键复制配置** 并粘贴到 AI 客户端。更换探针地址后，请重新复制配置。
3. **测试连接** 检查本机 MCP 握手与工具列表。要确认网络探针可达，请调用 `probex_probe_discover`，参数为 `{"action":"status","probe":"tcp://192.168.11.30:7799"}`。

内嵌 HTTP 服务默认使用 `any`。使用网络探针时，请在查询或 `probex_session_open` 中明确传入 `probe` 地址。参见 [MCP 网络探针示例](../crates/probex-mcp/README.zh-CN.md#probex-ethernet)。

---

## 9. 语言与外观设置（Settings）

![语言与外观设置界面](docs/screenshots/settings.zh-CN.png)

在 **设置（Settings）** 页面可以随时调整界面习惯：

- **界面语言**：支持 **简体中文** 与 **English** 实时切换（在 Linux 环境下若未检测到中文字体导致中文选项不可用，安装系统 CJK 字体或设置环境变量 `PROBEX_CJK_FONT` 后重启即可）。
- 在 **项目** 中打开或导出配置。勾选 **使用系统原生标题栏** 可切换到系统窗口控件。
- **外观主题**：内置 5 套主题配色——**Warm white**、**Graphite**、**Navy**、**Forest**、**High contrast**，点击卡片即可实时预览并切换。

---

## 第三方许可说明

本软件内置的离线器件目录与算法文件遵循各自原项目的开源许可，完整声明与许可证位于：
- FPGA 烧录后端与器件表：[assets/fpga/NOTICE.txt](assets/fpga/NOTICE.txt)
- Flashloader 与器件目录：[assets/pyocd-NOTICE.txt](assets/pyocd-NOTICE.txt) · [assets/spi-nor-NOTICE.txt](assets/spi-nor-NOTICE.txt)
