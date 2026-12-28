//! Lower-level API for interfacing with the NEAR Protocol via JSONRPC.
//!
//! ## Layout
//!
//! Each one the valid *public* JSON RPC methods are pre-defined in specialized modules within the `methods` module.
//!
//! Inside every method module (e.g [`methods::query`]) there's;
//!   - a `Request` type (e.g [`methods::query::RpcQueryRequest`])
//!   - a `Response` type (e.g [`methods::query::RpcQueryResponse`])
//!   - and an `Error` type (e.g [`methods::query::RpcQueryError`])
//!
//! Calling a constructed request on a client returns with the response and error types for that method.
//!
//! ## Examples
//!
//! 1. Request server status from testnet RPC
//!
//!    ```no_run
//!    # #![allow(deprecated)]
//!    use near_jsonrpc_client::{methods, JsonRpcClient};
//!
//!    # #[tokio::main]
//!    # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!    let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
//!
//!    let request = methods::status::RpcStatusRequest; // no params
//!
//!    // call a method on the server via the connected client
//!    let server_status = client.call(request).await?;
//!
//!    println!("{:?}", server_status);
//!    # Ok(())
//!    # }
//!    ```
//!
//! 2. Query transaction status from mainnet RPC
//!
//!    ```no_run
//!    use near_jsonrpc_client::{methods, JsonRpcClient};
//!    use near_jsonrpc_primitives::types::transactions::TransactionInfo;
//!    use near_primitives::views::TxExecutionStatus;
//!
//!    # #[tokio::main]
//!    # async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
//!    let client = JsonRpcClient::connect("https://archival-rpc.mainnet.fastnear.com");
//!
//!    let tx_status_request = methods::tx::RpcTransactionStatusRequest {
//!        transaction_info: TransactionInfo::TransactionId {
//!            tx_hash: "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8U".parse()?,
//!            sender_account_id: "miraclx.near".parse()?,
//!        },
//!        wait_until: TxExecutionStatus::Executed,
//!    };
//!
//!    let tx_status = client.call(tx_status_request).await?;
//!
//!    println!("{:?}", tx_status);
//!    # Ok(())
//!    # }
//!    ```
use std::{fmt, sync::Arc};

use lazy_static::lazy_static;

pub mod auth;
pub mod errors;
pub mod header;
pub mod methods;

use errors::*;

pub const NEAR_MAINNET_RPC_URL: &str = "https://rpc.mainnet.near.org";
pub const NEAR_TESTNET_RPC_URL: &str = "https://rpc.testnet.near.org";
pub const NEAR_MAINNET_ARCHIVAL_RPC_URL: &str = "https://archival-rpc.mainnet.near.org";
pub const NEAR_TESTNET_ARCHIVAL_RPC_URL: &str = "https://archival-rpc.testnet.near.org";

lazy_static! {
    static ref DEFAULT_CONNECTOR: JsonRpcClientConnector = JsonRpcClient::new_client();
}

/// NEAR JSON RPC client connector.
#[derive(Clone)]
pub struct JsonRpcClientConnector {
    client: reqwest::Client,
}

impl JsonRpcClientConnector {
    /// Return a JsonRpcClient that connects to the specified server.
    pub fn connect<U: AsUrl>(&self, server_addr: U) -> JsonRpcClient {
        log::debug!("returned a new JSONRPC client handle");

        JsonRpcClient {
            inner: Arc::new(JsonRpcInnerClient {
                server_addr: server_addr.to_string(),
                client: self.client.clone(),
            }),
            headers: reqwest::header::HeaderMap::new(),
        }
    }
}

struct JsonRpcInnerClient {
    server_addr: String,
    client: reqwest::Client,
}

