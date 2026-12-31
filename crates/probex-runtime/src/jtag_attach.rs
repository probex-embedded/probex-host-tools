// SPDX-License-Identifier: BSD-3-Clause

//! Negotiate one four-wire DTM on the transport already held by the worker.
//! The UI only exchanges values with the worker. It never owns the probe.

use crate::{jtag_chain::JtagChain, RuntimeClient};
use probex_proto::{ClientError, DaemonError, FirmwareStatus, IpcRequest, IpcResponse, SessionId};
use std::sync::Arc;

pub enum JtagAction {
    Verify(Vec<u8>),
    Select(usize),
    Cancel,
}

pub(crate) type Selector =
    Arc<dyn Fn(&JtagChain, Option<&str>) -> Result<JtagAction, String> + Send + Sync>;

fn failed(reason: impl Into<String>) -> ClientError {
    ClientError::Daemon(DaemonError::AttachFailed {
        reason: reason.into(),
    })
}

impl RuntimeClient {
    /// Install a foreground chooser on this client and its clones only.
    pub fn with_jtag_selector(
        mut self,
        choose: impl Fn(&JtagChain, Option<&str>) -> Result<JtagAction, String> + Send + Sync + 'static,
    ) -> Self {
        self.jtag_selector = Some(Arc::new(choose));
        self
    }

    pub fn has_jtag_selector(&self) -> bool {
        self.jtag_selector.is_some()
    }

    /// Run after pin configuration (and any InitTarget script), before DM discovery.
    pub fn select_jtag_dtm(&self, session: SessionId) -> Result<(JtagChain, usize), ClientError> {
        self.negotiate_jtag(|payload| {
            let req = IpcRequest::TunnelExchange {
                session,
                tunnel: 1,
                instance: 0,
                payload_len: payload.len() as u32,
            };
            match self.clone().request_with_bulk(&req, payload)? {
                IpcResponse::Data { data } => Ok(data),
                IpcResponse::Error { error } => Err(ClientError::Daemon(error)),
                _ => Err(ClientError::InvalidResponse),
            }
        })
    }

