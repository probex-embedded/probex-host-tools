# WCH core families

The horizontal axis of the [WCH 32-bit MCU/SoC overview](https://img.wch.cn/20261009/d10efcbd-d9de-439f-aded-5df8683f9091.png) groups 53 series into 15 core categories after expanding abbreviated names. The vertical axis shows Flash capacity and cannot determine SRAM bounds.

| Core | Series |
|---|---|
| QingKe V2A | CH641, CH32V003 |
| QingKe V2C | CH32V002, CH32V005, CH32V006, CH32V007, CH32M006, CH32M007 |
| QingKe V3A | CH32V103, CH565, CH569, CH571, CH573 |
| QingKe V3B | CH32M030, CH32V205 |
| QingKe V3C | CH570, CH572, CH584, CH585, CH586, CH587, CH595, CH596 |
| QingKe V3F | CH32X305, CH32X315 |
| QingKe V3V | CH32V407, CH32V467 |
| QingKe V4A | CH582, CH583 |
| QingKe V4B | CH32V203 |
| QingKe V4C | CH32L103, CH32M103, CH32V208, CH32X035, CH591, CH592, CH643, CH645 |
| QingKe V4F | CH32V303, CH32V305, CH32V307, CH32V317 |
| QingKe V4J | CH564 |
| QingKe V5F + V3F | CH32H415, CH32H416, CH32H417 |
| Cortex-M0 | CH578, CH579 |
| Cortex-M3 | CH32F103, CH32F203, CH32F205, CH32F207, CH32F208 |

WCH marks V3V as vector-enabled and V5F + V3F as dual-core. The shared column for CH32V407 and CH32V467 does not imply identical chip IDs, watchpoints or timing.

The [shared table](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/wch-cores.tsv) matches bundled devices by exact series. CH32V004, CH32X033 and CH32X034 are absent from the chart and keep their previous labels. Classification adds no flash algorithms or debug profiles for unlisted parts.

The tested CH32X315 supported execution breakpoints but did not stop on data watchpoints. Both worked on the tested CH32V407 and on both cores of the tested CH32H417QEU6 (hart 0 QingKe V3F, `marchid 0xdc68d866`, `mimpid 0xdc688002`; hart 1 QingKe V5F, `marchid 0xdc68d8ae`, `mimpid 0xdc688001`). CH32H417 boots in 1-wire SDI at its 25 MHz HSI reference clock (`CPBR 0x11678401` / `0x11678403`), caps automatic RVSWD attachment to `<= 1 MHz` for 25 MHz HSI safety, and runs its dual-bank 8 KiB-sector Code Flash loader from Shared SRAM (`0x20100000`). Runtime decisions still depend on chip ID, marchid, mimpid and hardware discovery.