#[derive(Clone)]
/// A NEAR JSON RPC Client.
///
/// This is the main struct that you will use to interact with the NEAR JSON RPC API.
///
/// ## Example
///
///```
/// use near_jsonrpc_client::{methods, JsonRpcClient};
/// use near_primitives::types::{BlockReference, Finality};
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
///
/// let request = methods::block::RpcBlockRequest {
///     block_reference: BlockReference::Finality(Finality::Final),
/// };
///
/// let server_status = client.call(request).await?;
///
/// println!("{:?}", server_status);
/// # Ok(())
/// # }
/// ```
pub struct JsonRpcClient {
    inner: Arc<JsonRpcInnerClient>,
    headers: reqwest::header::HeaderMap,
}

pub type MethodCallResult<T, E> = Result<T, JsonRpcError<E>>;

/// The error a node sent along with a non-200 status, if the client can decode it.
///
/// nearcore puts the JSON-RPC error in the body of its 400, 408, 422 and 500 responses.
/// `None` means the status is all there is to report.
async fn node_error<E: methods::RpcHandlerError>(
    response: reqwest::Response,
) -> Option<JsonRpcError<E>> {
    use near_jsonrpc_primitives::message::{self, Message};
    use reqwest::StatusCode;

    if !matches!(
        response.status(),
        StatusCode::BAD_REQUEST
            | StatusCode::REQUEST_TIMEOUT
            | StatusCode::UNPROCESSABLE_ENTITY
            | StatusCode::INTERNAL_SERVER_ERROR
    ) {
        return None;
    }
    let payload = response.bytes().await.ok()?;
    let Ok(Message::Response(response)) = message::from_slice(&payload) else {
        return None;
    };
    let error = response.result.err()?;
    // Without `name` and `cause` the body says no more than the status does.
    error.error_struct.as_ref()?;
    match JsonRpcError::from(error) {
        error @ JsonRpcError::ServerError(_) => Some(error),
        JsonRpcError::TransportError(_) => None,
    }
}

impl JsonRpcClient {
    /// Connect to a JSON RPC server using the default connector.
    ///
    /// It's virtually the same as calling `new_client().connect(server_addr)`.
    /// Only, this method optimally reuses the same connector across invocations.
    ///
    /// ## Example
    ///
    /// ```
    /// use near_jsonrpc_client::JsonRpcClient;
    ///
    /// let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
    /// ```
    pub fn connect<U: AsUrl>(server_addr: U) -> JsonRpcClient {
        DEFAULT_CONNECTOR.connect(server_addr)
    }

    /// Get the server address the client connects to.
    ///
    /// It basically returns the server address passed to `connect()`.
    ///
    /// ## Example
    ///
    /// ```
    /// # use near_jsonrpc_client::JsonRpcClient;
    /// let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
    ///
    /// assert_eq!(client.server_addr(), "https://rpc.testnet.near.org");
    /// ```
    pub fn server_addr(&self) -> &str {
        &self.inner.server_addr
    }

