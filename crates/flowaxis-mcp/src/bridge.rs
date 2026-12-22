//! `stdio` bridge: forwards newline-delimited JSON-RPC messages to the open
//! window, or answers them in this process when no window is running.

use crate::http::{service, Service};
use crate::hub::Hub;
use bytes::Bytes;
use http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::Arc;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OnceCell};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

/// Builds the project state used when no window is open.
pub type HeadlessFactory = Box<dyn Fn() -> Arc<Hub> + Send + Sync>;

pub struct Bridge {
    port: u16,
    headless: OnceCell<Service>,
    factory: HeadlessFactory,
    /// Version agreed during initialisation, echoed as a transport header.
    version: Mutex<Option<String>>,
}

impl Bridge {
    pub fn new(port: u16, factory: HeadlessFactory) -> Self {
        Self { port, headless: OnceCell::new(), factory, version: Mutex::new(None) }
    }

    /// Processes messages until the input ends.
    pub async fn run<R, W>(self, input: R, output: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let me = Arc::new(self);
        let output = Arc::new(Mutex::new(output));
        let mut lines = input.lines();
        let mut running = JoinSet::new();
        while let Some(line) = lines.next_line().await? {
            let line = line.trim_start_matches('\u{feff}').trim().to_string();
            if line.is_empty() {
                continue;
            }
            let (me, out) = (me.clone(), output.clone());
            let handshake = line.contains("\"initialize\"");
            let work = async move {
                if let Some(answer) = me.forward(&line).await {
                    let mut o = out.lock().await;
                    let _ = o.write_all(answer.as_bytes()).await;
                    let _ = o.write_all(b"\n").await;
                    let _ = o.flush().await;
                }
            };
            // The handshake is sequential; other requests may overlap.
            if handshake {
                work.await;
            } else {
                running.spawn(work);
            }
            while running.try_join_next().is_some() {}
        }
        while running.join_next().await.is_some() {}
        Ok(())
    }

    async fn forward(&self, line: &str) -> Option<String> {
        let message: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(failure(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        let id = message.get("id").cloned();
        let (status, body) = match self.send(line, &message).await {
            Ok(r) => r,
            Err(e) => return id.map(|i| failure(i, -32603, &e)),
        };
        // Only requests are answered; notifications produce no output.
        let id = id?;
        let text = String::from_utf8_lossy(&body);
        let Some(answer) = extract(&text) else {
            return Some(failure(id, -32603, &format!("unexpected answer from FlowAxis ({status}): {}", text.trim())));
        };
        if let Some(v) = answer.pointer("/result/protocolVersion").and_then(Value::as_str) {
            *self.version.lock().await = Some(v.to_string());
        }
        Some(answer.to_string())
    }

    async fn request(&self, line: &str, message: &Value) -> Result<Request<Full<Bytes>>, String> {
        let mut b = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, format!("127.0.0.1:{}", self.port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        // Newer clients declare the version in every message, older ones only
        // once; the HTTP transport needs it as a header in both cases.
        let declared = message
            .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
            .and_then(Value::as_str)
            .map(str::to_string);
        let modern = declared.is_some();
        if let Some(v) = declared.or(self.version.lock().await.clone()) {
            b = b.header("MCP-Protocol-Version", v);
        }
        if modern {
            if let Some(m) = message.get("method").and_then(Value::as_str) {
                b = b.header("Mcp-Method", m);
            }
            let name = message.pointer("/params/name").or_else(|| message.pointer("/params/uri"));
            if let Some(n) = name.and_then(Value::as_str) {
                b = b.header("Mcp-Name", n);
            }
        }
        b.body(Full::new(Bytes::copy_from_slice(line.as_bytes()))).map_err(|e| e.to_string())
    }

    async fn send(&self, line: &str, message: &Value) -> Result<(StatusCode, Bytes), String> {
        let req = self.request(line, message).await?;
        if let Ok(stream) = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await {
            let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
            tokio::spawn(conn);
            let res = tx.send_request(req).await.map_err(|e| e.to_string())?;
            let status = res.status();
            return Ok((status, res.into_body().collect().await.map_err(|e| e.to_string())?.to_bytes()));
        }
        let local = self.headless.get_or_init(|| async { service((self.factory)(), CancellationToken::new()) }).await;
        // Neither the local service nor its body can fail.
        let Ok(res) = local.clone().oneshot(req).await;
        let status = res.status();
        let Ok(body) = res.into_body().collect().await;
        Ok((status, body.to_bytes()))
    }
}

/// Reads the JSON-RPC response of a plain JSON body or of an event stream.
fn extract(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return v.get("jsonrpc").is_some().then_some(v);
    }
    text.lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
        .rfind(|v| v.get("result").is_some() || v.get("error").is_some())
}

fn failure(id: Value, code: i32, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}
