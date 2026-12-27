// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui;

use super::*;
use crate::ui_kit::programmer::{section, section_to_bottom};

impl FpgaApp {
    pub(super) fn render_board_controls(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        board: &'static fpga::Board,
        mode: fpga::Mode,
        target_bottom: Option<f32>,
    ) -> f32 {
        let spi = mode.spi();
        let flash = mode.flash();
        let flash_svf = mode == fpga::Mode::EfinityFlashSvf;
        let dual_nor = board.dual_nor(mode);
        let versal_location = board
            .versal_qspi
            .as_ref()
            .filter(|_| mode == fpga::Mode::SpiFlash)
            .map(|profile| profile.location);
        let versal_qspi = versal_location.is_some();
        let serial_nor_pair = versal_qspi || dual_nor == Some(fpga::DualNor::Innova2);
        let scu35 = mode == fpga::Mode::SpiFlash && board.family == fpga::Family::SpartanUltraScale;
        let arria = (mode == fpga::Mode::SpiFlash && board.family == fpga::Family::Arria10)
            .then_some(self.arria_slot);

        section(
            ui,
            l.t("Wiring & setup notes", "接线与操作说明"),
            |ui| {
                if flash_svf {
                    ui.label(l.t(
                        "Use the bridge from the same Efinity version and export at 1 MHz with verification. The SVF determines the Flash selection and addresses.",
                        "使用同版本 Efinity 的桥接文件，以 1 MHz 导出并启用校验。烧录的片选和地址由 SVF 决定。",
                    ));
                    ui.checkbox(
                        &mut self.isolated,
                        l.t(
                            "The bridge, export target and SVF match",
                            "桥接文件、导出目标与 SVF 匹配",
                        ),
                    );
                }
                if spi {
                    kit::detail(
                        ui,
                        l.t("Backend", "后端"),
                        l.t(
                            "ProbeX SPI tunnel 0x11 · No OpenOCD required",
                            "ProbeX SPI 隧道 0x11 · 无需 OpenOCD",
                        ),
                    );
                    if let Some((min, max)) = board.spi_voltage(mode) {
                        kit::detail(
                            ui,
                            l.t("Target SPI I/O", "目标 SPI 电平"),
                            format!("{min}–{max} mV"),
                        );
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                    }
                    if flash {
                        if serial_nor_pair {
                            use fpga::versal::NorLocation;
                            if let Some(location) = versal_location {
                                let preparation = match location {
                                    NorLocation::Xebm01 => l.t(
                                        "Power off and detach the X-EBM-01 from J212 before wiring the module.",
                                        "断电后从 J212 拆下 X-EBM-01，再连接模块。",
                                    ),
                                    NorLocation::Onboard => l.t(
                                        "Use an SPI fixture to isolate the selected NOR from the SoC. Keep the NOR reset input released. The circuit shares POR_B with the NOR.",
                                        "使用 SPI 工装将所选 NOR 与 SoC 隔离，并保持 NOR 复位输入释放。原理图中 NOR 与 SoC 共用 POR_B。",
                                    ),
                                };
                                ui.label(preparation);
                                ui.label(l.t(
                                    "Use the same complete PDI to program and verify QSPI0 and QSPI1 separately at 0x0.",
                                    "使用同一份完整 PDI，分别从 0x0 烧录并校验 QSPI0 和 QSPI1。",
                                ));
                                let wiring = match self.nor_lane {
                                    fpga::NorLane::Primary => {
                                        "QSPI0 · SCK/CS#/MOSI/MISO → CLK0/CS0#/IO0_0/IO0_1"
                                    }
                                    fpga::NorLane::Secondary => {
                                        "QSPI1 · SCK/CS#/MOSI/MISO → CLK1/CS1#/IO1_0/IO1_1"
                                    }
                                };
                                ui.label(wiring);
                                ui.label(l.t(
                                    "Use 1.8 V logic, a common ground and pull-ups on IO2/IO3. Restore board wiring after both checks and boot in QSPI32 mode.",
                                    "使用 1.8 V 电平并共地，IO2 和 IO3 上拉。两颗均校验后恢复板卡接线，选择 QSPI32 启动。",
                                ));
                            } else {
                                ui.label(l.t(
                                    "Connect and verify each isolated NOR separately. Each user image starts at 0x01000000. Factory and Flex regions are preserved.",
                                    "分别连接、烧录并校验两颗隔离的 NOR。用户镜像从 0x01000000 写入，保留出厂和 Flex 区域。",
                                ));
                            }
                        } else if scu35 {
                            ui.label(l.t(
                                "Use a full SCU35 PDI. After verification, install J35 for SPI_24 and power-cycle to boot.",
                                "选择 SCU35 的完整 PDI。校验后装上 J35 以选择 SPI_24，再重新上电启动。",
                            ));
                        } else if arria.is_some() {
                            ui.label(l.t(
                                "Program the J23 daughtercard using a standalone SPI connection. The U-Boot environment at 0x00200000–0x002FFFFF is preserved.",
                                "独立连接 J23 子卡的 SPI 总线。烧录保留 0x00200000–0x002FFFFF 的 U-Boot 环境。",
                            ));
                            if arria == Some(fpga::ArriaBootSlot::Rootfs) {
                                ui.label(l.t(
                                    "Writing JFFS2 replaces the whole root filesystem partition.",
                                    "写入 JFFS2 将替换整个根文件系统分区。",
                                ));
                            }
                        } else if board.direct_rpd() {
                            ui.label(l.t(
                                "Use the Quartus address for RPD. A full AS x4 JIC replaces all of U4 from 0x0.",
                                "RPD 使用 Quartus 给出的烧录地址。完整 AS x4 JIC 会从 0x0 覆盖整个 U4。",
                            ));
                            ui.label(l.t(
                                "Isolate the FPGA and configuration controller from U4 before driving the AS bus.",
                                "驱动 AS 总线前，将 FPGA 和配置控制器与 U4 隔离。",
                            ));
                        } else if board.direct_jic() {
                            ui.label(l.t(
                                "Select the board's full Quartus JIC. This replaces the entire NOR from 0x0.",
                                "选择该板的完整 Quartus JIC。烧录会从 0x0 覆盖整个 NOR。",
                            ));
                            if board.family == fpga::Family::Agilex5 {
                                ui.label(l.t(
                                    "Match the 1.8 V NOR interface and isolate the AS bus from the SDM.",
                                    "匹配 NOR 的 1.8 V 接口，并将 AS 总线与 SDM 隔离。",
                                ));
                            }
                        } else if board.family == fpga::Family::PolarFireVideo {
                            ui.label(l.t(
                                "Select a FlashPro Express 2.0 JOB or its external SPI BIN. The SPI image is written to U30 at 0x0.",
                                "选择 FlashPro Express 2.0 JOB 或其中的外部 SPI BIN。SPI 镜像从 U30 的 0x0 写入。",
                            ));
                            ui.label(l.t(
                                "Connect to the U30 SPI bus after isolating the PolarFire SPI controller. Match the U30 I/O voltage and connect ground.",
                                "隔离 PolarFire SPI 控制器后接入 U30 总线，匹配 U30 的 I/O 电平并共地。",
                            ));
                        } else if board.family == fpga::Family::QuickLogicQorc {
                            ui.label(l.t(
                                "Use the board's QORC app FPGA .bin and a QORC v2.1-compatible bootloader. The image slot is 0x40000–0x5FFFF. Boot metadata at 0x11000 is written after readback.",
                                "选择该板的 QORC 应用 FPGA .bin，板上需有兼容 QORC v2.1 的启动程序。镜像区为 0x40000–0x5FFFF，读回校验后更新 0x11000 的启动记录。",
                            ));
                            ui.label(l.t(
                                "Isolate the EOS S3 from the GD25Q16C bus. After verification, restore the board wiring and power-cycle to boot.",
                                "将 EOS S3 与 GD25Q16C 总线隔离。校验后恢复板卡接线，再重新上电启动。",
                            ));
                            if board.board_id == "qomu_eos_s3" {
                                ui.label(l.t(
                                    "TP4 MOSI · TP5 CS# · TP6 SCK · TP7 MISO · Board GND",
                                    "TP4 MOSI · TP5 CS# · TP6 SCK · TP7 MISO · 板卡 GND",
                                ));
                            }
                        } else if board.family == fpga::Family::AgmMegaPill {
                            ui.label(l.t(
                                "Select the Supra master or boot PRG for this FPGA. Its image is written at 0x0.",
                                "选择该 FPGA 对应的 Supra master 或 boot PRG，镜像从 0x0 写入。",
                            ));
                            ui.label(l.t(
                                "Connect U3 nCSO, DCLK, ASDO and DATA to CS#, SCK, MOSI and MISO. Isolate the FPGA's AS outputs and connect ground.",
                                "将 U3 的 nCSO、DCLK、ASDO、DATA 分别接到 CS#、SCK、MOSI、MISO。隔离 FPGA 的 AS 输出并共地。",
                            ));
                        } else if board.family == fpga::Family::ForgeFpga {
                            ui.label(l.t(
                                "Use the Workshop FLASH_MEM export. The first 48 KiB are written at 0x0.",
                                "选择 Workshop 的 FLASH_MEM 导出，前 48 KiB 写入 0x0。",
                            ));
                            if board.board_id == "slg47910_logiccard" {
                                ui.label(l.t(
                                    "Isolate the CH552 programmer. Connect SPI to U3 and pull WP# and HOLD# high.",
                                    "隔离 CH552 编程器，将 SPI 接到 U3，并上拉 WP# 和 HOLD#。",
                                ));
                            }
                            ui.label(l.t(
                                "Restore SPI Controller boot wiring after verification, then power-cycle.",
                                "校验后恢复 SPI Controller 启动接线，再重新上电。",
                            ));
                        } else if board.family == fpga::Family::GateMate {
                            ui.label(l.t(
                                "Write the SPI Active boot image at 0x0. Set CFG_MD = 0x0 before releasing reset.",
                                "将 SPI Active 启动镜像写入 0x0，释放复位前将 CFG_MD 设为 0x0。",
                            ));
                        }
                        let isolation = if serial_nor_pair {
                            l.t(
                                "The selected NOR is isolated and is the only NOR wired to ProbeX",
                                "所选 NOR 已电气隔离，且只有这一颗连接到 ProbeX",
                            )
                        } else if scu35 {
                            l.t(
                                "The FPGA is electrically isolated from the configuration NOR bus",
                                "FPGA 已与配置 NOR 总线电气隔离",
                            )
                        } else if arria.is_some() {
                            l.t(
                                "The J23 daughtercard SPI bus is electrically isolated from the HPS",
                                "J23 子卡的 SPI 总线已与 HPS 电气隔离",
                            )
                        } else if board.direct_rpd() {
                            l.t(
                                "The FPGA and configuration controller are electrically isolated from U4",
                                "FPGA 和配置控制器已与 U4 电气隔离",
                            )
                        } else if board.family == fpga::Family::Agilex5 {
                            l.t(
                                "The SDM is electrically isolated from the NOR bus",
                                "SDM 已与 NOR 总线电气隔离",
                            )
                        } else {
                            l.t(
                                "FPGA is held in reset or electrically isolated, and the NOR bus is exclusive to ProbeX",
                                "FPGA 已保持在复位状态或电气隔离，NOR 总线由 ProbeX 独占",
                            )
                        };
                        ui.checkbox(&mut self.isolated, isolation);
                    } else {
                        if let Some(strap) = board.pango_strap(mode) {
                            ui.label(format!("MODE[2:0] = {strap}"));
                            if mode == fpga::Mode::SlaveSerial {
                                ui.label(l.t(
                                    "Connect SCK and MOSI to CFG_CLK and serial data. Leave CS# and MISO open.",
                                    "连接 SCK 到 CFG_CLK、MOSI 到串行数据输入，CS# 和 MISO 悬空。",
                                ));
                            } else {
                                ui.label(l.t(
                                    "Connect SCK, MOSI, MISO and CS# to CFG_CLK, D0, D1 and CS_N. Pull D3/HOLD_N high.",
                                    "将 SCK、MOSI、MISO、CS# 接到 CFG_CLK、D0、D1、CS_N，并上拉 D3/HOLD_N。",
                                ));
                            }
                            ui.label(l.t(
                                "J3.11 → RST_N · J3.13 ← INIT_FLAG_N AND CFG_DONE · Match VCCIOCFG.",
                                "J3.11 → RST_N · J3.13 ← INIT_FLAG_N 与 CFG_DONE 的与信号 · 匹配 VCCIOCFG。",
                            ));
                        } else if board.family == fpga::Family::GateMate {
                            ui.label(l.t(
                                "CFG_MD = 0x4 · Mode 0. Connect J5 SCK, MOSI and CS# to SPI_CLK, SPI_D0 and SPI_CS_N. Leave MISO open.",
                                "CFG_MD = 0x4 · Mode 0。将 J5 SCK、MOSI、CS# 接到 SPI_CLK、SPI_D0、SPI_CS_N，MISO 悬空。",
                            ));
                            ui.label(l.t(
                                "J3.11 → RST_N · J3.13 ← CFG_DONE AND CFG_FAILED_N. Connect ground and use target-side pull-ups.",
                                "J3.11 → RST_N · J3.13 ← CFG_DONE 与 CFG_FAILED_N 的与信号。共地并在目标侧加上拉。",
                            ));
                        } else if board.family == fpga::Family::ForgeFpga {
                            ui.label(l.t(
                                "Workshop MCU export · Mode 0. Connect J5 SCK, CS#, MOSI and MISO to GPIO3, GPIO4, GPIO5 and GPIO6.",
                                "选择 Workshop 的 MCU 导出 · Mode 0。将 J5 SCK、CS#、MOSI、MISO 分别接到 GPIO3、GPIO4、GPIO5、GPIO6。",
                            ));
                            ui.label(l.t(
                                "J3.11 → PWR/nRST · J3.13 ← GPIO6/CONFIG. Hold EN/nSLEEP high, pull up PWR and CS#, and connect ground.",
                                "J3.11 → PWR/nRST · J3.13 ← GPIO6/CONFIG。保持 EN/nSLEEP 高电平，上拉 PWR 和 CS#，并共地。",
                            ));
                            ui.label(l.t(
                                "Start with the FPGA unconfigured and isolate the onboard MCU from these signals.",
                                "从 FPGA 未配置状态开始，并隔离板载 MCU 对这些信号的驱动。",
                            ));
                        } else if board.family == fpga::Family::AnlogicEf3 {
                            ui.label(l.t(
                                "Select Slave Serial and load the TD MCU BIN. Connect J5 SCK and MOSI to SCLK and DIN. Leave CS# and MISO open.",
                                "选择从动串行模式和 TD 导出的 MCU BIN。将 J5 SCK、MOSI 接到 SCLK、DIN，CS# 和 MISO 悬空。",
                            ));
                            ui.label(l.t(
                                "J3.11 → PROGRAMN · J3.13 ← INITN AND DONE. Use target-side pull-ups and match VCCO.",
                                "J3.11 → PROGRAMN · J3.13 ← INITN 与 DONE 的与信号。使用目标侧上拉，匹配 VCCO。",
                            ));
                        } else {
                            ui.label(l.t(
                                "Connect configuration RESET and CDONE as well as SPI. Select passive boot.",
                                "连接 SPI、配置复位和 CDONE，并选择被动配置模式。",
                            ));
                        }
                        ui.checkbox(
                            &mut self.isolated,
                            l.t(
                                "Boot NOR and onboard programmers are isolated from the configuration bus",
                                "启动 NOR 和板载编程器已与配置总线隔离",
                            ),
                        );
                    }
                } else {
                    kit::detail(
                        ui,
                        l.t("Backend", "后端"),
                        l.t(
                            "Bundled openFPGALoader · ProbeX Raw JTAG · No OpenOCD required",
                            "内置 openFPGALoader · ProbeX 原始 JTAG · 无需 OpenOCD",
                        ),
                    );
                    ui.label(
                        board
                            .tap_chain
                            .iter()
                            .map(|tap| tap.name.as_str())
                            .collect::<Vec<_>>()
                            .join(" → "),
                    );
                    ui.label(l.t(
                        "Connect TCK, TMS, TDI, TDO, GND and VTref.",
                        "连接 TCK、TMS、TDI、TDO、GND 和 VTref。",
                    ));
                    if dual_nor.is_some() {
                        ui.label(l.t(
                            "Connect and verify each isolated NOR separately. Each user image starts at 0x01000000.",
                            "分别连接、烧录并校验两颗隔离的 NOR，用户镜像从 0x01000000 写入。",
                        ));
                        ui.checkbox(
                            &mut self.isolated,
                            l.t(
                                "Both Flash images match the selected dual-NOR target",
                                "两份 Flash 镜像均与所选双片 NOR 目标匹配",
                            ),
                        );
                    }
                    if board.board_id == "pynq_z2" {
                        ui.label(l.t(
                            "Select JP1 JTAG boot and isolate onboard FTDI outputs.",
                            "将 JP1 设为 JTAG 启动，并隔离板载 FTDI 输出。",
                        ));
                    } else if board.board_id == "zedboard" {
                        ui.label(l.t(
                            "Use 3.3 V JTAG at J15. Set JP7 to GND for cascaded JTAG and JP8–JP10 to GND for JTAG boot. Remove the FMC card and disconnect onboard USB-JTAG.",
                            "使用 J15 的 3.3 V JTAG。JP7 接 GND 选择级联 JTAG，JP8–JP10 接 GND 选择 JTAG 启动。移除 FMC 扩展卡并断开板载 USB-JTAG。",
                        ));
                    } else if matches!(board.board_id.as_str(), "nexys_a7_50" | "nexys_a7_100") {
                        ui.label(l.t(
                            "Use the 3.3 V J10 JTAG footprint and keep the onboard USB-JTAG interface idle. Set JP1 to SPI Flash for power-on boot.",
                            "使用 3.3 V 的 J10 JTAG 焊盘，保持板载 USB-JTAG 空闲。需要上电从 Flash 启动时，将 JP1 设为 SPI Flash。",
                        ));
                    } else if board.board_id == "tangmega138kpro" {
                        ui.label(l.t(
                            "Match device B or C to the chip marking. Disconnect the dock debugger and use 3.3 V JTAG on SOM J5. Pin 1 carries 5 V. JTAG programs the U4 boot NOR.",
                            "按芯片丝印选择 B 或 C。断开底板调试器，在核心板 J5 接 3.3 V JTAG。1 脚是 5 V 电源。JTAG 烧录写入 U4 启动 NOR。",
                        ));
                    } else if board.board_id == "slogic16u3" {
                        ui.label(l.t(
                            "Identify the FPGA JTAG test pads and measure VTref before connecting.",
                            "接线前确认 FPGA 的 JTAG 测试焊盘并测量 VTref。",
                        ));
                        if flash {
                            ui.label(l.t(
                                "Programs the application from 0x0 and preserves the DFU recovery region.",
                                "从 0x0 烧录应用镜像，保留 DFU 恢复区。",
                            ));
                        }
                    } else if board.board_id == "kcu105" {
                        ui.label(l.t(
                            "Use J3 with the FMC JTAG chain bypassed. Keep the onboard Digilent module and system controller JTAG idle. Measure VTref before connecting.",
                            "使用 J3，旁路 FMC JTAG 链。保持板载 Digilent 模块和系统控制器的 JTAG 空闲，接线前测量 VTref。",
                        ));
                    } else if board.board_id == "vcu118"
                        || board.dual_nor(fpga::Mode::SpiFlash) == Some(fpga::DualNor::Innova2)
                    {
                        if board.board_id == "vcu118" {
                            ui.label(l.t(
                                "Use 1.8 V J3 and bypass both FMC JTAG ports. Keep the onboard Digilent module and system controller idle.",
                                "使用 1.8 V 的 J3，旁路两个 FMC JTAG 口，保持板载 Digilent 模块和系统控制器空闲。",
                            ));
                            if flash {
                                ui.checkbox(
                                    &mut self.isolated,
                                    l.t(
                                        "VCU118 Rev. 2.0 with two MT25QU01G devices",
                                        "板卡为配有两颗 MT25QU01G 的 VCU118 Rev. 2.0",
                                    ),
                                );
                            }
                        } else {
                            ui.label(l.t(
                                "Enable the card's external FPGA JTAG before connecting the 1.8 V signals.",
                                "启用板卡的外部 FPGA JTAG 后，再连接 1.8 V 信号。",
                            ));
                        }
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                    } else if board.board_id == "xem8310" {
                        ui.label(l.t(
                            "Use MC2 JTAG or the BRK8310 JTAG header. The module uses 1.8 V JTAG.",
                            "使用 MC2 JTAG 或 BRK8310 的 JTAG 接头。模块采用 1.8 V JTAG。",
                        ));
                        if let Some((min, max)) = board.jtag_voltage() {
                            kit::detail(
                                ui,
                                l.t("Target JTAG I/O", "目标 JTAG 电平"),
                                format!("{min}–{max} mV"),
                            );
                        }
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                    } else if board.part == "LFCPNX-100-9CBG256I" {
                        ui.label(l.t(
                            "Use the reference design's 3.3 V JTAG signals. Hold JTAG_EN high and match VTref to the target.",
                            "使用参考电路的 3.3 V JTAG 信号。将 JTAG_EN 保持为高电平，并让 VTref 与目标电平一致。",
                        ));
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                    } else if board.family == fpga::Family::Nexus {
                        ui.label(l.t(
                            "Fit JP1 to isolate onboard FTDI. Use J1 (pins 1/2/3/6/7/8 are VTref/TDO/TDI/TMS/GND/TCK) and measure VTref before connecting.",
                            "装上 JP1 隔离板载 FTDI。使用 J1（1/2/3/6/7/8 脚依次为 VTref/TDO/TDI/TMS/GND/TCK），连接前先测量 VTref。",
                        ));
                    } else if board.family.legacy_spartan() {
                        ui.label(l.t(
                            "Set the onboard FTDI JTAG outputs to high impedance before connecting.",
                            "连接前将板载 FTDI 的 JTAG 输出设为高阻态。",
                        ));
                        if let Some((min, max)) = board.jtag_voltage() {
                            kit::detail(
                                ui,
                                l.t("Target JTAG I/O", "目标 JTAG 电平"),
                                format!("{min}–{max} mV"),
                            );
                            ui.checkbox(
                                &mut self.level_shifter,
                                l.t(
                                    "External level shifter with matching voltage on both sides",
                                    "使用外部电平转换，两侧分别匹配电压",
                                ),
                            );
                        } else {
                            ui.label(l.t(
                                "Measure JTAG VTref before connecting.",
                                "连接前测量 JTAG VTref。",
                            ));
                        }
                    } else if board.family == fpga::Family::GateMate {
                        ui.label(l.t(
                            "Isolate the onboard programmer and reset with CFG_MD = 0xC.",
                            "隔离板载编程器，将 CFG_MD 设为 0xC 后复位。",
                        ));
                        if board.tap_chain.len() > 1 {
                            ui.label(l.t(
                                "Die 1A owns configuration. Die 1B stays in BYPASS.",
                                "Die 1A 负责配置，Die 1B 保持 BYPASS。",
                            ));
                        }
                        kit::detail(ui, l.t("Target JTAG I/O", "目标 JTAG 电平"), "2.5 V");
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                        if !flash {
                            ui.label(l.t(
                                "Check CFG_DONE and CFG_FAILED_N on the target after loading.",
                                "加载后在目标板检查 CFG_DONE 和 CFG_FAILED_N。",
                            ));
                        }
                    } else if board.board_id == "topaz_tz170_j484_jtag" {
                        ui.label(l.t(
                            "J9 1/2/3/4/5/9 = TDO/VTref/TCK/TDI/TMS/GND. Ground J9.6 to disable FTDI. Keep CRESET_N high.",
                            "J9.1/2/3/4/5/9 依次为 TDO/VTref/TCK/TDI/TMS/GND。将 J9.6 接地以隔离 FTDI，保持 CRESET_N 高电平。",
                        ));
                        kit::detail(ui, l.t("Target JTAG I/O", "目标 JTAG 电平"), "3.3 V");
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                        if !flash {
                            ui.label(l.t(
                                "Check CDONE (LED1) on the board after loading.",
                                "加载后在目标板检查 CDONE（LED1）。",
                            ));
                        }
                    } else if board.board_id == "step-mxo2_v2" {
                        ui.label(l.t(
                            "Isolate the onboard FT232HQ from TCK, TMS and TDI. Measure VTref before connecting.",
                            "将板载 FT232HQ 与 TCK、TMS、TDI 隔离，接线前测量 VTref。",
                        ));
                    } else if board.board_id == "ulx3s" {
                        ui.label(l.t(
                            "Use 3.3 V JTAG and isolate the onboard FTDI before connecting.",
                            "使用 3.3 V JTAG，连接前隔离板载 FTDI。",
                        ));
                        if flash {
                            ui.label(l.t(
                                "Factory .img at 0x0 · User .bit at 0x200000 to retain the recovery image.",
                                "原厂 .img 从 0x0 写入。用户 .bit 从 0x200000 写入可保留恢复镜像。",
                            ));
                        }
                    } else if board.fixed_flash_offset(fpga::Mode::JtagFlash).is_some() {
                        ui.label(l.t(
                            "Use the 3.3 V J6 JTAG pads. Power the board separately and connect VTref.",
                            "使用 3.3 V 的 J6 JTAG 焊盘。给目标板单独供电，并接上 VTref。",
                        ));
                        if flash {
                            ui.label(l.t(
                                "Programs the user bitstream and preserves the USB DFU bootloader and firmware.",
                                "烧录用户位流，保留 USB DFU 启动器和固件。",
                            ));
                        }
                    } else if board.board_id == "machXO3SK" {
                        ui.label(l.t(
                            "Use J1 for 3.3 V JTAG after isolating the onboard FTDI at R4–R7.",
                            "按板卡手册在 R4–R7 处隔离板载 FTDI，再接入 3.3 V 的 J1。",
                        ));
                        ui.checkbox(
                            &mut self.level_shifter,
                            l.t(
                                "External level shifter with matching voltage on both sides",
                                "使用外部电平转换，两侧分别匹配电压",
                            ),
                        );
                    } else if !matches!(board.family, fpga::Family::Xilinx) {
                        ui.label(l.t(
                            "Isolate any onboard debugger before driving the JTAG pins.",
                            "连接前隔离板载调试器的 JTAG 输出。",
                        ));
                    }
                    if board.family == fpga::Family::Anlogic && !flash {
                        ui.label(l.t(
                            "Check DONE on the target after loading.",
                            "加载后在目标板检查 DONE。",
                        ));
                    }
                    if flash && board.family == fpga::Family::Nexus {
                        ui.label(l.t(
                            "Boot image at 0x0 · Flash readback and FPGA reload check",
                            "启动镜像从 0x0 写入 · Flash 读回及 FPGA 重载检查",
                        ));
                    }
                    if flash && board.family == fpga::Family::MachXo {
                        if board.board_id == "machXO3SK" {
                            ui.label(l.t(
                                "Diamond ASCII Raw Hex updates configuration Flash and preserves UFM and feature settings.",
                                "Diamond ASCII Raw Hex 更新配置区，保留 UFM 和 Feature Row 设置。",
                            ));
                        }
                        ui.label(l.t(
                            "A JEDEC with UFM data erases the entire UFM sector before programming.",
                            "包含 UFM 数据的 JEDEC 镜像会在烧录前擦除整个 UFM 扇区。",
                        ));
                    }
                    if board.family == fpga::Family::MaxCpld {
                        ui.label(l.t(
                            "Select the single-device Quartus Program and Verify SVF exported at 100 kHz.",
                            "选择以 100 kHz 导出的 Quartus 单器件 Program and Verify SVF。",
                        ));
                    }
                    if mode == fpga::Mode::JtagFlash && board.family == fpga::Family::Efinix {
                        ui.label(l.t(
                            "Power-cycle the board after verified readback to boot from NOR.",
                            "读回校验后，请重新上电，让板卡从 NOR 启动。",
                        ));
                        if board.flash_offset(mode) {
                            ui.label(l.t(
                                "U26 boot NOR · SPI Active x1 HEX at 0x0 · Application BIN at its build offset",
                                "U26 启动 NOR · SPI Active x1 HEX 写入 0x0 · 应用 BIN 按构建偏移写入",
                            ));
                        }
                    }
                }
                if let Some(capacity) = board.capacity(mode) {
                    let memory = if mode == fpga::Mode::SpiFlash {
                        board
                            .direct_flash
                            .as_ref()
                            .map_or("SPI NOR", |memory| memory.model.as_str())
                    } else {
                        board
                            .boot_nor
                            .as_ref()
                            .map_or("SPI NOR", |memory| memory.model.as_str())
                    };
                    let per_chip = if versal_qspi || dual_nor.is_some() {
                        l.t(" per chip", " / 片")
                    } else {
                        ""
                    };
                    let size = if let Some(total) = board
                        .flash_bytes
                        .filter(|&total| mode == fpga::Mode::JtagFlash && total > capacity)
                    {
                        let writable = capacity - board.fixed_flash_offset(mode).unwrap_or(0);
                        format!(
                            "{} KiB · {} {} KiB",
                            total / 1024,
                            l.t("Writable", "可写"),
                            writable / 1024
                        )
                    } else {
                        format!("{} KiB{per_chip}", capacity / 1024)
                    };
                    ui.label(format!(
                        "{memory} · {size} · {}",
                        l.t("Readback verification", "读回校验")
                    ));
                }
                ui.weak(match board.verification(mode) {
                    fpga::Verification::ReferenceImage => l.t(
                        "Reference image verified offline · Board verification pending",
                        "参考镜像离线通过 · 实板待验",
                    ),
                    fpga::Verification::RecoveryImage => l.t(
                        "Recovery image verified offline · Application image pending",
                        "恢复位流离线通过 · 板级应用镜像待验",
                    ),
                    fpga::Verification::SyntheticModel => l.t(
                        "Synthetic model verified · Board image pending",
                        "合成向量离线通过 · 板级镜像待验",
                    ),
                });
            },
        );

        section_to_bottom(ui, l.t("Last result", "上次结果"), target_bottom, |ui| {
            if let Some(last) = &self.last_transfer {
                ui.label(egui::RichText::new(&last.step).strong());
                if let Some(last_event) = last.events.last() {
                    ui.weak(last_event);
                }
                if ui
                    .add_enabled(
                        self.transfer.is_none(),
                        egui::Button::new(l.t("Open details…", "查看详情…")),
                    )
                    .clicked()
                {
                    self.transfer = self.last_transfer.take();
                }
            } else {
                ui.weak(l.t(
                    "No FPGA operation has been executed in this session yet.",
                    "当前会话尚未执行过 FPGA 操作。",
                ));
            }
        })
        .1
    }