    /// RPC method executor for the client.
    ///
    /// ## Example
    ///
    /// ```
    /// use near_jsonrpc_client::{methods, JsonRpcClient};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
    ///
    /// let request = methods::status::RpcStatusRequest;
    /// let response = client.call(request).await?;
    ///
    /// assert!(matches!(
    ///     response,
    ///     methods::status::RpcStatusResponse { .. }
    /// ));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn call<M>(&self, method: M) -> MethodCallResult<M::Response, M::Error>
    where
        M: methods::RpcMethod,
    {
        let request_payload = methods::to_json(&method).map_err(|err| {
            JsonRpcError::TransportError(RpcTransportError::SendError(
                JsonRpcTransportSendError::PayloadSerializeError(err),
            ))
        })?;

        log::debug!("request payload: {:#}", request_payload);
        log::debug!("request headers: {:#?}", self.headers());

        let request_payload = serde_json::to_vec(&request_payload).map_err(|err| {
            JsonRpcError::TransportError(RpcTransportError::SendError(
                JsonRpcTransportSendError::PayloadSerializeError(err.into()),
            ))
        })?;

        let request = self
            .inner
            .client
            .post(&self.inner.server_addr)
            .headers(self.headers.clone())
            .body(request_payload);

        let response = request.send().await.map_err(|err| {
            JsonRpcError::TransportError(RpcTransportError::SendError(
                JsonRpcTransportSendError::PayloadSendError(err),
            ))
        })?;
        log::debug!("response headers: {:#?}", response.headers());
        match response.status() {
            reqwest::StatusCode::OK => {}
            non_ok_status => {
                if let Some(err) = node_error(response).await {
                    return Err(err);
                }
                return Err(JsonRpcError::ServerError(match non_ok_status {
                    reqwest::StatusCode::UNAUTHORIZED => JsonRpcServerError::ResponseStatusError(
                        JsonRpcServerResponseStatusError::Unauthorized,
                    ),
                    reqwest::StatusCode::TOO_MANY_REQUESTS => {
                        JsonRpcServerError::ResponseStatusError(
                            JsonRpcServerResponseStatusError::TooManyRequests,
                        )
                    }
                    reqwest::StatusCode::BAD_REQUEST => JsonRpcServerError::ResponseStatusError(
                        JsonRpcServerResponseStatusError::BadRequest,
                    ),
                    reqwest::StatusCode::INTERNAL_SERVER_ERROR => {
                        JsonRpcServerError::InternalError {
                            info: Some(String::from("Internal server error")),
                        }
                    }
                    reqwest::StatusCode::SERVICE_UNAVAILABLE => {
                        JsonRpcServerError::ResponseStatusError(
                            JsonRpcServerResponseStatusError::ServiceUnavailable,
                        )
                    }
                    reqwest::StatusCode::REQUEST_TIMEOUT => {
                        JsonRpcServerError::ResponseStatusError(
                            JsonRpcServerResponseStatusError::TimeoutError,
                        )
                    }
                    unexpected => JsonRpcServerError::ResponseStatusError(
                        JsonRpcServerResponseStatusError::Unexpected { status: unexpected },
                    ),
                }));
            }
        }
        let response_payload = response.bytes().await.map_err(|err| {
            JsonRpcError::TransportError(RpcTransportError::RecvError(
                JsonRpcTransportRecvError::PayloadRecvError(err),
            ))
        })?;
        let response_payload = serde_json::from_slice::<serde_json::Value>(&response_payload);

        if let Ok(ref response_payload) = response_payload {
            log::debug!("response payload: {:#}", response_payload);
        }

        let response_message = near_jsonrpc_primitives::message::decoded_to_parsed(
            response_payload.and_then(serde_json::from_value),
        )
        .map_err(|err| {
            JsonRpcError::TransportError(RpcTransportError::RecvError(
                JsonRpcTransportRecvError::PayloadParseError(err),
            ))
        })?;

        if let near_jsonrpc_primitives::message::Message::Response(response) = response_message {
            return M::parse_handler_response(response.result?)
                .map_err(|err| {
                    JsonRpcError::TransportError(RpcTransportError::RecvError(
                        JsonRpcTransportRecvError::ResponseParseError(
                            JsonRpcTransportHandlerResponseError::ResultParseError(err),
                        ),
                    ))
                })?
                .map_err(|err| JsonRpcError::ServerError(JsonRpcServerError::HandlerError(err)));
        }
        Err(JsonRpcError::TransportError(RpcTransportError::RecvError(
            JsonRpcTransportRecvError::UnexpectedServerResponse(Box::new(response_message)),
        )))
    }

    /// Add a header to this request.
    ///
    /// Depending on the header specified, this method either returns back
    /// the client, or a result containing the client.
    ///
    /// ### Example
    ///
    /// ```
    /// use near_jsonrpc_client::JsonRpcClient;
    ///
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = JsonRpcClient::connect("https://rpc.testnet.near.org");
    /// let client = client.header(("user-agent", "someclient/0.1.0"))?; // <- returns a result
    ///
    /// use near_jsonrpc_client::auth;
    ///
    /// let client = client.header(
    ///     auth::ApiKey::new("cadc4c83-5566-4c94-aa36-773605150f44")?, // <- error handling here
    /// ); // <- returns the client
    /// # Ok(())
    /// # }
    /// ```
    pub fn header<H, D>(self, entry: H) -> D::Output
    where
        H: header::HeaderEntry<D>,
        D: header::HeaderEntryDiscriminant<H>,
    {
        D::apply(self, entry)
    }

