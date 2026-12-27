// SPDX-License-Identifier: BSD-3-Clause
//! Inject live and replay clients into Direct Watch tests.
use probex_core::{Session, SharedProfile, TransportError, TunnelTransport, TUNNEL_ARM};
use probex_proto::{SessionId, TransportType};
use probex_runtime::RuntimeClient;
use probex_runtime::SessionMode;

struct Replay {
    pico2: bool,
    frames: Vec<Vec<u8>>,
}

impl TunnelTransport for Replay {
    fn shared_profile(&self) -> Option<SharedProfile> {
        self.pico2.then_some(SharedProfile::Pico2)
    }
    fn exchange(&mut self, tunnel: u8, payload: &[u8]) -> Result<Vec<u8>, TransportError> {
        match (tunnel, payload[0]) {
            (0, 35) => Ok(vec![35, 0]),
            (0, 1) => Ok(vec![1, 0, 2, 0, 0, 244, 31, 1, 0, 0, 0, 0, 54, 110, 1]),
            (0, 11) => Ok(vec![11, 0, 1, if self.pico2 { 7 } else { 8 }, 0, 0, 0]),
            _ => panic!("unexpected {tunnel} {payload:?}"),
        }
    }
    fn exchange_stream(
        &mut self,
        tunnel: u8,
        payload: &[u8],
    ) -> Result<Vec<Vec<u8>>, TransportError> {
        assert_eq!(tunnel, TUNNEL_ARM);
        assert_eq!(payload[0], 0x10);
        assert_eq!(payload[5], 2);
        assert_eq!(payload[6..10], 0x20000000u32.to_le_bytes());
        if payload[16] == 1 && payload[14] == 4 {
            assert_eq!(payload[15], 1);
        }
        Ok(std::mem::take(&mut self.frames))
    }
    fn exchange_deferred_response_with_status(
        &mut self,
        _: u8,
        _: &[Vec<u8>],
    ) -> Result<(Vec<u8>, u8), TransportError> {
        unreachable!()
    }
    fn max_payload(&self) -> usize {
        8180
    }
    fn set_max_payload(&mut self, _: usize) {}
    fn set_session_nonce(&mut self, _: u32) {}
}

pub(crate) fn hil_runtime() -> RuntimeClient {
    RuntimeClient::open()
}

pub(crate) fn pico_session(pico2: bool, frames: Vec<Vec<u8>>) -> (RuntimeClient, SessionId, u32) {
    let mut session = Session::new(Box::new(Replay { pico2, frames }));
    session.init().unwrap();
    let client = RuntimeClient::open();
    let clock_hz = if pico2 { 30_000_000 } else { 25_000_000 };
    let id = client
        .open_custom_session_for_test(
            SessionMode::ArmSwd,
            TransportType::Jtag4Wire,
            clock_hz,
            session,
        )
        .unwrap();
    (client, id, clock_hz)
}
