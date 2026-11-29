//! dsh-wire：dsh Host wire 协议的阻塞式客户端（Spike 0.1 验证语义）。
//! - 认证：/connect API Peer（0.2.3-alpha+）回退根 token cookie 流
//! - unary RPC：POST /api/<endpoint>，envelope client-request/server-response
//! - 流式：/api/remote.mux WebSocket 复用（open/item/end/cancel）
//! 全部走 127.0.0.1 明文 HTTP，用 std::net 手写最小 HTTP/1.1，无线程安全问题；
//! 调用方在自己的线程上阻塞使用。

mod http;
pub mod mux;

pub use mux::{Mux, MuxEvent, StreamKind};

use serde_json::Value;
use std::fmt;

#[derive(Debug)]
pub enum WireError {
    Io(std::io::Error),
    Http(u16, String),
    Auth(String),
    Rpc { code: String, message: String },
    Json(String),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            WireError::Io(e) => write!(f, "io: {e}"),
            WireError::Http(code, body) => write!(f, "http {code}: {}", &body[..body.len().min(200)]),
            WireError::Auth(m) => write!(f, "auth: {m}"),
            WireError::Rpc { code, message } => write!(f, "rpc {code}: {message}"),
            WireError::Json(m) => write!(f, "json: {m}"),
        }
    }
}

impl std::error::Error for WireError {}

impl From<std::io::Error> for WireError {
    fn from(e: std::io::Error) -> WireError {
        WireError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, WireError>;

/// 认证：先尝试 `/connect` API Peer（interactions=answer），404 则回退根路径浏览器流。
/// 两者都在 302/303 响应里下发 `dsh-auth-*` cookie。返回完整 Cookie 头值。
pub fn authenticate(port: u16, token: &str) -> Result<String> {
    let connect_path = format!("/connect?token={token}&interactions=answer");
    let resp = http::get(port, &connect_path, None)?;
    if resp.status == 404 {
        let resp = http::get(port, &format!("/?token={token}"), None)?;
        return cookie_from(&resp).ok_or_else(|| WireError::Auth(format!("root flow: no set-cookie in {}", resp.status)));
    }
    if resp.status == 302 || resp.status == 303 {
        return cookie_from(&resp).ok_or_else(|| WireError::Auth("/connect: redirect without set-cookie".into()));
    }
    Err(WireError::Auth(format!("/connect unexpected status {}", resp.status)))
}

fn cookie_from(resp: &http::Response) -> Option<String> {
    resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| {
        v.split(';').next().unwrap_or(v).trim().to_string()
    })
}

static RPC_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// unary RPC：`POST /api/<endpoint>`，payload 需调用方按契约组装（含 `{args:{…}}` 包裹）。
/// 返回 `result.value`；`ok:false` 映射为 `WireError::Rpc`。
pub fn rpc(port: u16, cookie: &str, endpoint: &str, payload: Value) -> Result<Value> {
    let rpc_id = RPC_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let envelope = serde_json::json!({
        "type": "client-request",
        "rpcId": rpc_id,
        "method": endpoint,
        "payload": payload,
    });
    let body = serde_json::to_vec(&envelope).map_err(|e| WireError::Json(e.to_string()))?;
    let resp = http::post_json(port, &format!("/api/{endpoint}"), cookie, &body)?;
    if resp.status != 200 {
        return Err(WireError::Http(resp.status, resp.text_lossy()));
    }
    let parsed: Value = serde_json::from_slice(&resp.body).map_err(|e| WireError::Json(e.to_string()))?;
    let result = parsed.get("result").cloned().unwrap_or(Value::Null);
    match result.get("ok").and_then(Value::as_bool) {
        Some(true) => Ok(result.get("value").cloned().unwrap_or(Value::Null)),
        Some(false) => {
            let err = result.get("error").cloned().unwrap_or(Value::Null);
            Err(WireError::Rpc {
                code: err.get("code").and_then(Value::as_str).unwrap_or("unknown").to_string(),
                message: err.get("message").and_then(Value::as_str).unwrap_or("").to_string(),
            })
        }
        None => Err(WireError::Json(format!("no result.ok in: {}", &resp.text_lossy()[..resp.body.len().min(300)]))),
    }
}