    /// Get a shared reference to the headers.
    pub fn headers(&self) -> &reqwest::header::HeaderMap {
        &self.headers
    }

    /// Get an exclusive reference to the headers.
    pub fn headers_mut(&mut self) -> &mut reqwest::header::HeaderMap {
        &mut self.headers
    }

    /// Manually create a new client connector.
    ///
    /// It's recommended to use the [`connect`](JsonRpcClient::connect) method instead as that method optimally
    /// reuses the default connector across invocations.
    ///
    /// However, if for some reason you still need to manually create a new connector, you can do so.
    /// Just remember to properly **reuse** it as much as possible.
    ///
    /// ## Example
    ///
    /// ```
    /// # use near_jsonrpc_client::JsonRpcClient;
    /// let client_connector = JsonRpcClient::new_client();
    ///
    /// let mainnet_client = client_connector.connect("https://rpc.mainnet.near.org");
    /// let testnet_client = client_connector.connect("https://rpc.testnet.near.org");
    /// ```
    pub fn new_client() -> JsonRpcClientConnector {
        let mut headers = reqwest::header::HeaderMap::with_capacity(2);
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );

        log::debug!("initialized a new JSONRPC client connector");
        JsonRpcClientConnector {
            client: reqwest::Client::builder()
                .default_headers(headers)
                .build()
                .unwrap(),
        }
    }

    /// Create a new client constructor using a custom web client.
    ///
    /// This is useful if you want to customize the `reqwest::Client` instance used by the JsonRpcClient.
    ///
    /// ## Example
    ///
    /// ```
    /// use near_jsonrpc_client::JsonRpcClient;
    ///
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let web_client = reqwest::Client::builder()
    ///     .proxy(reqwest::Proxy::all("https://192.168.1.1:4825")?)
    ///     .build()?;
    ///
    /// let testnet_client = JsonRpcClient::with(web_client).connect("https://rpc.testnet.near.org");
    /// # Ok(())
    /// # }
    /// ```
    pub fn with(client: reqwest::Client) -> JsonRpcClientConnector {
        JsonRpcClientConnector { client }
    }
}

impl fmt::Debug for JsonRpcClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("JsonRpcClient");
        builder.field("server_addr", &self.inner.server_addr);
        builder.field("headers", &self.headers);
        builder.field("client", &self.inner.client);
        builder.finish()
    }
}

mod private {
    pub trait Sealed: ToString {}
}

pub trait AsUrl: private::Sealed {}

impl private::Sealed for String {}

impl AsUrl for String {}

impl private::Sealed for &String {}

impl AsUrl for &String {}

impl private::Sealed for &str {}

impl AsUrl for &str {}

impl private::Sealed for reqwest::Url {}

