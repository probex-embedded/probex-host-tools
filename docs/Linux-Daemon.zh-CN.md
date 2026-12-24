# Linux 共享调试会话

同一用户的 CLI、MCP 和 GDBServer 通过 Unix 域套接字连接 probexd。每个探针只有一个控制端。观察端可以加入兼容的 RISC-V 会话，不能初始化靶板或控制运行。

## 启动

在仓库根目录下执行以下命令。使用发布包时，直接在解压目录启动 ./probexd。

```sh
git submodule update --init --recursive
cargo build --locked --release --no-default-features -p probex-runtime -p probex-cli -p probex-mcp -p probex-gdbserver --features probex-runtime/cortex-flash,probex-mcp/http,probex-gdbserver/cortex-m,probex-cli/cortex-m
cd target/release
./probexd
```

## 通过本机守护进程连接 ProbeX Ethernet

`--daemon required` 要求客户端接入本机 `probexd`。由守护进程通过 `--probe` 指定的 TCP 地址连接探针。启动守护进程后，先用实际地址检查连接。

```sh
./probex-cli --daemon required --probe tcp://192.168.11.30:7799 probe-info
```

共享同一探针时，各客户端请填写完全相同的 URI。守护进程按 URI 区分探针，主机名与 IP、USB 序列号可能对应不同租约。下面的交互式 `connect` 示例使用 USB。网络探针可使用带明确连接参数的 [GDB Server](../crates/probex-gdbserver/README.zh-CN.md#probex-ethernet) 作为控制端，并加上 `--daemon required`。

## USB 控制端

在第二个终端进入可执行文件所在目录。用 probes 选择序列号或 USB 句柄，并把下列示例参数换成台架实际配置。

```sh
./probex-cli --daemon required probes
./probex-cli --daemon required --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 shell
```

在 shell 输入 `connect` 并保持终端打开。也可以用 GDBServer 作为控制端，此时先退出 CLI shell，在启动服务后用 GDB 连接，单独监听端口不会占用探针。

```sh
./probex-gdbserver --daemon required --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 --no-script --no-flash --harts 0 --bind 127.0.0.1 --port 3333
```

## 观察与接管

```sh
./probex-cli --daemon required sessions --json
./probex-cli --daemon required --observe --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 status
./probex-mcp --daemon required --probe 001:85 --readonly --print-config
```

将生成的配置加入 MCP 客户端，调用 `probex_session_open`，参数为 `{"mode":"riscv","transport":"jtag","clock_hz":50000000,"hart":0,"lease":"observe"}`。用 `probex_session_manage` 的 `status` 动作查看租约和事件。使用 cJTAG 时，各端统一改为 `cjtag`。

- 控制端正常退出或被杀后，观察端保留原会话，其他控制端可以接管。最后一个客户端离开后服务释放探针。接管前先检查靶核状态，切勿假定靶核自动恢复。
- `--daemon required` 强制共享。默认的 `auto` 只在默认套接字不存在或拒绝连接时尝试直接打开探针。`off` 使用 USB 或 TCP 直连。服务意外退出时重新启动并重连各工具，先检查未完成的写入。
- 默认目录为 `$XDG_RUNTIME_DIR/probex`，否则为系统临时目录下的 `probex-<uid>`。目录权限为 0700，套接字和令牌为 0600。自定义地址用 `probexd --endpoint /path/probexd.sock`，客户端使用 `--daemon /path/probexd.sock`，运行目录保持一致。普通套接字连接使用 Agent 权限。
- Ctrl+C 或 SIGTERM 请求正常退出。服务会拒绝中断正在进行的 Flash 事务。重新启动会替换失效套接字和认证令牌。
