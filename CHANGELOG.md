# Changelog

## [Unreleased]

- Added built-in GD32F503 main Flash programming for all 40 listed parts, including both erase page sizes on 1 MiB devices.

- Updated the English and Chinese connection guides, Desktop screenshots
  and command help for USB and ProbeX Ethernet.

## [0.2.6]

### ProbeX Ethernet

- Desktop can switch between USB and TCP from the Debugger page or the
  probe menu. Enter an IPv4 address or hostname, or select an interface
  and scan its subnet for ProbeX replies on TCP port `7799`.
- CLI, GDB Server and MCP accept `--probe tcp://HOST:PORT` directly or via
  the local `probexd`. USB enumeration and `any` remain local to USB.
  Desktop includes the selected endpoint in the MCP stdio configuration.
- ProbeX Ethernet firmware updates use USB. See the
  [CLI instructions](cli/README.md#update-probex-ethernet-firmware-over-usb).

### Programmer

- **Read ID** updates the ID field in place. If the target does not respond, the
  field shows the reason. **Check image** now shows **Valid** or **Invalid** next
  to the file; hover for byte and segment counts or the error. This check reads
  the local image, not the target Flash. The explicit check also refreshes the
  map and checksum when a rebuilt image replaces the file at the same path.
- The Flash map shows where the image's segments fall within the selected bank
  and what fraction of that bank they cover. Gaps stay empty, tiny segments get
  a location tick, and the selected operation range has its own marker. The
  Flash parameters no longer overlap the map.
- A failed operation keeps its error visible instead of showing a transfer
  rate. During cleanup, the Programmer names the restore phase and preserves the
  last reported data progress; it does not count image bytes as restored RAM.
- If the RISC-V loader cannot return borrowed RAM or registers, Desktop retains
  the original session and blocks further target operations on that probe.
  You can still check a local image or change the HPM clock and hart for the
  next session. Closing Desktop discards the saved context; it does not recover
  the target.

### Desktop appearance

- The sidebar now follows the selected appearance, including the light themes.
  Expanded and collapsed navigation use the same colors and selection marker.
- The native window, sidebar, and Linux launcher use the same ProbeX amber
  icon. Linux packages include a desktop entry and a matching icon.

### AI Control and MCP

- The AI activity indicator reflects recent tool events, not just an open debug
  session. The activity log distinguishes started, completed and failed calls.
  Connection feedback belongs to the executable and probe that were checked;
  a stopped embedded listener shows its reason and can be started again.
- The stdio and embedded panels show the analysis and monitoring tools reported
  by their respective catalogs. An older executable can still connect without
  reporting its build capabilities. If embedded Cortex-M Flash programming was
  not compiled in, **Open Programmer** opens the manual workflow without
  selecting a target or starting an operation.
- View results distinguish a local MCP cache update from an acknowledgement by
  the Desktop broker. A broker acknowledgement does not mean a window has
  rendered. In direct mode, activity and views do not appear in Desktop.

### Verification and known issue

- Linux release build and automated Desktop tests cover the Flash map, inline
  feedback, retained-session controls, and theme switching. Windows and macOS
  native builds have not been verified for these changes.
- RAM restoration can still fail on the HPM5100EVK at a 30 MHz JTAG clock.
  The changes above preserve the session and explain the failure; they do not
  fix that hardware-path issue.
