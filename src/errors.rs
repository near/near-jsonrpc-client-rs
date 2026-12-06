//! Error types.
use std::io;

use thiserror::Error;

use near_jsonrpc_primitives::errors::{RpcError, RpcErrorKind, RpcRequestValidationErrorKind};
use near_jsonrpc_primitives::message::{self, Message};

/// Potential errors returned while sending a request to the RPC server.
#[derive(Debug, Error)]
pub enum JsonRpcTransportSendError {
    /// Client is unable to serialize the request payload before sending it to the server.
    #[error("error while serializing payload: [{0}]")]
    PayloadSerializeError(io::Error),
    /// Client is unable to send the request to the server.
    #[error("error while sending payload: [{0}]")]
    PayloadSendError(reqwest::Error),
}

/// Potential errors returned when the client has an issue parsing the response of a method call.
#[derive(Debug, Error)]
pub enum JsonRpcTransportHandlerResponseError {
    /// Client fails to deserialize the result of a method call.
    #[error("error while parsing method call result: [{0}]")]
    ResultParseError(serde_json::Error),
    /// Client fails to deserialize the error message returned from a method call.
    #[error("error while parsing method call error message: [{0}]")]
    ErrorMessageParseError(serde_json::Error),
}

/// Potential errors returned while receiving responses from an RPC server.
#[derive(Debug, Error)]
pub enum JsonRpcTransportRecvError {
    /// Client receives a JSON RPC message body that isn't structured as a response.
    ///
    /// Boxed because `Message` embeds `serde_json::Value`, which grows large enough under
    /// `serde_json/preserve_order` to trip `clippy::result_large_err` downstream.
    #[error("unexpected server response: [{0:?}]")]
    UnexpectedServerResponse(Box<Message>),
    /// Client is unable to read the response from the RPC server.
    #[error("error while reading response: [{0}]")]
    PayloadRecvError(reqwest::Error),
    /// The base response structure is malformed e.g. meta properties like RPC version are missing.
    #[error("error while parsing server response: [{0:?}]")]
    PayloadParseError(message::Broken),
    /// Potential errors returned when the client has an issue parsing the response of a method call.
    #[error(transparent)]
    ResponseParseError(JsonRpcTransportHandlerResponseError),
}

/// Potential errors returned while sending requests to or receiving responses from the RPC server.
#[derive(Debug, Error)]
pub enum RpcTransportError {
    /// Potential errors returned while sending a request to the RPC server.
    #[error(transparent)]
    SendError(JsonRpcTransportSendError),
    /// Potential errors returned while receiving a response from an RPC server.
    #[error(transparent)]
    RecvError(JsonRpcTransportRecvError),
}

/// Unexpected status codes returned by the RPC server.
#[derive(Debug, Error)]
pub enum JsonRpcServerResponseStatusError {
    /// The RPC client is unauthorized.
    #[error("this client is unauthorized")]
    Unauthorized,
    /// The RPC client exceeds the rate limit by sending too many requests.
    #[error("this client has exceeded the rate limit")]
    TooManyRequests,
    #[error("the server returned status code 400 - bad request")]
    BadRequest,
    #[error("the request failed with timeout error")]
    TimeoutError,
    #[error("the server is unavailable")]
    ServiceUnavailable,
    /// The RPC server returned a non-200 status code.
    #[error("the server returned a non-OK (200) status code: [{status}]")]
    Unexpected { status: reqwest::StatusCode },
}

/// Potential errors returned by the RPC server.
#[derive(Debug, Error)]
pub enum JsonRpcServerError<E> {
    /// An invalid RPC method is called or the RPC methdo is unable to parse the provided arguments.
    #[error("request validation error: [{0:?}]")]
    RequestValidationError(RpcRequestValidationErrorKind),
    /// RPC method call error.
    #[error("handler error: [{0}]")]
    HandlerError(E),
    /// The RPC server returned an internal server error.
    #[error("internal error: [{info:?}]")]
    InternalError { info: Option<String> },
    /// The RPC server returned a response without context i.e. a response the client doesn't expect.
    #[error("error response lacks context: {0}")]
    NonContextualError(RpcError),
    /// Unexpected status codes returned by the RPC server.
    #[error(transparent)]
    ResponseStatusError(JsonRpcServerResponseStatusError),
}