impl AsUrl for reqwest::Url {}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};

    use crate::errors::{
        JsonRpcError, JsonRpcServerError, JsonRpcServerResponseStatusError as StatusError,
    };
    use crate::{JsonRpcClient, methods};

    /// The error `call` returns when a local server answers with `status` and `body`.
    async fn error_for<M: methods::RpcMethod>(
        status: u16,
        body: impl ToString,
        method: M,
    ) -> JsonRpcError<M::Error> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let body = body.to_string();
        std::thread::spawn(move || {
            let mut request = BufReader::new(listener.accept().unwrap().0);
            let (mut line, mut length) = (String::new(), 0);
            while line != "\r\n" {
                line.clear();
                request.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            request.read_exact(&mut vec![0; length]).unwrap();
            write!(
                request.get_mut(),
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            )
            .unwrap();
        });
        match JsonRpcClient::connect(address).call(method).await {
            Err(error) => error,
            Ok(_) => panic!("status {status} must be an error"),
        }
    }

    /// The body nearcore sends for a failed request.
    fn error_body(name: &str, cause: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": "1",
            "error": { "name": name, "cause": cause, "code": -32000, "message": "Server error" },
        })
    }

    fn tx_request() -> methods::tx::RpcTransactionStatusRequest {
        methods::tx::RpcTransactionStatusRequest {
            transaction_info: methods::tx::TransactionInfo::TransactionId {
                tx_hash: Default::default(),
                sender_account_id: "sender.near".parse().unwrap(),
            },
            wait_until: Default::default(),
        }
    }

    #[tokio::test]
    async fn timeout_status_keeps_handler_error() {
        let cause =
            serde_json::json!({ "name": "TIMEOUT_ERROR", "info": { "cause": "NOT_OBSERVED" } });

        let error = error_for(408, error_body("HANDLER_ERROR", cause), tx_request()).await;

        assert!(
            matches!(
                error.handler_error(),
                Some(methods::tx::RpcTransactionError::TimeoutError(Some(
                    methods::tx_status::TimeoutErrorCause::NotObserved
                )))
            ),
            "unexpected: {error:?}"
        );
    }

    #[tokio::test]
    async fn unprocessable_status_keeps_handler_error() {
        let cause = serde_json::json!({ "name": "UNKNOWN_BLOCK", "info": {} });
        let request = methods::block::RpcBlockRequest {
            block_reference: near_primitives::types::BlockId::Height(1).into(),
        };

        let error = error_for(422, error_body("HANDLER_ERROR", cause), request).await;

        assert!(
            matches!(
                error.handler_error(),
                Some(methods::block::RpcBlockError::UnknownBlock { .. })
            ),
            "unexpected: {error:?}"
        );
    }

    #[tokio::test]
    async fn bad_request_status_keeps_validation_error() {
        let cause =
            serde_json::json!({ "name": "PARSE_ERROR", "info": { "error_message": "bad args" } });

        let body = error_body("REQUEST_VALIDATION_ERROR", cause);
        let error = error_for(400, body, tx_request()).await;

        assert!(
            matches!(
                error,
                JsonRpcError::ServerError(JsonRpcServerError::RequestValidationError(_))
            ),
            "unexpected: {error:?}"
        );
    }

    #[tokio::test]
    async fn internal_error_status_keeps_node_message() {
        let cause =
            serde_json::json!({ "name": "INTERNAL_ERROR", "info": { "error_message": "boom" } });

        let error = error_for(500, error_body("INTERNAL_ERROR", cause), tx_request()).await;

        assert!(
            matches!(
                &error,
                JsonRpcError::ServerError(JsonRpcServerError::InternalError { info: Some(info) })
                if info == "boom"
            ),
            "unexpected: {error:?}"
        );
    }

    #[tokio::test]
    async fn status_is_reported_without_a_usable_node_error() {
        let timeout = serde_json::json!({ "name": "TIMEOUT_ERROR" });
        let unknown = serde_json::json!({ "name": "NO_SUCH_ERROR" });
        let nameless = r#"{"jsonrpc":"2.0","id":"1","error":{"code":-32000,"message":"x"}}"#;

        for (status, body) in [
            (408, "<html>gateway timeout</html>".to_string()),
            (408, error_body("HANDLER_ERROR", unknown).to_string()),
            (429, error_body("HANDLER_ERROR", timeout).to_string()),
            (500, nameless.to_string()),
        ] {
            let error = error_for(status, &body, tx_request()).await;

            let JsonRpcError::ServerError(server_error) = &error else {
                panic!("status {status}, body {body}: {error:?}");
            };
            assert!(
                matches!(
                    (status, server_error),
                    (
                        408,
                        JsonRpcServerError::ResponseStatusError(StatusError::TimeoutError)
                    ) | (
                        429,
                        JsonRpcServerError::ResponseStatusError(StatusError::TooManyRequests)
                    ) | (500, JsonRpcServerError::InternalError { .. })
                ),
                "status {status}, body {body}: {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn chk_status_testnet() {
        let client = JsonRpcClient::connect("https://rpc.testnet.near.org");

        let status = client.call(methods::status::RpcStatusRequest).await;

        assert!(
            matches!(status, Ok(methods::status::RpcStatusResponse { .. })),
            "expected an Ok(RpcStatusResponse), found [{:?}]",
            status
        );
    }

    #[tokio::test]
    #[cfg(feature = "any")]
    async fn any_typed_ok() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = JsonRpcClient::connect("https://archival-rpc.mainnet.fastnear.com");

        let tx_status = client
            .call(methods::any::<methods::tx::RpcTransactionStatusRequest>(
                "tx",
                serde_json::json!([
                    "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8U",
                    "miraclx.near",
                ]),
            ))
            .await;

        assert!(
            matches!(
                tx_status,
                Ok(methods::tx::RpcTransactionResponse { ref final_execution_outcome, .. })
                if final_execution_outcome.clone().unwrap().into_outcome().transaction.as_signed().is_some_and(|tx| tx.signer_id == "miraclx.near")
                && final_execution_outcome.clone().unwrap().into_outcome().transaction.id() == "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8U".parse()?
            ),
            "expected an Ok(RpcTransactionStatusResponse) with matching signer_id + hash, found [{:?}]",
            tx_status
        );

        Ok(())
    }

    #[tokio::test]
    #[cfg(feature = "any")]
    async fn any_typed_err() -> Result<(), Box<dyn std::error::Error>> {
        let client = JsonRpcClient::connect("https://archival-rpc.mainnet.fastnear.com");

        let tx_error = client
            .call(methods::any::<methods::tx::RpcTransactionStatusRequest>(
                "tx",
                serde_json::json!({
                    "tx_hash": "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8D",
                    "sender_account_id": "youser.near",
                    "wait_until": "NONE",
                }),
            ))
            .await
            .expect_err("request must not succeed");

        assert!(
            matches!(
                tx_error.handler_error(),
                Some(methods::tx::RpcTransactionError::UnknownTransaction {
                    requested_transaction_hash
                })
                if requested_transaction_hash.to_string() == "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8D"
            ),
            "expected an Ok(RpcTransactionError::UnknownTransaction) with matching hash, found [{:?}]",
            tx_error
        );

        Ok(())
    }

    #[tokio::test]
    #[cfg(feature = "any")]
    async fn any_untyped_ok() {
        let client = JsonRpcClient::connect("https://archival-rpc.mainnet.fastnear.com");

        let status = client
            .call(
                methods::any::<Result<serde_json::Value, serde_json::Value>>(
                    "tx",
                    serde_json::json!([
                        "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8U",
                        "miraclx.near",
                    ]),
                ),
            )
            .await
            .expect("request must not fail");

        assert_eq!(
            status["transaction"]["signer_id"], "miraclx.near",
            "expected a tx_status with matching signer_id, [{:#}]",
            status
        );
        assert_eq!(
            status["transaction"]["hash"], "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8U",
            "expected a tx_status with matching hash, [{:#}]",
            status
        );
    }

    #[tokio::test]
    #[cfg(feature = "any")]
    async fn any_untyped_err() {
        let client = JsonRpcClient::connect("https://archival-rpc.mainnet.fastnear.com");

        let tx_error = client
            .call(
                methods::any::<Result<serde_json::Value, serde_json::Value>>(
                    "tx",
                    serde_json::json!({
                        "tx_hash": "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8D",
                        "sender_account_id": "youser.near",
                        "wait_until": "NONE",
                    }),
                ),
            )
            .await
            .expect_err("request must not succeed");
        let tx_error = tx_error
            .handler_error()
            .expect("expected a handler error from query request");

        assert_eq!(
            tx_error["info"]["requested_transaction_hash"],
            "9FtHUFBQsZ2MG77K3x3MJ9wjX3UT8zE1TczCrhZEcG8D",
            "expected an error with matching hash, [{:#}]",
            tx_error
        );
        assert_eq!(
            tx_error["name"], "UNKNOWN_TRANSACTION",
            "expected an UnknownTransaction, [{:#}]",
            tx_error
        );
    }
}
