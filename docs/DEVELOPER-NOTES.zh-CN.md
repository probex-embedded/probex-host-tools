# ProbeX 上位机开发者与硬件参考笔记

[English](DEVELOPER-NOTES.md) | [简体中文](DEVELOPER-NOTES.zh-CN.md) · [← 返回上位机工具首页](../README.zh-CN.md)

本文档归档从根 [README](../README.zh-CN.md) 抽离的发版校验规则、硬件板型与协议细则、台架 HIL 性能测试命令以及 `RuntimeClient` 会话生命周期说明，供维护者与进阶开发者查阅。

---

## 1. CI 构建、打包与版本号校验

- **CI 流水线**：PR 在四种环境运行测试。`main` 推送和手动运行还会构建、解压验证并上传 Actions 产物。维护者推送以 `v` 加数字开头的版本标签（如 `v1.2.3`）后，四项任务全部通过才会发布 GitHub Release 和 `SHA256SUMS`。含连字符的标签发布为预发布版。
- **版本号生成规则**：
  - `main` 分支的打包版本取最近可达的 `v` 加数字开头的 Git 标签，去掉开头的 `v`，再加上 12 位短提交号，例如 `0.2.1+661a8aab384f`。本地打包需要完整的 Git 历史和标签。
  - 标签发布只使用标签版本，例如 `v1.2.3-rc.1` 对应 `1.2.3-rc.1`。
  - 其他分支打包沿用 Desktop 版本，直接用 Cargo 构建时各程序使用自身的 crate 版本。第三方 `openFPGALoader` 保留上游版本。
- **一致性检查**：包根目录 `BUILD-INFO.json` 的 `version`、Desktop 和两个独立编程器的“关于”页、各 ProbeX 程序的 `--version` 使用同一版本。打包后会逐个检查，版本不一致时停止发布。

---

## 2. 硬件板型与目标调试细则

### ProbeX Ethernet

- `firmware.profile_id = 7` 对应 `hpm5e00evk`。`probex-transport-native` 解析 `tcp://主机:端口`，跳过 USB 枚举。`probexd` 按 URI 标识网络探针。不同的 IP、主机名与 USB 序列号可能指向同一台设备，跨工具共享时请统一使用同一 URI。
- [Desktop 的发现逻辑](../desktop/src/app/tcp/lan.rs) 默认轮流从所有可用 IPv4 网卡取地址，也可指定单张网卡。每个网段最多扫描本机所在的 `/24`，排除本机地址，仅检查 TCP `7799`。所有网卡共用最多 32 个工作线程和 1,024 次检查，12 秒后停止发起新请求。手动连接仍可使用其他端口。
- 在 `desktop/` 运行 `cargo test --locked --bin probex-desktop tcp` 检查地址解析、USB/TCP 切换、协议应答和界面。真实探针测试默认跳过。若要验证已知地址，可在空闲的 ProbeX Ethernet 上运行 `PROBEX_TCP_HIL=tcp://192.168.11.30:7799 cargo test --locked --bin probex-desktop desktop_tcp_inspect -- --ignored`，将示例 IP 换成实际地址。

### ProbeX Lite 产品系列与 akaLink Lite 电平转换

- **ProbeX Lite** 是 USB 产品系列名。查看 `probe-info` 的 `firmware.profile_id` 可识别板型，`3` 表示 HSLink Pro v1.2.1，`6` 表示 akaLink Lite。各项操作以当前固件枚举的隧道和实例能力为准。
- **akaLink Lite** 的 SN74LVC1T45 将探针侧 3.3 V 信号转换为目标侧电平。目标侧由 `J103.1` 的 `VTref` 供电，调试范围为 1.7–5.0 V。固件上报只读 Auto（`preset_mask=0x0020`，`supports_preset_config=false`），目标侧 `io_mv` 跟随有效的 `vref_mv`。仍上报固定档的旧固件需升级后才能显示自动跟随。

### CH32X315 与 CH32V407VET6 调试（`wch-sdi` / `wch-rvswd`）

