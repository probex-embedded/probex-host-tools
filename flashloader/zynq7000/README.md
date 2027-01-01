# Zynq-7000 QSPI NOR Flashloader

Desktop runs the loader on CPU0 in OCM. Power-cycle into cascaded JTAG boot
with a valid PS_CLK. Use one PS QSPI NOR on MIO 1–6 (CS0), up to 16 MiB
at `0xFC000000`. TCK must not exceed 5 MHz.

Keep power connected through cleanup. If a write is unconfirmed, wait until
the flash is known to be idle before power-cycling or retrying.

From this directory, use Arm GNU GCC 16.2.0 for a byte-for-byte rebuild
and Unicorn 2.1.4 for offline tests. Board timing requires hardware validation.

```sh
python build.py --check
python test_loader.py
```
