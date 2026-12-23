// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use probex_proto::{ClientError, DaemonError};

#[test]
fn repeating_session_refresh_while_in_flight_dispatches_once() {
    let mut ops = AsyncOps::default();
    let dispatched = (0..5).filter(|_| ops.begin(Operation::Sessions)).count();
    assert_eq!(dispatched, 1);
    ops.running.remove(&Operation::Sessions);
    assert!(ops.begin(Operation::Sessions));
}

#[test]
fn stale_session_context_patch_is_treated_as_detached() {
    let l = Language::English;
    let missing = || DaemonError::SessionNotFound { session: 2 };
    for response in [
        Ok(IpcResponse::Error { error: missing() }),
        Err(ClientError::Daemon(missing())),
    ] {
        assert_eq!(patch_session_context(response, l), Ok(false));
    }

    let mut runtime = RuntimeClient::with_responder(|_, _| IpcResponse::Ok);
    let response = runtime.request(&IpcRequest::PatchSessionContext {
        session: SessionId(2),
        context: probex_proto::SessionContext::default(),
    });
    assert_eq!(patch_session_context(response, l), Ok(true));
}

#[test]
fn other_context_patch_errors_are_still_reported() {
    let l = Language::English;
    let response = Ok(IpcResponse::Error {
        error: DaemonError::Other {
            message: "boom".into(),
        },
    });
    let error = patch_session_context(response, l).unwrap_err();
    assert!(error.contains("boom"), "{error}");
}