- 两者都可选择 `wch-sdi` 或 `wch-rvswd`。若 RVSWD 首次连接返回 I/O 故障，上位机会通过 SDI 核对接口和芯片 ID，再切换至 RVSWD。探针支持 8 MHz 时，切换前后都用此参考频率连接 SDI。仅当会话切换过接口时，正常释放才会恢复 SDI。
- `core-info` 按芯片和内核标识报告触发器能力。已测 V407 支持执行断点和数据观察点，已测 X315 仅启用执行断点。两块板均通过停机 RTT 回显测试。详见 [CLI 说明](../cli/README.zh-CN.md)。
- 四个前端将非零 WCH 固定值按精确档位校验。直接使用 runtime 时，默认仍按请求上限向下选档，设置 `SessionConfig.exact_wch_clock` 可启用精确匹配。正常发现后查看 `clock_hz` 和 `wch`，分别获取探针返回的实际档位和靶片、请求值、推荐值、切换参考频率。
- [WCH 内核分类](WCH-cores.zh-CN.md)按厂商图表列出 53 个系列。目录中的内核标签不改变探测到的调试能力。

---

## 3. 原生调试原语与断点上下文

- **统一操作模型**：Cortex-M 和 RV32 共用核心状态、停机快照、运行控制、硬件点位及回执查询的操作名。调用扩展前先检查协商能力。旧版 JSON 名称仍可读取。使用条件单步和点位查询时，请匹配客户端与守护进程版本。
- **MCP 停机与断点上下文**：在 RISC-V 会话中，`probex_core_control` 可通过 `context="brief"` 或 `context="fault"` 在同一次调用中取回停机寄存器。用 `probex_symbols_load` 绑定 ELF 后，设置 `context="breakpoint"` 还可同时获取停机原因、源码行、调用栈、函数参数、局部变量和指定的全局变量。用 `callers` 选择调用者栈帧，用 `name.**` 展开嵌套结构体和数组。显式解引用仅在指定的 `pointer_ranges` 内执行。
- **固件加速原语（`STOP_SNAPSHOT`、`DM_READV`、`DM_WALK`、`WAIT_STOP_SNAPSHOT`）**：
  - RV32 断点上下文要求探针支持 `STOP_SNAPSHOT` 和 `DM_READV`。JTAG、cJTAG、WCH SDI 和 RVSWD 共用 DM 命令。用 `core-info --json` 查看 `probe_native_operations`。旧版 WCH 固件仍可用基础调试命令。
  - 主机用 DWARF 限定栈帧预读，探针通过 `DM_WALK` 在指定 RAM 范围和字节预算内完成最多三跳指针追踪。
  - 多 hart 会话也可对当前已选中且已确认是 RV32 的 hart 使用 `WAIT_STOP_SNAPSHOT`（`0x3E`，能力位 63）在确认停机的同一次 USB 往返中取得寄存器和获准预读的栈帧。重复请求可在寄存器和栈帧匹配时合并有界指针追踪。每次都重新读取目标数据。
- **GDBServer 多核上下文**：RV32 多核调试时，客户端可在切核后通过 [GDBServer 的 `qProbeXContext` 扩展](../crates/probex-gdbserver/README.zh-CN.md) 一次读取选中核的六个寄存器。

---

## 4. JTAG 与 cJTAG 的 RISC-V 调试原语及台架测试

### TAP 重新同步与双模切换测试

- 为兼容旧探针，四线 JTAG 首次识别时，如果 `GET_INTERFACE_INFO` 返回 `IO_FAULT` 或 `VERSION_MISMATCH` 且原始 JTAG 隧道可用，上位机会同步 TAP 并重试一次。再次失败时直接上报错误。
- RISC-V 四线 JTAG 首次发现目标返回 `IoFault` 时，若探针提供原始 JTAG 隧道，主机会发送 24 个时钟重新同步 TAP，再查询一次。此操作不复位 CPU。
- 目标须支持 30 MHz cJTAG 和 100 kHz、30 MHz 四线 JTAG。在 `./` 目录下独占探针，执行以下命令，可绕过上位机恢复逻辑，检查每次切换后首次读取的 IDCODE：

```sh
PROBEX_HIL_PROBE='YOUR_PROBE_SERIAL' cargo test --manifest-path third_party/probex-backend/Cargo.toml --locked -p probex-transport-native --test session_sampler_hil cjtag_to_jtag_first_read_hil -- --ignored
```

