# 芯片、Flash 算法与软件断点

[English](flash-support.md)

## 如何确认目标支持

1. 运行 `probex-gdbserver --transport swd --list-devices`，核对厂商、器件、内核和处理器。使用源码构建时，CLI 和 GDB Server 均需开启 `cortex-m`。
2. 在[逐 Bank 清单](cortex-debug-flash.tsv)中查找器件名，核对 AP、Bank、起始地址、容量和编程页大小。同一地址可能有多种算法。编程页与擦除扇区的大小可能不同。
3. 在[软断点路径清单](flm-audit/flashloader.tsv)中查看候选 Bank 或受限原因。能烧录的设备也可能无法安全地在调试期间改写 Flash。

## Cortex-M 目录

内置目录中，**22 个厂商标签下的 7,193 条器件或处理器记录**至少有一个可加载的算法，共 **8,086 条 Bank 绑定**。多核器件可有多条记录。按加载到 RAM 的代码字节去重，得到 386 种代码摘要。压缩包内的 7,021 条原始 Bank 记录和 483 个 FLM 文件是打包统计，运行时还合并板级配置。

后三列按 Insight 的离线审核结果分类，每条记录只选一条路径。`dedicated` 使用专用算法或 NVMC，`download` 可尝试所选 Bank 的下载算法，`blocked` 没有可用路径。实际使用还受 AP、目标状态、保护配置、工作 RAM 和 GDB Bank 选择限制。表中数字不代表实板验证数量。

| 厂商标签 | 记录 | Bank 绑定 | 专用 | 下载算法 | 受限 |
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
| **合计** | **7,193** | **8,086** | **1,110** | **6,035** | **48** |

## Pico 2

4 MiB Pico 2 使用 SWD 和 AP0。烧录和改写断点时自动暂停核 1，结束后恢复原运行状态。确保 DMA 空闲，保留 0x20070000 起的 8 KiB RAM。CLI 和 GDBServer 指定 `--device Pico2-RP2350`。MCP 使用 `cortex-m-bundled` 构建，在 Arm SWD 会话中调用 `probex_flash`，设置 `action=program` 和 `device=Pico2-RP2350`。无需指定 DFP。设置 Flash 软件断点前将核 0 暂停在 Secure 特权线程模式。
CLI 在 shell 或 run 脚本中使用 `break 0x10200004 --flash` 和 `unbreak 0x10200004`，地址须为有效指令起点。
MCP 调用 `probex_breakpoints`，指定 `kind=software`、`device=Pico2-RP2350`、地址及 `set_bp` 或 `clear_bp`，需允许写入整个扇区。
CLI 和 MCP 在直连模式（`--daemon off`）下支持同扇区和跨扇区多个 Flash 断点。命中后单步或继续运行时，CLI、MCP 和 GDBServer 会校验安全调试状态、现场 BKPT 和原指令。主机按内核能力和调试状态模拟支持的 Thumb 指令，包括条件执行、部分 DSP 运算和受保护的 SRAM 访问。STRB、STRH 按原宽度写入并回读校验。仅在无法模拟且可安全搬移时使用预留 RAM 执行。其余情况恢复原指令、硬件单步并重插断点。此类回退和增删断点会消耗 Flash 擦写寿命。正常断开时会恢复原扇区，恢复失败时在临时目录保留 JSON 备份。
GDBServer 使用 `--flash-breakpoints` 和新的 JSON 路径。Flash 断点每次改写 4 KiB 扇区，避免核 1 执行同一处指令。

## 烧录前检查

下面的命令仅检查镜像布局。将文件名替换为对应芯片的实际镜像。

```sh
probex-cli --transport swd --device STM32F401CCUx flash app.bin --base 0x08000000 --dry-run
```

ELF 和 Intel HEX 使用镜像地址，BIN 用 `--base` 指定起始地址。CLI 的 `--flash-bank` 与 GDB Server 的 `--flash-base` 按起始地址限定 Bank。自动选择可拆分相邻区域，稀疏镜像允许跳过空洞。若数据跨越未映射区域、重复指向同一物理地址或匹配多个冲突算法，请先核对链接脚本、AP 和 Bank。离线检查无法确认实际保护状态。

## Cortex-M Flash 软断点

CLI 和 MCP 直连时，请在暂停状态下集中增删软件断点。列表立即显示请求的地址，下一次单步或继续运行时才按扇区统一写入，因此加载器错误也可能在此时返回。首次执行前撤销全部断点不会写入 Flash。删除已布点扇区的最后一个断点会立即恢复原扇区。恢复完成前，请始终通过同一会话控制运行。增删之间运行目标或遇到必须恢复原指令执行的情况，都会增加擦写次数。