/// Potential errors returned by the RPC client.
#[derive(Debug, Error)]
pub enum JsonRpcError<E> {
    /// Potential errors returned while sending requests to or receiving responses from the RPC server.
    #[error(transparent)]
    TransportError(RpcTransportError),
    /// Potential errors returned by the RPC server.
    #[error(transparent)]
    ServerError(JsonRpcServerError<E>),
}

/// A typed RPC error with optional details from the HTTP response.
#[derive(Debug, Error)]
#[error("{error}")]
pub struct JsonRpcErrorWithHttpDetails<E> {
    /// The same error that [`crate::JsonRpcClient::call`] returns.
    #[source]
    pub error: JsonRpcError<E>,
    /// Present only when the server returned a non-200 HTTP status.
    pub response: Option<Box<HttpErrorResponse>>,
}

impl<E> From<JsonRpcError<E>> for JsonRpcErrorWithHttpDetails<E> {
    fn from(error: JsonRpcError<E>) -> Self {
        Self {
            error,
            response: None,
        }
    }
}

/// Details of a non-200 HTTP response. Headers and body may contain sensitive data.
pub struct HttpErrorResponse {
    /// Original HTTP status, including codes without a dedicated RPC error.
    pub status: reqwest::StatusCode,
    /// All response headers, including repeated values.
    pub headers: reqwest::header::HeaderMap,
    /// The first 64 KiB of the body, without assuming a text encoding or JSON.
    pub body: Vec<u8>,
    /// Whether the body exceeded the size limit.
    pub truncated: bool,
    /// Set if the stream failed before we finished reading it.
    pub body_error: Option<reqwest::Error>,
}

impl std::fmt::Debug for HttpErrorResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpErrorResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .field("truncated", &self.truncated)
            .field("body_error", &self.body_error)
            .finish_non_exhaustive()
    }
}

impl HttpErrorResponse {
    pub(crate) async fn read(mut response: reqwest::Response) -> Self {
        const LIMIT: usize = 64 * 1024;
        let mut details = Self {
            status: response.status(),
            headers: std::mem::take(response.headers_mut()),
            body: Vec::new(),
            truncated: false,
            body_error: None,
        };
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    let remaining = LIMIT - details.body.len();
                    details
                        .body
                        .extend_from_slice(&chunk[..chunk.len().min(remaining)]);
                    if chunk.len() > remaining {
                        details.truncated = true;
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    details.body_error = Some(error);
                    break;
                }
            }
        }
        details
    }
}

impl<E> JsonRpcError<E> {
    pub fn handler_error(&self) -> Option<&E> {
        if let Self::ServerError(JsonRpcServerError::HandlerError(err)) = self {
            return Some(err);
        }
        None
    }
}

