//! /api/remote.mux 复用 WebSocket 客户端。
//! 帧语义（Spike 0.1 实证）：
//!   客户端 → open{streamId,endpoint,payload} / item / end / cancel
//!   服务端 → item{streamId,value} / error{streamId,error} / end{streamId}
//! 注意（实证教训）：streamId 必须是**字符串**；session/follow 的 payload 是
//! `{args:{request:{address:{kind:'session',sessionId}}}}`（有 address 包装层）。
//!
//! 模型：连接后起两个线程——写线程从 channel 收文本帧发出，读线程解析服务端帧
//! 推进事件 channel，调用方按 streamId 分发。

use crate::{Result, WireError};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Item,
    End,
    Error,
}

#[derive(Debug)]
pub struct MuxEvent {
    pub stream_id: String,
    pub kind: StreamKind,
    pub value: Value,
}

/// mux 连接句柄：`tx` 提交客户端帧文本，`rx` 收服务端事件。
pub struct Mux {
    pub tx: mpsc::Sender<String>,
    pub rx: mpsc::Receiver<MuxEvent>,
}

static STREAM_COUNTER: AtomicU64 = AtomicU64::new(1);

impl Mux {
    pub fn connect(port: u16, cookie: &str) -> Result<Mux> {
        let url = format!("ws://127.0.0.1:{port}/api/remote.mux");
        let mut request = url.into_client_request().map_err(|e| WireError::Auth(format!("ws request: {e}")))?;
        request.headers_mut().insert("cookie", cookie.parse().map_err(|_| WireError::Auth("bad cookie header".into()))?);
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_nodelay(true).ok();
        let (mut reader_ws, _resp) = tungstenite::client(request, stream).map_err(|e| WireError::Auth(format!("ws handshake: {e}")))?;

        let (write_tx, write_rx) = mpsc::channel::<String>();
        let (event_tx, event_rx) = mpsc::channel::<MuxEvent>();

        let write_sock = reader_ws.get_ref().try_clone()?;
        thread::spawn(move || {
            let mut writer = WebSocket::from_raw_socket(write_sock, tungstenite::protocol::Role::Client, None);
            while let Ok(text) = write_rx.recv() {
                if writer.send(Message::Text(text.into())).is_err() {
                    break;
                }
                if writer.flush().is_err() {
                    break;
                }
            }
        });

        thread::spawn(move || loop {
            match reader_ws.read() {
                Ok(Message::Text(text)) => {
                    eprintln!("[mux-reader] frame {} bytes: {}", text.len(), &text[..text.len().min(150)]);
                    if let Some((stream_id, kind, value)) = decode_frame(&text) {
                        if event_tx.send(MuxEvent { stream_id, kind, value }).is_err() {
                            break;
                        }
                    }
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                Ok(Message::Close(_)) => break,
                Err(e) => {
                    let _ = event_tx.send(MuxEvent {
                        stream_id: String::new(),
                        kind: StreamKind::Error,
                        value: serde_json::json!({"type":"transport-error","error":e.to_string()}),
                    });
                    break;
                }
                _ => {}
            }
        });

        Ok(Mux { tx: write_tx, rx: event_rx })
    }

    /// 开一条流，返回其 streamId（字符串，服务端校验类型）。
    pub fn open_stream(&self, endpoint: &str, payload: Value) -> String {
        let stream_id = format!("s{}", STREAM_COUNTER.fetch_add(1, Ordering::Relaxed));
        let frame = serde_json::json!({"type":"open","streamId":stream_id,"endpoint":endpoint,"payload":payload}).to_string();
        let _ = self.tx.send(frame);
        stream_id
    }

    pub fn end_stream(&self, stream_id: &str) {
        let _ = self.tx.send(serde_json::json!({"type":"end","streamId":stream_id}).to_string());
    }

    pub fn cancel_stream(&self, stream_id: &str) {
        let _ = self.tx.send(serde_json::json!({"type":"cancel","streamId":stream_id}).to_string());
    }
}

/// session/follow 流的正确 payload 形状（address 包装层）。
pub fn follow_payload(session_id: &str) -> Value {
    serde_json::json!({"args":{"request":{"address":{"kind":"session","sessionId":session_id}}}})
}

pub fn events_payload() -> Value {
    serde_json::json!({"args":{}})
}

pub fn decode_frame(text: &str) -> Option<(String, StreamKind, Value)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let stream_id = v.get("streamId").and_then(Value::as_str)?.to_string();
    let kind = match v.get("type").and_then(Value::as_str)? {
        "item" => StreamKind::Item,
        "end" => StreamKind::End,
        "error" => StreamKind::Error,
        _ => return None,
    };
    Some((stream_id, kind, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_item() {
        let (id, kind, v) = decode_frame(r#"{"type":"item","streamId":"events","value":{"x":1}}"#).unwrap();
        assert_eq!(id, "events");
        assert_eq!(kind, StreamKind::Item);
        assert_eq!(v["value"]["x"], 1);
    }

    #[test]
    fn ignores_unknown() {
        assert!(decode_frame(r#"{"type":"ready","clientId":"c1"}"#).is_none());
    }
}