    pub(super) fn render_fpga_help(&self, ui: &mut egui::Ui, l: Language) {
        section(
            ui,
            l.t("JTAG & SPI programming", "JTAG 与 SPI 烧录"),
            |ui| {
                ui.label(l.t(
                "Choose your target FPGA board, pick a configuration mode (SRAM, JTAG-SPI Flash, Direct SPI NOR, Slave Serial, or SVF), and confirm the board wiring notes on the right.",
                "选择目标 FPGA 开发板及操作模式（SRAM、JTAG-SPI Flash、SPI NOR 直烧、从串行或 SVF），并核对右侧的接线与隔离确认项。",
            ));
                ui.label(l.t(
                "All Flash writes present a destination layout preview before erasing or writing non-volatile memory.",
                "所有非易失 Flash 写入在擦除前都会弹出地址区间与校验方式的二次确认框。",
            ));
            },
        );
        section(ui, "Vivado XVC", |ui| {
            ui.label(l.t(
                "Switch to Vivado XVC in the top bar to expose a local Xilinx Virtual Cable TCP server backed directly by ProbeX Raw JTAG.",
                "在顶部栏切换到 Vivado XVC，即可通过 ProbeX 原始 JTAG 提供本地 Xilinx Virtual Cable (TCP) 服务。",
            ));
        });
    }

