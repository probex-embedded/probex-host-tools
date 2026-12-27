// SPDX-License-Identifier: BSD-3-Clause
use crate::exit::Failure;
use probex_runtime::RuntimeClient;
use std::path::PathBuf;

#[derive(clap::Subcommand, Clone, Debug, PartialEq, Eq)]
pub enum Swo {
    /// Report maximum baud and DMA capacity, or supported=false on legacy firmware.
    Capabilities,
    /// Save a verified raw trace. Close CDC first. Does not change target registers.
    Capture {
        #[arg(long, default_value_t=2_000_000, value_parser=clap::value_parser!(u32).range(10_000..=8_000_000))]
        baud: u32,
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
            let caps = client.swo_capabilities(probe)?;
            serde_json::json!({"supported":caps.is_some(),"capabilities":caps})
        }
        Swo::Capture {
            baud,
            duration_ms,
            output,
            itm_port,
        } => {
            if output.exists() {
                return Err(Failure::usage("SWO output already exists"));
            }
            let stop = crate::periodic::interrupt()?;
            let mut decoder = probex_core::ItmDecoder::default();
            let mut bytes = Vec::new();
            let trace = client
                .record_swo(probe, baud, duration_ms, &output, |chunk| {
                    if let Some(port) = itm_port {
                        if bytes.len() < 1024 {
                            decoder.push(port, chunk, &mut bytes);
                            bytes.truncate(1024);
                        }
                    }
                    !stop.load(std::sync::atomic::Ordering::Relaxed)
                })?
                .ok_or_else(|| Failure::usage("SWO is unavailable on this probe or firmware"))?;
            let preview = itm_port.map(|_| String::from_utf8_lossy(&bytes));
            serde_json::json!({"baud":trace.baud,"bytes":trace.bytes,"output":output,"itm":preview})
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
