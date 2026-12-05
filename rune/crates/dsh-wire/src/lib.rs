//! dsh-wire：dsh Host wire 协议的阻塞式客户端（Spike 0.1 验证语义）。
//! - 认证：/connect API Peer（0.2.3-alpha+）回退根 token cookie 流
//! - unary RPC：POST /api/<endpoint>，envelope client-request/server-response
//! - 流式：/api/remote.mux WebSocket 复用（open/item/end/cancel）
//! 桌面默认走 127.0.0.1 明文 HTTP。远程 origin 带主机、端口和可选 TLS。
//! 用 std::net 手写最小 HTTP/1.1，调用方在自己的线程上阻塞使用。

#![forbid(unsafe_code)]

pub mod http;
pub mod client;
pub mod gen_proto;
pub mod link;
pub mod mux;
pub mod types;

pub use link::{frpc_binary, optional_pin, parse_link, render_visitor_toml, FrpMode, Link};

pub use client::Client;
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

/// 一次拨号的目标。`tls == false` 是明文，桌面 loopback 永远是这种。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// 可选的终端证书 SHA-256。空表示接受网关自签证书。
    pub pin: Option<[u8; 32]>,
}

impl Origin {
    pub fn loopback(port: u16) -> Origin {
        Origin { host: "127.0.0.1".into(), port, tls: false, pin: None }
    }

    pub fn authority(&self) -> String {
        format!("{}://{}:{}", if self.tls { "https" } else { "http" }, self.host, self.port)
    }
}

pub use http::{clear_dial, install_dial};

/// 认证：先尝试 `/connect` API Peer（interactions=answer），404 则回退根路径浏览器流。
/// 两者都在 302/303 响应里下发 cookie。返回第一个 set-cookie 分号前的值。
/// 始终拨 127.0.0.1 明文，桌面行为不变。
pub fn authenticate(port: u16, token: &str) -> Result<String> {
    authenticate_origin(&Origin::loopback(port), token)
}

/// 对任意 origin 做同一次握手。不跟随重定向，只读 302/303 的 set-cookie。
pub fn authenticate_origin(origin: &Origin, token: &str) -> Result<String> {
    let connect_path = format!("/connect?token={token}&interactions=answer");
    let resp = http::get_origin(origin, &connect_path, None)?;
    if resp.status == 404 {
        let resp = http::get_origin(origin, &format!("/?token={token}"), None)?;
        return cookie_from(&resp).ok_or_else(|| WireError::Auth(format!("root flow: no set-cookie in {}", resp.status)));
    }
    if resp.status == 302 || resp.status == 303 {
        return cookie_from(&resp).ok_or_else(|| WireError::Auth("/connect: redirect without set-cookie".into()));
    }
    Err(WireError::Auth(format!("/connect unexpected status {}", resp.status)))
}

/// 网关访客登录。`server.ts` 在设备 cookie 通过 `checkRequest` 之后对 `/api` 走 `proxyHttp`，
/// 所以后续 RPC 带这张 cookie，不再打 `/connect`。
pub fn gateway_login(origin: &Origin, secret: &str, name: &str) -> Result<String> {
    let body = serde_json::to_vec(&serde_json::json!({"token": secret, "name": name}))
        .map_err(|e| WireError::Json(e.to_string()))?;
    let resp = http::post_json_origin(origin, "/__dsh_remote__/login", None, &body)?;
    if resp.status != 200 {
        return Err(WireError::Auth(format!("login status {}", resp.status)));
    }
    let cookie = cookie_from(&resp).ok_or_else(|| WireError::Auth("login 200 without set-cookie".into()))?;
    let cookie_name = cookie.split('=').next().unwrap_or("");
    if cookie_name == "dr_device" || cookie_name.starts_with("dr_device_") {
        Ok(cookie)
    } else {
        Err(WireError::Auth(format!("login cookie is not a device cookie: {cookie_name}")))
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn read_http_request(sock: &mut std::net::TcpStream) {
        let mut buf = [0u8; 2048];
        let _ = sock.read(&mut buf);
    }

    #[test]
    fn authenticate_reads_set_cookie_on_302_without_following_redirect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            read_http_request(&mut sock);
            let body = "";
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/gone\r\nSet-Cookie: dsh-auth-x=abc; Path=/; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });
        let cookie = authenticate(port, "tok").unwrap();
        assert_eq!(cookie, "dsh-auth-x=abc");
        srv.join().unwrap();
    }

    #[test]
    fn gateway_login_reads_device_cookie_from_200() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            read_http_request(&mut sock);
            let body = "{\"ok\":true}";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nSet-Cookie: dr_device_box=tok123; Path=/; HttpOnly\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });
        let cookie = gateway_login(&Origin::loopback(port), "secret", "android").unwrap();
        assert_eq!(cookie, "dr_device_box=tok123");
        srv.join().unwrap();
    }
}

fn cookie_from(resp: &http::Response) -> Option<String> {
    resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| {
        v.split(';').next().unwrap_or(v).trim().to_string()
    })
}


/// unary RPC：`POST /api/<endpoint>`，payload 需调用方按契约组装（含 `{args:{…}}` 包裹）。
/// 返回 `result.value`；`ok:false` 映射为 `WireError::Rpc`。
pub fn rpc(port: u16, cookie: &str, endpoint: &str, payload: Value) -> Result<Value> {
    rpc_with_timeout(port, cookie, endpoint, payload, std::time::Duration::from_secs(30))
}

pub fn rpc_with_timeout(
    port: u16,
    cookie: &str,
    endpoint: &str,
    payload: Value,
    read_timeout: std::time::Duration,
) -> Result<Value> {
    let rpc_id = uuid::Uuid::new_v4().to_string();
    let envelope = serde_json::json!({
        "type": "client-request",
        "rpcId": rpc_id,
        "method": endpoint,
        "payload": payload,
    });
    let body = serde_json::to_vec(&envelope).map_err(|e| WireError::Json(e.to_string()))?;
    let resp = http::post_json_timeout(port, &format!("/api/{endpoint}"), cookie, &body, read_timeout)?;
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
