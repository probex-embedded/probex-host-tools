# Changelog

## [Unreleased]

### Programmer

- **Read ID** updates the ID field in place. If the target does not respond, the
  field shows the reason. **Check image** now shows **Valid** or **Invalid** next
  to the file; hover for byte and segment counts or the error. This check reads
  the local image, not the target Flash.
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

### Verification and known issue

- Linux release build and automated Desktop tests cover the Flash map, inline
  feedback, retained-session controls, and theme switching. Windows and macOS
  native builds have not been verified for these changes.
- RAM restoration can still fail on the HPM5100EVK at a 30 MHz JTAG clock.
  The changes above preserve the session and explain the failure; they do not
  fix that hardware-path issue.
