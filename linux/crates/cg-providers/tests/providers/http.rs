//! The real HTTP client against a server on this computer.

use cg_providers::api::{Http, Request, Transport};
use serde_json::json;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Answers one connection with `response` and returns the address and what was received.
async fn serve(response: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/path", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await.unwrap();
        let mut received = vec![0; 4096];
        let length = connection.read(&mut received).await.unwrap();
        connection.write_all(response.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&received[..length]).into_owned()
    });
    (url, served)
}

#[tokio::test]
async fn a_question_is_posted_as_json() {
    let busy = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy";
    let (url, served) = serve(busy).await;
    let request = Request { url, headers: vec![("x-api-key", "k".into())], body: Some(json!({"a": 1})) };
    let response = Http::new().unwrap().send(request).await.unwrap();
    assert_eq!((response.status, response.body.as_slice()), (429, b"busy".as_slice()));
    assert_eq!(response.retry_after, Some(Duration::from_secs(30)));
    let received = served.await.unwrap().to_lowercase();
    for part in ["post /path", "x-api-key: k", "content-type: application/json", "user-agent: skyplane/", "{\"a\":1}"] {
        assert!(received.contains(part), "{part} is missing from {received}");
    }
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let elsewhere =
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (url, _served) = serve(elsewhere).await;
    let response = Http::new().unwrap().send(Request { url, headers: Vec::new(), body: None }).await.unwrap();
    assert_eq!(response.status, 307);
}

#[tokio::test]
async fn no_connection_is_an_error() {
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let request = Request { url: format!("http://{unused}/"), headers: Vec::new(), body: None };
    assert!(Http::new().unwrap().send(request).await.is_err());
}
