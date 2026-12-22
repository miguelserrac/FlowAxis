//! Streamable HTTP endpoint bound to the loopback interface.

use crate::hub::Hub;
use crate::server::FlowServer;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub type Service = StreamableHttpService<FlowServer, NeverSessionManager>;

/// Stateless service: every request is answered with a single JSON document.
/// Requests with a foreign `Host`, or sent by a web page, are rejected.
pub fn service(hub: Arc<Hub>, stop: CancellationToken) -> Service {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(stop)
        .enforce_origin_validation();
    StreamableHttpService::new(move || Ok(FlowServer::new(hub.clone())), Arc::new(NeverSessionManager::default()), config)
}

/// Running endpoint; it stops when dropped.
pub struct Endpoint {
    pub address: SocketAddr,
    stop: CancellationToken,
}

impl Endpoint {
    /// Binds `127.0.0.1:port` and serves `/mcp`. Port 0 picks a free one.
    pub async fn start(hub: Arc<Hub>, port: u16) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let address = listener.local_addr()?;
        let stop = CancellationToken::new();
        let app = axum::Router::new().route_service("/mcp", service(hub, stop.clone()));
        let done = stop.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).with_graceful_shutdown(done.cancelled_owned()).await;
        });
        Ok(Self { address, stop })
    }
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