- 正式 CLI、交互式 shell 和脚本均支持 [`primitive-read`](../cli/README.zh-CN.md#primitive-read)，通过 `--daemon off` 使用直连 USB。

### 调试原语合包、OScan1 滑动窗口与 Linux 传输层

- **原语批量读取**：独立读取 `DMCONTROL`、`DMSTATUS`、Hart 状态、GPR、DPC 和 DCSR 时，可使用 `UsbTransport::exchange_primitive_reads`。每次 OUT 最多合并 16 条请求，总长不超过 504 字节，每条独立标记并按序校验。读寄存器前请先暂停靶核。读取 Hart 状态可能确认待处理的复位事件。窗口中一条请求失败时，其余已提交的请求仍可能执行。相互依赖的操作和写入继续使用单请求接口。
- **OScan1 滑动窗口**：将已准备好的独立 OScan1 扫描交给 `Session::cjtag_execute_packed_window` 即可。主机会先校验整组输入，每条支持 1–256 拍。空列表不发包，直连 USB 单条直接发送，两条或三条合成一次 OUT，四条及以上最多保持四条在途，每收到两条回执就补两条。主机不会等待后续调用凑包。每条回执按顺序核对标签，固件拒绝请求时停止补发并排空回执，此时最多还有三条后续扫描可能执行。遇到依赖关系时先结束本组，检查回读后再提交下一条。固定两条独立扫描仍可使用 `Session::cjtag_execute_packed_pair`。
- **OScan1 回执合包**：直连 USB 通过 `HELLO` 的第 0 位协商 OScan1 回执合包。协商成功时，两条独立回执可共用一次 IN，主机仍逐条检查标签、状态及拍数。旧探针及未请求合包的主机继续使用单条回执。
- **Linux 共享 USB IN 缓冲池**：Linux 的共享 USB 传输层在打开探针时预提交 4 个批量 IN 请求。独立的 `nusb-events` 线程交付完成的缓冲区并从有限的缓冲池补交 IN，周期采集仍使用 64 个请求。调用线程检查标签和 OUT 完成状态。这样可以在调用线程暂停时继续接收数据，但无法保证主机响应时限。

### HPM5100 台架性能示例

- **原语延迟测试**：在 HPM5100 台架上，从 `./` 运行 `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example primitive_latency -- BUS:ADDR`，将 `BUS:ADDR` 换成探针编号。默认使用 50 MHz JTAG，在探针编号后加 `cjtag 30000000` 可选择 30 MHz OScan1。示例临时暂停运行中的靶核，逐条核对回执并恢复原运行状态，分别报告整组延迟和每秒请求数。
- **SBA 单字写入延迟**：在专用 HPM5100EVK 台架上，运行 `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example sba_word_latency -- BUS:ADDR BUILD_UTC NEW_OUTPUT_DIR 8192 --allow-scratch` 可测量 25 MHz JTAG 下单次 `Session::write_memory_via` 的 SBA 写入耗时。示例临时暂停 hart 0 并改写 `0x011B0000` 的一个字，每次写入后在计时区间外读回核验。结束时恢复原字、核对寄存器并恢复初始运行状态。预热 64 次后按采集顺序将纳秒记录写入 `ns.json`。
- **OScan1 合包趋势对比**：在 HPM5100 台架上运行 `cargo run --manifest-path third_party/probex-backend/Cargo.toml --release -p probex-transport-native --example oscan_pairs -- BUS:ADDR BUILD_UTC --trend --auto`，传入探针编号和固件 UTC 构建时间。测试覆盖上报的所有 OScan1 频率，按每组 1、2、3、4、5、9、12 条对比串行和自动调度（JSON 每个时间值表示整组耗时，单位为纳秒）。测试会临时暂停 hart 0，核对寄存器并恢复原运行状态。单用 `--trend` 可对比串行与双请求，`--trend --window` 可按每组 12 条对比串行、双请求和滑动窗口。

---

## 5. `RuntimeClient` 会话生命周期与协作式取消

- 前端通过 `RuntimeClient` 在进程内或经本机守护进程访问 USB 和 TCP 探针。内存与寄存器访问使用 `open_target`，Cortex 脚本使用 `open_cortex_wire`，依赖 Flashloader 的 RISC-V 烧录和擦除使用 `open_riscv_flash`，队列传输使用 `open_spi_port` 或 `open_jtag_port`。目标会话和 RISC-V 烧录会话正常结束时调用 `finish()` 可获知清理错误，提前返回时也会自动清理。GDB 使用 `open_riscv_target` 在多 Hart 初始化和延迟探测期间持有控制租约。
- Desktop 对单个任务采用协作式取消。SPI 和 JTAG 队列停止提交新包，并收完已提交包的回执。急停还会向共享的 Daemon 连接发送取消请求。
- Daemon 模式下，普通断开只释放当前客户端的租约，最后一个租约释放时才关闭引擎。若恢复目标状态失败且引擎仍可用，可用原会话 ID 重试 `detach(session, false)`。若引擎已退出，则需重新连接。
