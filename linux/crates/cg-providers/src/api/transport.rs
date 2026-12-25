//! The one HTTP call the services need, and the client that makes it.

use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    /// Sent as JSON with POST. Without one the request is a GET.
    pub body: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// How long the service wants to be left alone.
    pub retry_after: Option<Duration>,
}

/// No answer arrived.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("no connection")]
pub struct Unreachable;

#[async_trait]
pub trait Transport: Send + Sync {
    async fn send(&self, request: Request) -> Result<Response, Unreachable>;
}

/// HTTP over the network. It keeps no cookies and follows no redirects: a redirect could carry an
/// API key to another host.
pub struct Http(reqwest::Client);

impl Http {
    pub fn new() -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .user_agent(format!("Skyplane/{} ({})", crate::VERSION, cg_core::system::NAME))
            .build()?;
        Ok(Self(client))
    }
}

#[async_trait]
impl Transport for Http {
    async fn send(&self, request: Request) -> Result<Response, Unreachable> {
        let mut call = match &request.body {
            Some(body) => self.0.post(&request.url).header("Content-Type", "application/json").body(body.to_string()),
            None => self.0.get(&request.url),
        };
        call = call.header("Accept", "application/json");
        for (name, value) in request.headers {
            call = call.header(name, value);
        }
        let response = call.send().await.map_err(|_| Unreachable)?;
        let status = response.status().as_u16();
        let seconds = response.headers().get("Retry-After").and_then(|value| value.to_str().ok()?.trim().parse().ok());
        let retry_after = seconds.map(Duration::from_secs);
        let body = response.bytes().await.map_err(|_| Unreachable)?.to_vec();
        Ok(Response { status, body, retry_after })
    }
}
