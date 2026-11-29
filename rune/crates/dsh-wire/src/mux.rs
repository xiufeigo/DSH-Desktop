//! /api/remote.mux 复用 WebSocket 客户端。
//! 帧语义（Spike 0.1 实证）：
//!   客户端 → open{streamId,endpoint,payload} / item{streamId,value} / end{streamId} / cancel{streamId}
//!   服务端 → item{streamId,value} / error{streamId,error{code,message,details}} / end{streamId}
//!
//! 模型：连接后起两个线程——写线程从 channel 收文本帧发出（客户端帧掩码由独立的
//! 写侧 WebSocket 状态机生成，TCP 全双工与读侧互不干扰），读线程把服务端帧解析后
//! 推进事件 channel，调用方按 streamId 自行分发。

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
    pub stream_id: u64,
    pub kind: StreamKind,
    pub value: Value,
}

/// mux 连接句柄：`tx` 提交客户端帧文本，`rx` 收服务端事件。
pub struct Mux {
    pub tx: mpsc::Sender<String>,
    pub rx: mpsc::Receiver<MuxEvent>,
}

static STREAM_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn next_stream_id() -> u64 {
    STREAM_COUNTER.fetch_add(1, Ordering::Relaxed)
}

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
                let _ = writer.flush();
            }
        });

        thread::spawn(move || loop {
            match reader_ws.read() {
                Ok(Message::Text(text)) => {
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
                        stream_id: 0,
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

    /// 开一条流，返回其 streamId。
    pub fn open_stream(&self, endpoint: &str, payload: Value) -> u64 {
        let stream_id = next_stream_id();
        let frame = serde_json::json!({"type":"open","streamId":stream_id,"endpoint":endpoint,"payload":payload}).to_string();
        let _ = self.tx.send(frame);
        stream_id
    }

    pub fn end_stream(&self, stream_id: u64) {
        let _ = self.tx.send(serde_json::json!({"type":"end","streamId":stream_id}).to_string());
    }

    pub fn cancel_stream(&self, stream_id: u64) {
        let _ = self.tx.send(serde_json::json!({"type":"cancel","streamId":stream_id}).to_string());
    }
}

pub fn decode_frame(text: &str) -> Option<(u64, StreamKind, Value)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let stream_id = v.get("streamId").and_then(Value::as_u64)?;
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
        let (id, kind, v) = decode_frame(r#"{"type":"item","streamId":7,"value":{"x":1}}"#).unwrap();
        assert_eq!(id, 7);
        assert_eq!(kind, StreamKind::Item);
        assert_eq!(v["value"]["x"], 1);
    }

    #[test]
    fn ignores_unknown() {
        assert!(decode_frame(r#"{"type":"ready","clientId":"c1"}"#).is_none());
    }
}
