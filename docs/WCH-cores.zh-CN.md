# WCH 内核分类

依据 WCH [32 位 MCU/SoC 产品系列概览](https://img.wch.cn/20261009/d10efcbd-d9de-439f-aded-5df8683f9091.png) 的横轴归类。图中斜杠简写已展开，共 15 类、53 个系列。纵轴是 Flash 容量，不能用于确定 SRAM 范围。

| 内核 | 系列 |
|---|---|
| QingKe V2A | CH641、CH32V003 |
| QingKe V2C | CH32V002、CH32V005、CH32V006、CH32V007、CH32M006、CH32M007 |
| QingKe V3A | CH32V103、CH565、CH569、CH571、CH573 |
| QingKe V3B | CH32M030、CH32V205 |
| QingKe V3C | CH570、CH572、CH584、CH585、CH586、CH587、CH595、CH596 |
| QingKe V3F | CH32X305、CH32X315 |
| QingKe V3V | CH32V407、CH32V467 |
| QingKe V4A | CH582、CH583 |
| QingKe V4B | CH32V203 |
| QingKe V4C | CH32L103、CH32M103、CH32V208、CH32X035、CH591、CH592、CH643、CH645 |
| QingKe V4F | CH32V303、CH32V305、CH32V307、CH32V317 |
| QingKe V4J | CH564 |
| QingKe V5F + V3F | CH32H415、CH32H416、CH32H417 |
| Cortex-M0 | CH578、CH579 |
| Cortex-M3 | CH32F103、CH32F203、CH32F205、CH32F207、CH32F208 |

V3V 在图中标为向量扩展，V5F + V3F 为双核。CH32V407 与 CH32V467 在同一栏，不能凭系列名称推断芯片 ID、观察点数量或调试时序。

[共享分类表](https://github.com/probex-embedded/probex-backend/blob/main/crates/probex-targets/wch-cores.tsv)按系列精确匹配内置器件。图中未列出的 CH32V004、CH32X033、CH32X034 保留原目录标签。未收录的订货号不会自动添加下载算法或调试配置。

本次实测的 CH32X315 支持执行断点，数据观察点未命中。CH32V407 与 CH32H417QEU6 双核（hart 0 QingKe V3F，`marchid 0xdc68d866`、`mimpid 0xdc688002`；hart 1 QingKe V5F，`marchid 0xdc68d8ae`、`mimpid 0xdc688001`）的执行断点与数据观察点均通过验证。CH32H417 上电默认处于 25 MHz HSI 参考时钟的单线 SDI 模式（`CPBR 0x11678401` / `0x11678403`），自动 RVSWD 速率限制在 `<= 1 MHz` 以适配 25 MHz HSI 启动，并从共享 SRAM（`0x20100000`）运行 8 KiB 双 Bank Code Flash 烧录算法。实际行为仍按芯片 ID、marchid、mimpid 及探测结果决定。
