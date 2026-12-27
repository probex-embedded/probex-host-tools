// SPDX-License-Identifier: BSD-3-Clause
use crate::exit::Failure;
use probex_runtime::RuntimeClient;
use std::path::PathBuf;

#[derive(clap::Subcommand, Clone, Debug, PartialEq, Eq)]
pub enum Swo {
    /// Report maximum baud and DMA capacity, or supported=false on legacy firmware.
    Capabilities,
    /// Preview STM32F103ZE SWD AP0 configuration without target writes.
    Preview {
        #[arg(long, default_value_t = 2_000_000)]
        baud: u32,
        #[arg(long)]
        trace_clock_hz: u32,
    },
    /// Save raw NRZ. Passive unless explicitly configuring STM32F103ZE.
    Capture {
        #[arg(long, default_value_t=2_000_000, value_parser=clap::value_parser!(u32).range(10_000..))]
        baud: u32,
        /// Temporarily configure SWD AP0, ITM port 0 and restore on exit.
        #[arg(long,requires_all=["trace_clock_hz","confirm_pb3"])]
        configure_stm32f103ze: bool,
        #[arg(long, requires = "configure_stm32f103ze")]
        trace_clock_hz: Option<u32>,
        /// Confirm that PB3 is available for SWO.
        #[arg(long, requires = "configure_stm32f103ze")]
        confirm_pb3: bool,
        /// Stop after this many milliseconds. Zero or omitted runs until Ctrl-C.
        #[arg(long, default_value_t = 0)]
        duration_ms: u64,
        /// Stream to a new binary file. Failed recordings may be partial.
        #[arg(long)]
        output: PathBuf,
        /// Also report the first 1024 decoded bytes on an ITM stimulus port.
        #[arg(long, value_parser=clap::value_parser!(u8).range(0..=31))]
        itm_port: Option<u8>,
    },
}

pub fn run(client: &RuntimeClient, probe: &str, action: Swo) -> Result<(), Failure> {
    let report = match action {
        Swo::Capabilities => {
            let (caps, rates) = match client.swo_discovery(probe)? {
                Some((c, r)) => (Some(c), r),
                None => (None, None),
            };
            serde_json::json!({"supported":caps.is_some(),"capabilities":caps,"rates":rates})
        }
        Swo::Preview {
            baud,
            trace_clock_hz,
        } => serde_json::json!(client.preview_swo_target(probe, baud, trace_clock_hz)?),
        Swo::Capture {
            configure_stm32f103ze,
            trace_clock_hz,
            confirm_pb3,
            baud,
            duration_ms,
            output,
            itm_port,
        } => {
            if configure_stm32f103ze && (!confirm_pb3 || itm_port.unwrap_or(0) != 0) {
                return Err(Failure::usage(
                    "STM32F103ZE requires PB3 confirmation and ITM port 0",
                ));
            }
            if output.exists() {
                return Err(Failure::usage("SWO output already exists"));
            }
            let stop = crate::periodic::interrupt()?;
            let mut decoder = probex_core::ItmDecoder::default();
            let mut bytes = Vec::new();
            let cancelled = || stop.load(std::sync::atomic::Ordering::Relaxed);
            let observe = |chunk: &[u8]| {
                if let Some(port) = itm_port {
                    if bytes.len() < 1024 {
                        decoder.push(port, chunk, &mut bytes);
                        bytes.truncate(1024);
                    }
                }
                !cancelled()
            };
            let mut trace_retained = None;
            let trace = if configure_stm32f103ze {
                let approval = client.preview_swo_target(
                    probe,
                    baud,
                    trace_clock_hz.ok_or_else(|| Failure::usage("Missing trace clock"))?,
                )?;
                let report = client.record_swo_target_report(
                    probe,
                    &approval,
                    duration_ms,
                    &output,
                    cancelled,
                    observe,
                )?;
                trace_retained = Some(report.trace_retained);
                Some(report.trace)
            } else {
                client.record_swo(probe, baud, duration_ms, &output, observe)?
            }
            .ok_or_else(|| Failure::usage("SWO is unavailable on this probe or firmware"))?;
            let preview = itm_port.map(|_| String::from_utf8_lossy(&bytes));
            let mut result = serde_json::json!({"baud":trace.baud,"bytes":trace.bytes,"output":output,"itm":preview});
            if let Some(retained) = trace_retained {
                result["trace_retained"] = retained.into();
            }
            result
        }
    };
    crate::outln!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{to_invocation, Cli};
    use clap::Parser;
    #[test]
    fn target_setup_requires_clock_and_explicit_consent() {
        let args = ["probex-cli", "swo", "capture", "--output", "a.swo"];
        for extra in [
            vec!["--configure-stm32f103ze"],
            vec!["--confirm-pb3"],
            vec!["--trace-clock-hz", "72000000"],
            vec!["--configure-stm32f103ze", "--trace-clock-hz", "72000000"],
            vec!["--configure-stm32f103ze", "--confirm-pb3"],
        ] {
            assert!(Cli::try_parse_from(args.into_iter().chain(extra)).is_err());
        }
    }

    #[test]
    fn swo_is_probe_only_and_validates_baud_duration_and_port() {
        for args in [
            vec!["probex-cli", "swo", "capabilities"],
            vec![
                "probex-cli",
                "swo",
                "capture",
                "--output",
                "a.swo",
                "--itm-port",
                "0",
            ],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert!(!to_invocation(cli.command.as_ref().unwrap())
                .unwrap()
                .uses_target());
        }
        for (key, value) in [
            ("--baud", "9999"),
            ("--duration-ms", "-1"),
            ("--itm-port", "32"),
        ] {
            assert!(Cli::try_parse_from([
                "probex-cli",
                "swo",
                "capture",
                "--output",
                "a.swo",
                key,
                value
            ])
            .is_err());
        }
    }
}
