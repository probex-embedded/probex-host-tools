// SPDX-License-Identifier: BSD-3-Clause
use super::{Location, Mode, Pin};

pub(super) fn pins(mode: Mode) -> Vec<Pin> {
    use Location::{J4, P5};
    let pin = |signal, pad, location| Pin {
        signal,
        pad,
        location,
    };
    let ground = || pin("GND", "—", P5(6));
    let mut pins = match mode {
        Mode::Jtag => vec![
            pin("TCK →", "PF26", P5(23)),
            pin("TMS →", "PF11", P5(29)),
            pin("TDI →", "PF29", P5(19)),
            pin("TDO ←", "PF28", P5(21)),
            pin("nTRST →", "PF21", P5(32)),
        ],
        Mode::Cjtag => vec![pin("TCKC →", "PF26", P5(23)), pin("TMSC ↔", "PF11", P5(29))],
        Mode::Swd | Mode::Rvswd => {
            vec![
                pin("SWCLK →", "PF26", P5(23)),
                pin("SWDIO ↔", "PF11", P5(29)),
            ]
        }
        Mode::Sdi => vec![pin("SWIO ↔", "PF11", P5(29))],
        Mode::Uart => vec![pin("TXD →", "PY07", P5(5)), pin("RXD ←", "PY06", P5(3))],
        Mode::Spi => vec![
            pin("SCK →", "PE10", J4(9)),
            pin("CS# →", "PE11", J4(10)),
            pin("MISO ←", "PE12", J4(11)),
            pin("MOSI →", "PE13", J4(12)),
            pin("CFG RESET# →", "PE08", J4(7)),
            pin("CDONE ←", "PE09", J4(8)),
        ],
        Mode::Power | Mode::Controls | Mode::Gpio => Vec::new(),
    };
    if mode != Mode::Controls {
        pins.push(ground());
    }
    pins
}