    pub(crate) fn negotiate_jtag(
        &self,
        mut exchange: impl FnMut(&[u8]) -> Result<Vec<u8>, ClientError>,
    ) -> Result<(JtagChain, usize), ClientError> {
        let choose = self
            .jtag_selector
            .as_ref()
            .ok_or_else(|| failed("Missing JTAG selector"))?;
        let read = |reply: &[u8]| match reply {
            [0x41, 0, body @ ..] => JtagChain::decode(body).map_err(failed),
            [0x41, status, ..] => Err(failed(format!("GET_JTAG_CHAIN failed ({status:#04x})"))),
            _ => Err(ClientError::InvalidResponse),
        };
        let mut chain = read(&exchange(&[0x41])?)?;
        let mut error = None;
        loop {
            match choose(&chain, error).map_err(failed)? {
                JtagAction::Cancel => return Err(failed("JTAG selection cancelled")),
                JtagAction::Verify(lengths) => {
                    chain.validate_lengths(&lengths).map_err(failed)?;
                    let mut query = vec![0x41, lengths.len() as u8];
                    query.extend_from_slice(&lengths);
                    // Scalar USB exchanges surface nonzero status as a typed
                    // error. A status-preserving transport returns it in byte 1.
                    let reply = exchange(&query);
                    if matches!(
                        reply.as_deref(),
                        Ok([0x41, 2 | 8, ..])
                            | Err(ClientError::Daemon(DaemonError::Firmware {
                                tunnel: 1,
                                opcode: 0x41,
                                status: FirmwareStatus::InvalidArgument | FirmwareStatus::IoFault,
                                ..
                            }))
                    ) {
                        error = Some("The probe rejected this IR layout.");
                        continue;
                    }
                    let verified = read(&reply?)?;
                    if verified.generation != chain.generation
                        || verified
                            .taps
                            .iter()
                            .map(|t| t.idcode)
                            .ne(chain.taps.iter().map(|t| t.idcode))
                        || verified.layout != 2
                        || verified.lengths() != lengths
                    {
                        return Err(failed("JTAG chain changed while checking the IR layout"));
                    }
                    error = None;
                    chain = verified;
                }
                JtagAction::Select(index) => {
                    let tap = chain
                        .taps
                        .get(index)
                        .filter(|tap| tap.state == 1)
                        .ok_or_else(|| failed("Select a verified RISC-V DTM"))?;
                    let mut select = vec![1, index as u8, chain.taps.len() as u8];
                    select.extend(chain.lengths());
                    let response = exchange(&select)?;
                    // Payload includes opcode/status before the 41-byte interface body.
                    if response.len() < 43
                        || response[..2] != [1, 0]
                        || response[4] != 1
                        || response[5..9] != chain.generation.to_le_bytes()
                        || response[13..17] != tap.idcode.to_le_bytes()
                    {
                        return Err(failed("JTAG selection failed or target changed"));
                    }
                    return Ok((chain, index));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERATION: u32 = 0x1234_abcd;
    const DTM: u32 = 0x1030_7a6d;
    const COMPANION: u32 = 0x7900_07a3;

    fn client() -> RuntimeClient {
        RuntimeClient::with_responder(|_, _| panic!("unexpected IPC"))
    }

    // Full logical replies, including opcode and status. The ambiguous
    // capture has possible TAP starts at bits 0, 2 and 5.
    fn scan(layout: u8, taps: [(u32, u8, u8); 2]) -> Vec<u8> {
        let count = taps.iter().filter(|tap| tap.2 == 1).count();
        let mut data = vec![0x41, 0, 2, 13, layout, count as u8];
        data.extend(GENERATION.to_le_bytes());
        let capture: u64 = if layout == 1 { 0x21 } else { 0x25 };
        data.extend(capture.to_le_bytes());
        for (id, width, state) in taps {
            data.extend(id.to_le_bytes());
            data.extend([width, state]);
        }
        data
    }

    fn ambiguous() -> Vec<u8> {
        scan(0, [(COMPANION, 0, 2), (DTM, 0, 2)])
    }

    fn interface() -> Vec<u8> {
        let mut data = vec![1, 0, 1, 32, 1];
        data.extend(GENERATION.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(DTM.to_le_bytes());
        data.extend(0x71u32.to_le_bytes());
        data.extend([1, 7]);
        data.resize(43, 0);
        data
    }

    #[test]
    fn unique_dtm_after_bypass_uses_its_physical_index_and_width() {
        let runtime = client().with_jtag_selector(|chain, error| {
            assert!(error.is_none());
            let [index] = chain.verified()[..] else {
                panic!("expected a unique DTM");
            };
            Ok(JtagAction::Select(index))
        });
        let mut requests = Vec::new();
        let (chain, index) = runtime
            .negotiate_jtag(|payload| {
                requests.push(payload.to_vec());
                Ok(match payload {
                    [0x41] => scan(1, [(0, 5, 0), (DTM, 8, 1)]),
                    [1, 1, 2, 5, 8] => interface(),
                    _ => panic!("unexpected request {payload:?}"),
                })
            })
            .unwrap();
        assert_eq!(requests, [vec![0x41], vec![1, 1, 2, 5, 8]]);
        assert_eq!(index, 1);
        assert_eq!(chain.taps[index].idcode, DTM);
    }

    #[test]
    fn manual_choice_distinguishes_two_dtms_with_the_same_id() {
        let runtime = client().with_jtag_selector(|chain, _| {
            assert_eq!(chain.verified(), [0, 1]);
            Ok(JtagAction::Select(1))
        });
        let (_, index) = runtime
            .negotiate_jtag(|payload| match payload {
                [0x41] => Ok(scan(1, [(DTM, 5, 1), (DTM, 8, 1)])),
                [1, 1, 2, 5, 8] => Ok(interface()),
                _ => panic!("unexpected request {payload:?}"),
            })
            .unwrap();
        assert_eq!(index, 1);
    }

    #[test]
    fn rejected_layout_can_be_corrected_on_the_same_session() {
        for status in [2, 8] {
            for preserve_status in [false, true] {
                let step = std::sync::atomic::AtomicUsize::new(0);
                let runtime = RuntimeClient::with_responder(move |req, payload| {
                    assert!(matches!(req, IpcRequest::TunnelExchange {
                        session: SessionId(9), tunnel: 1, instance: 0, payload_len,
                    } if *payload_len as usize == payload.len()));
                    let step = step.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let data = match (step, payload) {
                        (0, [0x41]) => ambiguous(),
                        (1, [0x41, 2, 2, 11]) => vec![0x41, status],
                        (2, [0x41, 2, 5, 8]) => scan(2, [(COMPANION, 5, 0), (DTM, 8, 1)]),
                        (3, [1, 1, 2, 5, 8]) => interface(),
                        _ => panic!("unexpected request {payload:?} at step {step}"),
                    };
                    // Use the native transport's actual scalar status conversion.
                    match probex_core::transport_wire::scalar_response(
                        1,
                        payload[0],
                        data,
                        0,
                        preserve_status,
                    ) {
                        Ok(data) => IpcResponse::Data { data },
                        Err(err) => IpcResponse::Error {
                            error: crate::SessionError::from(err).into(),
                        },
                    }
                })
                .with_jtag_selector(|chain, error| {
                    Ok(match (chain.layout, error) {
                        (0, None) => JtagAction::Verify(vec![2, 11]),
                        (0, Some(_)) => JtagAction::Verify(vec![5, 8]),
                        (2, None) => JtagAction::Select(1),
                        _ => panic!("unexpected selector state"),
                    })
                });
                let (chain, index) = runtime.select_jtag_dtm(SessionId(9)).unwrap();
                assert_eq!(chain.lengths(), [5, 8]);
                assert_eq!(index, 1);
            }
        }
    }

    #[test]
    fn unrelated_failures_are_never_retried_as_layout_errors() {
        let runtime = client().with_jtag_selector(|_, error| {
            assert!(error.is_none(), "unexpected retry");
            Ok(JtagAction::Verify(vec![5, 8]))
        });
        let firmware = |tunnel, opcode, status| {
            ClientError::Daemon(DaemonError::Firmware {
                tunnel,
                opcode,
                status,
                message: String::new(),
            })
        };
        for error in [
            firmware(1, 0x41, FirmwareStatus::Busy),
            firmware(2, 0x41, FirmwareStatus::IoFault),
            firmware(1, 1, FirmwareStatus::InvalidArgument),
            ClientError::Daemon(DaemonError::ChannelClosed),
        ] {
            let result = runtime.negotiate_jtag(|payload| match payload {
                [0x41] => Ok(ambiguous()),
                [0x41, 2, 5, 8] => Err(error.clone()),
                _ => panic!("unexpected request {payload:?}"),
            });
            assert_eq!(result, Err(error));
        }
    }

    #[test]
    fn cancel_invalid_widths_and_unverified_indices_never_send_a_selection() {
        let actions: [fn() -> JtagAction; 4] = [
            || JtagAction::Cancel,
            || JtagAction::Verify(vec![6, 7]),
            || JtagAction::Select(0),
            || JtagAction::Select(2),
        ];
        for action in actions {
            let runtime = client().with_jtag_selector(move |_, _| Ok(action()));
            assert!(runtime
                .negotiate_jtag(|payload| {
                    assert_eq!(payload, [0x41]);
                    Ok(ambiguous())
                })
                .is_err());
        }
    }

    #[test]
    fn verification_must_match_the_original_chain_and_requested_layout() {
        let mut stale = scan(2, [(COMPANION, 5, 0), (DTM, 8, 1)]);
        stale[6] ^= 1;
        for reply in [
            stale,
            scan(2, [(0, 5, 0), (DTM, 8, 1)]),
            scan(2, [(COMPANION, 2, 0), (DTM, 11, 1)]),
            scan(1, [(COMPANION, 5, 0), (DTM, 8, 1)]),
        ] {
            let runtime = client().with_jtag_selector(|chain, _| {
                assert_eq!(chain.layout, 0);
                Ok(JtagAction::Verify(vec![5, 8]))
            });
            assert!(runtime
                .negotiate_jtag(|payload| match payload {
                    [0x41] => Ok(ambiguous()),
                    [0x41, 2, 5, 8] => Ok(reply.clone()),
                    _ => panic!("selected a changed chain"),
                })
                .is_err());
        }
    }

    #[test]
    fn invalid_or_stale_interface_receipts_do_not_complete_selection() {
        let runtime = client().with_jtag_selector(|_, _| Ok(JtagAction::Select(1)));
        // Opcode, status, transport, generation, selected IDCODE, truncation.
        for offset in [0, 1, 4, 8, 16, 42] {
            let mut reply = interface();
            if offset == 42 {
                reply.truncate(42);
            } else {
                reply[offset] ^= 1;
            }
            assert!(runtime
                .negotiate_jtag(|payload| match payload {
                    [0x41] => Ok(scan(1, [(COMPANION, 5, 0), (DTM, 8, 1)])),
                    [1, 1, 2, 5, 8] => Ok(reply.clone()),
                    _ => panic!("unexpected request {payload:?}"),
                })
                .is_err());
        }
    }
}