    pub(super) fn render_fpga_notices(&self, ui: &mut egui::Ui, l: Language) {
        section(ui, l.t("Open-source components", "开源组件"), |ui| {
            let max_col = ((ui.available_width() - 28.) * 0.5).max(120.);
            egui::Grid::new("fpga-about-licenses")
                .striped(true)
                .spacing([18., 8.])
                .max_col_width(max_col)
                .show(ui, |ui| {
                    kit::caption(ui, l.t("Project", "项目"));
                    kit::caption(ui, l.t("License", "许可证"));
                    ui.end_row();
                    for (project, license, source) in [
                        (
                            "egui / eframe",
                            "MIT OR Apache-2.0",
                            "https://github.com/emilk/egui",
                        ),
                        (
                            "openFPGALoader FPGA backend",
                            "Apache-2.0",
                            "https://github.com/trabucayre/openFPGALoader",
                        ),
                        (
                            "openFPGALoader SPI NOR data",
                            "Apache-2.0",
                            "https://github.com/trabucayre/openFPGALoader",
                        ),
                        ("zlib", "Zlib", "https://zlib.net/"),
                        (
                            "nusb",
                            "Apache-2.0 OR MIT",
                            "https://github.com/kevinmehall/nusb",
                        ),
                        (
                            "crc32fast",
                            "MIT OR Apache-2.0",
                            "https://github.com/srijs/rust-crc32fast",
                        ),
                        ("rfd", "MIT", "https://github.com/PolyMeilex/rfd"),
                        (
                            "tempfile",
                            "MIT OR Apache-2.0",
                            "https://github.com/Stebalien/tempfile",
                        ),
                    ]
                    .into_iter()
                    .chain(
                        [
                            (
                                "LLVM C++ runtime",
                                "Apache-2.0 WITH LLVM-exception",
                                "https://llvm.org/",
                            ),
                            (
                                "MinGW-w64 runtime",
                                l.t("See bundled notices", "见随包许可声明"),
                                "https://www.mingw-w64.org/",
                            ),
                        ]
                        .into_iter()
                        .filter(|_| cfg!(windows)),
                    ) {
                        ui.hyperlink_to(project, source);
                        ui.add(egui::Label::new(license).wrap());
                        ui.end_row();
                    }
                });
            ui.collapsing(l.t("FPGA backend notices", "FPGA 后端许可证"), |ui| {
                kit::code(ui, include_str!("../../assets/fpga/NOTICE.txt"));
                kit::code(
                    ui,
                    include_str!("../../assets/fpga/openfpgaloader-LICENSE.txt"),
                );
            });
        });
    }
}
