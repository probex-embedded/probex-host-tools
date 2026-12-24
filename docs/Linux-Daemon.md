# Shared debugging on Linux

CLI, MCP and GDBServer connect to probexd over a per-user Unix domain socket. Each probe has one controller. Observers can join a compatible RISC-V session without initializing the target or controlling execution.

## Start the daemon

From the repository root, build and run the following tools. For a prebuilt package, start ./probexd in the extracted directory.

```sh
git submodule update --init --recursive
cargo build --locked --release --no-default-features -p probex-runtime -p probex-cli -p probex-mcp -p probex-gdbserver --features probex-runtime/cortex-flash,probex-mcp/http,probex-gdbserver/cortex-m,probex-cli/cortex-m
cd target/release
./probexd
```

## Use ProbeX Ethernet through the local daemon

`--daemon required` connects the client to the local `probexd`. The daemon then opens the TCP endpoint supplied by `--probe`. After starting the daemon, substitute the actual probe address to check the connection.

```sh
./probex-cli --daemon required --probe tcp://192.168.11.30:7799 probe-info
```

Use the identical URI in every client sharing a probe. The daemon keys network probes by URI, so a hostname, an IP and a USB serial can identify different leases. The interactive `connect` example below uses USB. For a network controller, add `--daemon required` to the explicit [GDB Server example](../crates/probex-gdbserver/README.md#probex-ethernet).

## USB controller

In another terminal in the executable directory, select a serial or USB handle from probes. Adjust the example to your bench.

```sh
./probex-cli --daemon required probes
./probex-cli --daemon required --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 shell
```

Enter `connect` and leave the shell open. To use GDBServer as the controller, exit the shell first. The server acquires the probe when GDB connects.

```sh
./probex-gdbserver --daemon required --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 --no-script --no-flash --harts 0 --bind 127.0.0.1 --port 3333
```

## Observe and take over

```sh
./probex-cli --daemon required sessions --json
./probex-cli --daemon required --observe --probe 001:85 --device hpm5100evk --transport jtag --clock-hz 50000000 status
./probex-mcp --daemon required --probe 001:85 --readonly --print-config
```

Install the generated MCP configuration. Call `probex_session_open` with `{"mode":"riscv","transport":"jtag","clock_hz":50000000,"hart":0,"lease":"observe"}`. Use the `status` action of `probex_session_manage` for lease and event information. For cJTAG, select `cjtag` in every client.

- When the controller exits or crashes, observers retain the session and another controller may acquire it. The last client releases the probe. Check the target state before taking over. Automatic resume is not guaranteed.
- Use `--daemon required` for sharing. The default `auto` opens the probe directly only if the default socket is absent or refuses connections. Use `off` for direct USB or TCP access. If the daemon dies, restart it, reconnect the clients and check pending writes.
- The socket and token use mode 0600 inside a 0700 directory at `$XDG_RUNTIME_DIR/probex` or `probex-<uid>` under the system temporary directory. For a custom endpoint use `probexd --endpoint /path/probexd.sock` and `--daemon /path/probexd.sock` in clients with the same runtime directory. Socket clients have Agent privileges.
- Ctrl+C and SIGTERM request graceful shutdown, which is refused while flashing. Restarting replaces a stale socket and rotates the token.