impl<E: super::methods::RpcHandlerError> From<RpcError> for JsonRpcError<E> {
    fn from(err: RpcError) -> Self {
        let mut handler_parse_error = None;
        match err.error_struct {
            Some(RpcErrorKind::HandlerError(ref handler_error)) => {
                match E::parse(*handler_error.clone()) {
                    Ok(handler_error) => {
                        return JsonRpcError::ServerError(JsonRpcServerError::HandlerError(
                            handler_error,
                        ));
                    }
                    Err(err) => {
                        handler_parse_error.replace(err);
                    }
                }
            }
            Some(RpcErrorKind::RequestValidationError(err)) => {
                return JsonRpcError::ServerError(JsonRpcServerError::RequestValidationError(err));
            }
            Some(RpcErrorKind::InternalError(err)) => {
                return JsonRpcError::ServerError(JsonRpcServerError::InternalError {
                    info: err["info"]["error_message"]
                        .as_str()
                        .map(|info| info.to_string()),
                });
            }
            None => {}
        }
        if let Some(ref raw_err_data) = err.data {
            match E::parse_legacy_error(*raw_err_data.clone()) {
                Some(Ok(handler_error)) => {
                    return JsonRpcError::ServerError(JsonRpcServerError::HandlerError(
                        handler_error,
                    ));
                }
                Some(Err(err)) => {
                    handler_parse_error.replace(err);
                }
                None => {}
            }
        }
        if let Some(err) = handler_parse_error {
            return JsonRpcError::TransportError(RpcTransportError::RecvError(
                JsonRpcTransportRecvError::ResponseParseError(
                    JsonRpcTransportHandlerResponseError::ErrorMessageParseError(err),
                ),
            ));
        }
        JsonRpcError::ServerError(JsonRpcServerError::NonContextualError(err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::tx_status::{RpcTransactionError, TimeoutErrorCause};
    use near_primitives::views::TxExecutionStatus;

    /// Wraps a handler-error `cause` the way nearcore's JSON-RPC server emits it.
    fn handler_error(cause: serde_json::Value) -> JsonRpcError<RpcTransactionError> {
        let rpc_error: RpcError = serde_json::from_value(serde_json::json!({
            "name": "HANDLER_ERROR",
            "cause": cause,
            "code": -32000,
            "message": "Server error",
            "data": "Timeout",
        }))
        .expect("valid RpcError envelope");
        rpc_error.into()
    }

    /// nearcore <= 2.13 serializes the unit `TimeoutError` with no `info` at all.
    #[test]
    fn parses_bare_timeout_error_from_pre_2_14_nodes() {
        let err = handler_error(serde_json::json!({ "name": "TIMEOUT_ERROR" }));
        assert!(
            matches!(
                err.handler_error(),
                Some(RpcTransactionError::TimeoutError(None))
            ),
            "unexpected: {err:#?}"
        );
    }

    /// nearcore 2.14 attaches the cause under `info`; `PENDING` carries the last-known status.
    #[test]
    fn parses_pending_timeout_error_from_2_14_nodes() {
        let err = handler_error(serde_json::json!({
            "name": "TIMEOUT_ERROR",
            "info": {
                "cause": "PENDING",
                "status": { "final_execution_status": "INCLUDED" }
            }
        }));
        match err.handler_error() {
            Some(RpcTransactionError::TimeoutError(Some(TimeoutErrorCause::Pending {
                status,
            }))) => {
                assert!(matches!(
                    status.final_execution_status,
                    TxExecutionStatus::Included
                ));
                assert!(status.final_execution_outcome.is_none());
            }
            other => panic!("unexpected: {other:#?}"),
        }
    }

    #[test]
    fn parses_other_timeout_causes_from_2_14_nodes() {
        let not_observed = handler_error(serde_json::json!({
            "name": "TIMEOUT_ERROR",
            "info": { "cause": "NOT_OBSERVED" }
        }));
        assert!(matches!(
            not_observed.handler_error(),
            Some(RpcTransactionError::TimeoutError(Some(
                TimeoutErrorCause::NotObserved
            )))
        ));

        let does_not_track_shard = handler_error(serde_json::json!({
            "name": "TIMEOUT_ERROR",
            "info": { "cause": "DOES_NOT_TRACK_SHARD", "shard_id": 3 }
        }));
        assert!(matches!(
            does_not_track_shard.handler_error(),
            Some(RpcTransactionError::TimeoutError(Some(
                TimeoutErrorCause::DoesNotTrackShard { shard_id }
            ))) if *shard_id == near_primitives::types::ShardId::new(3)
        ));

        let error = handler_error(serde_json::json!({
            "name": "TIMEOUT_ERROR",
            "info": { "cause": "ERROR", "debug_info": "boom" }
        }));
        assert!(matches!(
            error.handler_error(),
            Some(RpcTransactionError::TimeoutError(Some(
                TimeoutErrorCause::Error { debug_info }
            ))) if debug_info == "boom"
        ));
    }
}
