// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

impl App {
    pub(crate) fn help(&self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        kit::page_title(ui, l.t("Help", "帮助"), "");
        super::super::command_palette::shortcut_help(ui, l);
        kit::card(ui, l.t("Connect a debugger", "连接调试器"), |ui| {
            ui.label(l.t("On the Debugger page, select a USB probe or switch to TCP and enter an IPv4 address or hostname. The default port is 7799.",
                "在调试器页选择 USB 探针，或切换到 TCP 并输入 IPv4 地址或主机名。默认端口为 7799。"));
            ui.label(l.t("Scan LAN searches all interfaces by default. You can also select one interface. On large networks, only the local /24 is scanned. Click Connect next to a result or enter host:port for other addresses. UF2 maintenance requires USB.",
                "点击“扫描局域网”默认查找所有网卡上的探针，也可单选网卡。大网段仅扫描本机所在的 /24。点击探针旁的“连接”，或直接输入“主机名:端口”访问其他地址。UF2 运维需要 USB 连接。"));
        });
        kit::card(ui, l.t("Program a target", "烧录目标设备"), |ui| {
            ui.label(l.t("Choose a device definition, a Flash bank and an image. Add a target script if the device needs additional initialization.",
                "选择设备定义、Flash 区域和镜像。目标需要额外初始化时，选择对应的脚本。"));
            ui.label(l.t("Check image validates the file and its Flash address ranges locally. Program & Verify writes the target and verifies the programmed data.",
                "检查镜像会在本地检查文件与 Flash 地址范围。烧录并校验会写入目标 Flash，并校验写入的数据。"));
            ui.label(l.t("Watch file reports changes. Select Automatically program changed image only when the chosen probe and target are ready.",
                "勾选“监视固件文件”后，镜像变化时会收到提示。确认探针与目标就绪后，再按需勾选“镜像变更后自动烧录”。"));
        });
        kit::card(
            ui,
            l.t("Inspect a running target", "检视运行中的目标"),
            |ui| {
                ui.label(l.t("In Live View, choose Direct Watch and load a 32-bit Arm or RISC-V ELF, or enter a RAM address. Use host polling for Arm JTAG.",
                "在实时视图中选择本地实时采样，载入 32 位 Arm 或 RISC-V ELF，也可以输入 RAM 地址。Arm JTAG 请使用主机轮询。"));
                ui.label(l.t("Inspect SVD in GDB Server shows an offline summary. Stop the server before using Inspector to read memory or registers on the same probe.",
                "GDB 服务器中的“查看 SVD”显示离线摘要。要在同一探针上用在线检视读取内存或寄存器，请先停止 GDB 服务器。"));
            },
        );
        kit::card(ui, l.t("Consoles", "控制台"), |ui| {
            ui.label(l.t("Dock SEGGER RTT or UART (CDC) to keep the same session visible on other pages. Record saves incoming bytes even after old rows scroll out of the buffer.",
                "停靠 SEGGER RTT 或 UART (CDC) 后，切换页面也能看到同一会话。录制会持续保存收到的原始字节，旧行移出缓冲区后仍保留在文件中。"));
        });
    }

