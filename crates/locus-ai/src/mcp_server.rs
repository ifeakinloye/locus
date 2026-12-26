//! Loopback HTTP Streamable MCP server exposing Locus's screening tools to Claude and Codex.
//! Salvaged and simplified from the earlier Locus prototype's `locus-mcp`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};

use anyhow::Context;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::{ALLOW, AUTHORIZATION};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::AbortHandle;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::tools::ScreeningToolSession;

const DEFAULT_MCP_PROTOCOL_VERSION: &str = "2025-03-26";
const MCP_SESSION_ID_HEADER: HeaderName = HeaderName::from_static("mcp-session-id");
const SERVER_NAME: &str = "locus";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_MCP_SESSIONS: usize = 64;

#[derive(Default)]
struct SessionRegistry {
    active: HashMap<String, String>,
    order: VecDeque<String>,
}

impl SessionRegistry {
    fn insert(&mut self, session_id: String, owner_token: String) {
        if self.active.contains_key(&session_id) {
            return;
        }
        while self.active.len() >= MAX_MCP_SESSIONS {
            if let Some(oldest) = self.order.pop_front() {
                self.active.remove(&oldest);
            } else {
                break;
            }
        }
        self.active.insert(session_id.clone(), owner_token);
        self.order.push_back(session_id);
    }

    fn is_owned_by(&self, session_id: &str, token: &str) -> bool {
        self.active
            .get(session_id)
            .is_some_and(|owner| constant_time_eq(owner.as_bytes(), token.as_bytes()))
    }

    fn remove_if_owned(&mut self, session_id: &str, token: &str) {
        if self.is_owned_by(session_id, token) {
            self.active.remove(session_id);
            self.order.retain(|id| id != session_id);
        }
    }
}

pub struct LocusMcpServer {
    tool_session: Arc<ScreeningToolSession>,
    bearer_token: String,
    sessions: RwLock<SessionRegistry>,
}

impl LocusMcpServer {
    pub fn new(tool_session: Arc<ScreeningToolSession>) -> Self {
        Self {
            tool_session,
            bearer_token: format!("locus-{}", Uuid::new_v4()),
            sessions: RwLock::new(SessionRegistry::default()),
        }
    }

    pub async fn start(self: Arc<Self>) -> anyhow::Result<RunningMcpServer> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("failed to bind Locus MCP server on 127.0.0.1:0")?;
        let local_addr = listener.local_addr()?;
        let url = format!("http://127.0.0.1:{}/mcp", local_addr.port());
        let bearer_token = self.bearer_token.clone();

        let router = Router::new()
            .route("/health", get(health_handler))
            .route(
                "/mcp",
                post(mcp_handler)
                    .get(mcp_get_handler)
                    .delete(mcp_delete_handler),
            )
            .with_state(Arc::clone(&self));

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let join_handle = tokio::spawn(async move {
            let res = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
            if let Err(err) = res {
                warn!("Locus MCP server exited with error: {err}");
            }
        });

        Ok(RunningMcpServer {
            url,
            bearer_token,
            server: self,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            abort_handle: join_handle.abort_handle(),
        })
    }
}

pub struct RunningMcpServer {
    pub url: String,
    pub bearer_token: String,
    pub server: Arc<LocusMcpServer>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    abort_handle: AbortHandle,
}

impl RunningMcpServer {
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.shutdown_tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(());
                return;
            }
        }
        self.abort_handle.abort();
    }
}

impl Drop for RunningMcpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn deserialize_explicit_id<'de, D>(deserializer: D) -> Result<Option<Option<Value>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<Value>::deserialize(deserializer)?))
}

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: Option<String>,
    #[serde(default, deserialize_with = "deserialize_explicit_id")]
    id: Option<Option<Value>>,
    method: String,
    params: Option<Value>,
}

async fn health_handler() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn mcp_get_handler() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(ALLOW, "POST, DELETE")]).into_response()
}