默认使用硬件断点。需要软件断点时，在私有可写目录中启动服务，为每块板指定未使用的备份路径。

```sh
probex-gdbserver --transport swd --device nRF52840_xxAA --probe any --flash-breakpoints ./board.json
```

`any` 适用于只连接一只探针的情况。多探针环境请指定序列号。Desktop 中勾选“允许 GDB load”，选择内置 FLM Bank 并填写“Flash 软断点备份”。留空即关闭。CLI 的交互式 `break` 仍使用 FPB。

GDB 对只读 Flash 可能自动选择硬件断点。即使执行了 `set breakpoint auto-hw off`，客户端也可能拒绝发送 `Z0`。仅在独立测试会话中，完成 `load` 后可执行 `set remote software-breakpoint-packet on`、`delete mem`、`mem START END rw`，再关闭 auto-hw 并设置断点。将 START 和 END 替换为已备份测试区的起始和结束地址（不含结束地址）。此操作替换 GDB 内存映射，期间不要下载或直接写入 Flash。退出前执行 `delete breakpoints` 和 `mem auto`。

所选代码区内的 `Z0` 和 `z0` 更新待安装列表，`Z1` 保留硬件路径。继续运行前，服务端检查目标、备份完整扇区、合并同扇区修改并写入 Thumb BKPT。停机或断开连接时尝试恢复并回读校验。执行 `load` 后请重新设置断点。

在 Cortex-M 上安装或恢复 Flash 软断点期间，服务端会临时移除本会话的 DWT 观察点，完成后重新安装。外部启用的跟踪仍可能阻止 Flash 操作。若观察点移除或重新安装失败，服务端结束会话，以免在观察点缺失时继续运行。

**每次安装与恢复都会消耗擦写寿命。** 通用下载算法可能影响时钟或看门狗，也不一定能核对唯一芯片标识。若断电、连接失败或校验失败后留下 `.json` 或 `.pending`，请保留原文件，暂停运行并核对板卡、固件和扇区内容。服务端不会自动回放遗留文件。备份含原始固件字节，请妥善保管。

## HPM XPI

[XPI1 配置](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/xpi-secondary.json)为 `hpm6300evk`、`hpm6750evk`、`hpm6750evk2`、`hpm6750evkmini` 提供从 `0x90000000` 开始的 32 MiB 地址窗口。窗口大小不代表板上实际容量。先确认第二颗 Flash 的接线和容量。HPM XPI 支持 BIN、ELF/AXF、HEX/IHEX。跨 XPI 的稀疏镜像按地址分别规划，多个写入区间必须校验。

单 Hart GDB 会话可以直接对已烧录的 XPI 代码设置软件断点，无需先执行 `load`。服务端按板卡配置和断点地址选择唯一匹配的 Bank。**安装和清除断点会改写 NOR Flash**。如需禁止此操作，启动服务时传入 `--no-flash`。切换 XPI 控制器之前，请先清除已安装的 Flash 软件断点。

连续发送的 XPI 软件断点请求（`Z0`、`z0`）按扇区合并。请求返回 `OK` 表示已登记。服务端在处理下一条非断点命令（包括继续或单步）前提交变更，其他类型的断点命令也会触发提交。删除最后一个断点会立即提交清除。提交失败会返回 `E01` 并阻止本次执行，可用 `monitor last-error` 查看原因。分离时丢弃尚未安装的请求，批量恢复已安装的断点。

[HPM5100EVK 和 STM32F103ZET6 实板回归记录](hil-hpm5100-stm32f103-20261221.md)

## 清单来源

软断点路径来自 ProbeX Insight `a8f4ba1`。逐 Bank 清单由本仓库生成，以下命令可在仓库根目录复核。另见[页式算法审核](flm-audit/page-debug-review.tsv)、[STM32 扇区审核](stm32-sector-admission.tsv)和[算法许可声明](dfp-flash-NOTICE.txt)。

```sh
PROBEX_PATCH_AUDIT="$PWD/banks.tsv" cargo test --locked -p probex-cortex --all-features audit_debug_loaders
cmp banks.tsv docs/cortex-debug-flash.tsv
```

## 服务端异常退出

若服务端在 Flash 断点生效时退出，板上可能保留断点指令。请保持目标停核，保留恢复记录和原始固件，核对板卡身份及受影响扇区后按板级流程恢复。HPM XPI 存在未完成的恢复记录时会阻止继续执行。全局复位无法保证所有 hart 均保持停核，因此当前禁用自动恢复。恢复后请先回读校验再运行。详见[双板实测报告](hil-hpm5100-stm32f103-20261221.md)。