    pub(crate) fn about(&self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        kit::page_title(ui, l.t("About ProbeX", "关于 ProbeX"), "");
        kit::columns(ui, 0.62, 720., |index, ui| {
            if index == 0 {
                kit::card(ui, l.t("Open-source components", "开源组件"), |ui| {
                    let max_col = ((ui.available_width() - 28.) * 0.5).max(120.);
                    egui::Grid::new("about-licenses")
                        .striped(true)
                        .spacing([20., 8.])
                        .max_col_width(max_col)
                        .show(ui, |ui| {
                        kit::caption(ui, l.t("Project", "项目"));
                        kit::caption(ui, l.t("License", "许可证"));
                        ui.end_row();
                        for (project, license, source) in [
                            ("egui / eframe", "MIT OR Apache-2.0", "https://github.com/emilk/egui"),
                            ("crc32fast", "MIT OR Apache-2.0", "https://github.com/srijs/rust-crc32fast"),
                            ("nusb", "Apache-2.0 OR MIT", "https://github.com/kevinmehall/nusb"),
                            ("hpm_sdk", "BSD-3-Clause", "https://github.com/hpmicro/hpm_sdk"),
                            ("CherryUSB", "Apache-2.0", "https://github.com/cherry-embedded/CherryUSB"),
                            ("pyOCD", "Apache-2.0", "https://github.com/pyocd/pyOCD"),
                            ("CH32 Flash algorithms", "MIT", "https://github.com/ch32-rs/flash-algorithms"),
                            ("probe-rs CH32 device files", "MIT", "https://github.com/probe-rs/probe-rs"),
                            ("Nordic nRF DFP", "BSD-3-Clause", "https://www.nordicsemi.com/Products/Development-tools/nRF-MDK/Download"),
                            ("STM32F3xx DFP", "Apache-2.0 · ARM notice", "https://github.com/Open-CMSIS-Pack/STM32F3xx_DFP"),
                            ("STM32 CMSIS DFPs", "Apache-2.0 · BSD-3-Clause · Arm notice", "https://github.com/Open-CMSIS-Pack"),
                            ("NXP MCUXpresso device loaders", "BSD-3-Clause", "https://github.com/nxp-mcuxpresso/mcuxsdk-manifests"),
                            ("Renesas FSP MRAM driver", "BSD-3-Clause", "https://github.com/renesas/fsp/tree/v6.7.0/ra/fsp/src/r_mram"),
                            ("STM32 open board data", "BSD-3-Clause", "https://github.com/STMicroelectronics/STM32_open_pin_data"),
                            ("object", "Apache-2.0 OR MIT", "https://github.com/gimli-rs/object"),
                            ("roxmltree", "MIT OR Apache-2.0", "https://github.com/RazrFalcon/roxmltree"),
                            ("ihex", "MIT OR Apache-2.0", "https://github.com/martinmroz/ihex"),
                            ("zip", "MIT", "https://github.com/zip-rs/zip2"),
                            ("rfd", "MIT", "https://github.com/PolyMeilex/rfd"),
                            ("serialport", "MPL-2.0", "https://github.com/serialport/serialport-rs"),
                            ("tempfile", "MIT OR Apache-2.0", "https://github.com/Stebalien/tempfile"),
                            ("egui bundled fonts", "OFL-1.1 · Ubuntu-font-1.0 · MIT", "https://github.com/emilk/egui/tree/0.32.3/crates/epaint_default_fonts/fonts"),
                        ] {
                            ui.hyperlink_to(project, source);
                            ui.add(egui::Label::new(license).wrap());
                            ui.end_row();
                        }
                    });
                    ui.collapsing(
                        l.t("pyOCD license and copyright", "pyOCD 许可证与版权"),
                        |ui| {
                            kit::code(ui, include_str!("../../../assets/pyocd-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/pyocd-catalog-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/pyocd-LICENSE.txt"));
                        },
                    );
                    ui.collapsing(
                        l.t("Device catalog notices", "设备目录许可证"),
                        |ui| {
                            kit::code(ui, include_str!("../../../assets/nordic-dfp-LICENSE.txt"));
                            kit::code(ui, include_str!("../../../assets/stm32f3-dfp-NOTICE.txt"));
                            kit::code(
                                ui,
                                include_str!("../../../assets/stm32-expanded-NOTICE.txt"),
                            );
                            kit::code(
                                ui,
                                include_str!("../../../assets/st-board-data-LICENSE.txt"),
                            );
                            kit::code(ui, include_str!("../../../assets/gd32e23x-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/nxp-expanded-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/renesas-ra8-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/wch-f1-NOTICE.txt"));
                            kit::code(ui, include_str!("../../../assets/dfp-inventory-NOTICE.txt"));
                        },
                    );
                });
            } else {
                kit::card(ui, "ProbeX Desktop", |ui| {
                    kit::detail(
                        ui,
                        l.t("App version", "应用版本"),
                        crate::shared::APP_VERSION,
                    );
                    kit::detail(ui, l.t("License", "项目许可"), "BSD-3-Clause");
                    kit::copy_button(
                        ui,
                        "version",
                        l.t("Copy version", "复制版本信息"),
                        crate::app::i18n::copied(l),
                        &format!("ProbeX Desktop {}", crate::shared::APP_VERSION),
                    );
                });
                kit::card(
                    ui,
                    l.t("Compatibility & companion tools", "兼容性与独立工具"),
                    |ui| {
                        kit::detail(ui, "SEGGER RTT", l.t("Protocol support", "协议兼容"));
                        kit::detail(
                            ui,
                            "probex-spi-programmer",
                            l.t("Standalone SPI NOR Programmer", "独立 SPI NOR 烧录器"),
                        );
                        kit::detail(
                            ui,
                            "probex-fpga-programmer",
                            l.t(
                                "Standalone FPGA Programmer & XVC",
                                "独立 FPGA 与 Vivado XVC 烧录器",
                            ),
                        );
                    },
                );
            }
        });
    }
}