async fn mcp_delete_handler(
    State(server): State<Arc<LocusMcpServer>>,
    headers: HeaderMap,
) -> Response {
    if !authenticate(&server, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    if let Some(sid) = headers
        .get(&MCP_SESSION_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(mut guard) = server.sessions.write() {
            guard.remove_if_owned(sid, &server.bearer_token);
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn mcp_handler(
    State(server): State<Arc<LocusMcpServer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authenticate(&server, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }

    let request: JsonRpcRequest = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("Parse error: {err}"),
                )),
            )
                .into_response();
        }
    };

    let session_headers = match resolve_session_headers(&server, &headers, &request.method) {
        Ok(h) => h,
        Err(()) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Session not found; re-initialize" })),
            )
                .into_response();
        }
    };

    if let Some(ref version) = request.jsonrpc {
        if version != "2.0" {
            let err_id = request.id.flatten().unwrap_or(Value::Null);
            return (
                StatusCode::OK,
                session_headers,
                Json(jsonrpc_error(
                    err_id,
                    -32600,
                    format!("Invalid JSON-RPC version: {version}"),
                )),
            )
                .into_response();
        }
    }

    debug!(method = %request.method, "Locus MCP request");

    let id = match request.id {
        None => return (StatusCode::ACCEPTED, session_headers).into_response(),
        Some(None) => {
            return (
                StatusCode::OK,
                session_headers,
                Json(jsonrpc_error(
                    Value::Null,
                    -32600,
                    "Invalid Request: 'id' must not be null".into(),
                )),
            )
                .into_response();
        }
        Some(Some(id)) => id,
    };

    match request.method.as_str() {
        "initialize" => {
            let version = match request
                .params
                .as_ref()
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
            {
                Some("2024-11-05") => "2024-11-05",
                Some("2025-03-26") => "2025-03-26",
                _ => DEFAULT_MCP_PROTOCOL_VERSION,
            };
            let result = json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION }
            });
            (StatusCode::OK, session_headers, Json(jsonrpc_ok(id, result))).into_response()
        }
        "notifications/initialized" | "ping" => {
            (StatusCode::OK, session_headers, Json(jsonrpc_ok(id, json!({})))).into_response()
        }
        "tools/list" => {
            let result = json!({ "tools": server.tool_session.mcp_tools() });
            (StatusCode::OK, session_headers, Json(jsonrpc_ok(id, result))).into_response()
        }
        "tools/call" => {
            let params = request.params.unwrap_or_else(|| json!({}));
            let Some(tool_name) = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return (
                    StatusCode::OK,
                    session_headers,
                    Json(jsonrpc_error(
                        id,
                        -32602,
                        "Invalid params: missing tool 'name'".into(),
                    )),
                )
                    .into_response();
            };
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match server.tool_session.dispatch(tool_name, arguments) {
                Ok(outcome) => {
                    let result = json!({
                        "content": [{ "type": "text", "text": outcome.text }],
                        "structuredContent": outcome.structured,
                        "isError": !outcome.ok
                    });
                    (StatusCode::OK, session_headers, Json(jsonrpc_ok(id, result))).into_response()
                }
                Err(unknown) => (
                    StatusCode::OK,
                    session_headers,
                    Json(jsonrpc_error(id, -32602, unknown)),
                )
                    .into_response(),
            }
        }
        other => (
            StatusCode::OK,
            session_headers,
            Json(jsonrpc_error(
                id,
                -32601,
                format!("Method not found: {other}"),
            )),
        )
            .into_response(),
    }
}

fn resolve_session_headers(
    server: &LocusMcpServer,
    request_headers: &HeaderMap,
    method: &str,
) -> Result<HeaderMap, ()> {
    let mut response_headers = HeaderMap::new();
    let provided = request_headers
        .get(&MCP_SESSION_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(client_sid) = provided {
        let owned = server
            .sessions
            .read()
            .map(|g| g.is_owned_by(client_sid, &server.bearer_token))
            .unwrap_or(false);
        if owned {
            let hv = HeaderValue::from_str(client_sid).map_err(|_| ())?;
            response_headers.insert(MCP_SESSION_ID_HEADER, hv);
            return Ok(response_headers);
        }
        if method == "initialize" {
            let sid = Uuid::new_v4().to_string();
            let hv = HeaderValue::from_str(&sid).expect("UUID is a valid header value");
            if let Ok(mut g) = server.sessions.write() {
                g.insert(sid, server.bearer_token.clone());
            }
            response_headers.insert(MCP_SESSION_ID_HEADER, hv);
            return Ok(response_headers);
        }
        return Err(());
    }

    if method == "initialize" {
        let sid = Uuid::new_v4().to_string();
        let hv = HeaderValue::from_str(&sid).expect("UUID is a valid header value");
        if let Ok(mut g) = server.sessions.write() {
            g.insert(sid, server.bearer_token.clone());
        }
        response_headers.insert(MCP_SESSION_ID_HEADER, hv);
    }

    Ok(response_headers)
}

fn authenticate(server: &LocusMcpServer, headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(AUTHORIZATION) else {
        return false;
    };
    let Ok(val) = raw.to_str() else {
        return false;
    };
    let Some(provided) = val.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(provided.as_bytes(), server.bearer_token.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn jsonrpc_error(id: Value, code: i32, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}
