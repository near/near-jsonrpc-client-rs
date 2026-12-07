use near_jsonrpc_client::errors::{
    JsonRpcError, JsonRpcServerError, JsonRpcServerResponseStatusError as StatusError,
};
use near_jsonrpc_client::{JsonRpcClient, methods::status::RpcStatusRequest};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn server(status: u16, headers: &str, body: &[u8], content_length: usize) -> JsonRpcClient {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {content_length}\r\n{headers}\r\n"
    );
    let body = body.to_vec();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = BufReader::new(&stream);
        let mut length = 0;
        for line in request.by_ref().lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        request.read_exact(&mut vec![0; length]).unwrap();
        stream.write_all(response.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
    });
    JsonRpcClient::connect(format!("http://{addr}"))
}

#[tokio::test]
async fn rate_limit_preserves_retry_after_and_original_error() {
    let failure = server(429, "Retry-After: 30\r\n", b"slow down", 9)
        .call_with_http_details(RpcStatusRequest)
        .await
        .unwrap_err();
    assert!(matches!(
        failure.error,
        JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(
            StatusError::TooManyRequests
        ))
    ));
    let response = failure.response.unwrap();
    assert_eq!(response.status, 429);
    assert_eq!(response.headers["retry-after"], "30");
    assert_eq!(response.body, b"slow down");
    assert!(!response.truncated);
    assert!(response.body_error.is_none());
}

#[tokio::test]
async fn gateway_error_preserves_raw_bytes_and_request_id() {
    let body = b"<html>gateway error</html>\xff";
    let failure = server(502, "X-Request-Id: abc\r\n", body, body.len())
        .call_with_http_details(RpcStatusRequest)
        .await
        .unwrap_err();
    let response = failure.response.unwrap();
    assert_eq!(response.status, 502);
    assert_eq!(response.headers["x-request-id"], "abc");
    assert_eq!(response.body, body);
    let debug = format!("{response:?}");
    assert!(!debug.contains("gateway error"));
    assert!(!debug.contains("abc"));
}

#[tokio::test]
async fn empty_errors_keep_their_classification() {
    for status in [401, 503, 599] {
        let failure = server(status, "", b"", 0)
            .call_with_http_details(RpcStatusRequest)
            .await
            .unwrap_err();
        let JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(error)) =
            failure.error
        else {
            panic!("expected a status error");
        };
        match (status, error) {
            (401, StatusError::Unauthorized) | (503, StatusError::ServiceUnavailable) => {}
            (599, StatusError::Unexpected { status }) => assert_eq!(status, 599),
            other => panic!("unexpected classification: {other:?}"),
        }
        let response = failure.response.unwrap();
        assert_eq!(response.status.as_u16(), status);
        assert!(response.body.is_empty());
        assert!(!response.truncated);
        assert!(response.body_error.is_none());
    }
}

#[tokio::test]
async fn only_bodies_over_the_limit_are_truncated() {
    let limit = 64 * 1024;
    for length in [limit, limit + 1] {
        let failure = server(500, "", &vec![42; length], length)
            .call_with_http_details(RpcStatusRequest)
            .await
            .unwrap_err();
        assert!(matches!(
            failure.error,
            JsonRpcError::ServerError(JsonRpcServerError::InternalError { .. })
        ));
        let response = failure.response.unwrap();
        assert_eq!(response.body, vec![42; limit]);
        assert_eq!(response.truncated, length > limit);
        assert!(response.body_error.is_none());
    }
}

#[tokio::test]
async fn interrupted_body_preserves_status_headers_and_received_bytes() {
    let failure = server(503, "Retry-After: 5\r\n", b"partial", 100)
        .call_with_http_details(RpcStatusRequest)
        .await
        .unwrap_err();
    let response = failure.response.unwrap();
    assert_eq!(response.status, 503);
    assert_eq!(response.headers["retry-after"], "5");
    assert_eq!(response.body, b"partial");
    assert!(response.body_error.is_some());
    assert!(!response.truncated);
}

#[tokio::test]
async fn ordinary_call_keeps_the_original_status_error_even_with_a_broken_body() {
    let error = server(429, "", b"", 100)
        .call(RpcStatusRequest)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(
            StatusError::TooManyRequests
        ))
    ));
}

#[tokio::test]
async fn rpc_error_on_http_success_has_no_http_error_details() {
    let body = br#"{"jsonrpc":"2.0","id":"test","error":{"code":-32000,"message":"rpc error"}}"#;
    let failure = server(200, "", body, body.len())
        .call_with_http_details(RpcStatusRequest)
        .await
        .unwrap_err();
    assert!(matches!(failure.error, JsonRpcError::ServerError(_)));
    assert!(failure.response.is_none());
}

#[tokio::test]
async fn successful_rpc_response_is_decoded_normally() {
    let body = br#"{"jsonrpc":"2.0","id":"test","result":null}"#;
    server(200, "", body, body.len())
        .call_with_http_details(near_jsonrpc_client::methods::health::RpcHealthRequest)
        .await
        .unwrap();
}
