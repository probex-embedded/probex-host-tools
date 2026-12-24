# ProbeX cable support for openFPGALoader

ProbeX Desktop builds the pinned XVC client with the numbered patch series,
skipping `0003`, which `0004` supersedes. The desktop process owns the selected
USB debugger. The portable archive records the source, applied patches, and
FPGA resources in `fpga/BUILD-INFO.json`. See the [Desktop FPGA documentation](../../desktop/README.md#6-standalone-fpga-programmer--vivado-xvc-probex-fpga-programmer).

The patch is based on [openFPGALoader `ea44bb1`](https://github.com/trabucayre/openFPGALoader/commit/ea44bb1beab9057da40815ef34df3e5b05938e76).
With libusb development headers installed, run from the openFPGALoader
checkout. Set `probex_repo` to the path of this repository.

```sh
git apply "$probex_repo/openfpgaloader-patches/0001-add-probex-raw-jtag-cable.patch"
git apply "$probex_repo/openfpgaloader-patches/0002-probex-usb-v2.patch"
git apply "$probex_repo/openfpgaloader-patches/0003-probex-usb-v2-final-cut.patch"
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DENABLE_PROBEX=ON
cmake --build build --parallel
build/openFPGALoader -c probex --freq 1000000 --detect
```

Use `--busdev-num BUS:DEVICE` or `--usb-serial-num SERIAL` when multiple
probes are connected. The patch adds the ProbeX VID/PID to the Linux udev
rules. For FPGA programming, use the normal openFPGALoader options for the
target board and file. The ProbeX Lite pins use 3.3 V logic. Check the
target's JTAG voltage and use a level translator where required.

The backend negotiates the packed scan limit and four-wire JTAG frequencies
with the firmware. Long scans keep up to two Raw JTAG `0x02` USB requests
outstanding, and collect replies in order. Choose the frequency before
starting a scan. A request to lower the frequency after a scan has started
requires a new session because the firmware's configuration command resets
the TAP.

The native transport was exercised on ProbeX against HPM5100EVK.
FPGA bitstream download and boot Flash still require target-board validation.
