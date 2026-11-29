//! /api/remote.mux 复用 WebSocket 客户端。
//! 帧语义（Spike 0.1 实证）：
//!   客户端 → open{streamId,endpoint,payload} / item / end / cancel
//!   服务端 → item{streamId,value} / error{streamId,error} / end{streamId}
//! 注意（实证教训）：streamId 必须是**字符串**；session/follow 的 payload 是
//! `{args:{request:{address:{kind:'session',sessionId}}}}`（有 address 包装层）。
//!
//! 模型：连接后起两个线程——写线程从 channel 收文本帧发出，读线程解析服务端帧
//! 推进事件 channel，调用方按 streamId 分发。
//!
//! ## 错误与终止语义（Phase 2 加固）
//!
//! - 流级错误：服务端 `{type:'error', streamId, error:{code,message}}` 帧原样进入事件
//!   channel（`StreamKind::Error`，`value` 是整个帧），消费方按 streamId 分发即可。
//! - 传输终止：WebSocket 死亡（Close 帧或读失败）时，读线程在退出前推送一个
//!   **终止事件**——`stream_id` 为空字符串，`kind` 为 `StreamKind::Error`，`value`：
//!   - `{type:'transport-close', cause:'close-frame', code, reason}`：服务端关闭连接
//!   - `{type:'transport-error', cause:'read', error}`：传输层失败
//!   终止事件之后 channel 断开（event_tx 随读线程退出而 drop）。消费方由此区分
//!   「host 崩溃/被杀」（transport-error/close）与静默断连，并可提取 close code 诊断。
//!   写线程不持 event_tx：socket 死亡时读侧必然感知，无需写侧重复报告；写失败只让
//!   写线程退出（写线程随消费方 drop tx 而结束，不泄漏）。
//! - 帧预览日志用 `DSH_WIRE_DEBUG=1` 环境变量开启（默认静默）。
//! - tungstenite 自动回应服务端 ping（read 路径内建 pong），无需客户端处理。
//!   服务端是否要求客户端主动 ping：见 `examples/wire_keepalive_probe.rs` 的实证结论
//!   （0.2.0-rc.2 实测空闲 90s 不断线，故默认不开客户端 ping；
//!   如需可用 `ConnectConfig::keepalive` 开启写线程空闲 ping）。

use crate::{Result, WireError};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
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

/// 连接配置（`Mux::connect_with_config`）。`Default` 与 `Mux::connect` 行为一致。
#[derive(Debug, Clone, Default)]
pub struct ConnectConfig {
    /// 写线程空闲超过该时长时发 WebSocket ping（客户端主动 keepalive）。
    /// `None` = 不发（默认，实证服务端 90s+ 空闲不断线，见模块文档）。
    pub keepalive: Option<Duration>,
}

static STREAM_COUNTER: AtomicU64 = AtomicU64::new(1);

fn debug_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("DSH_WIRE_DEBUG").ok().as_deref() == Some("1"))
}

/// 终止事件的统一构造：空 stream_id + Error kind，type 区分 close/error。
fn terminal_event(cause: &str, type_: &str, detail: Value) -> MuxEvent {
    let mut value = serde_json::json!({"type": type_, "cause": cause});
    if let (Some(obj), Some(detail_obj)) = (value.as_object_mut(), detail.as_object()) {
        for (k, v) in detail_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
    MuxEvent { stream_id: String::new(), kind: StreamKind::Error, value }
}

impl Mux {
    pub fn connect(port: u16, cookie: &str) -> Result<Mux> {
        Self::connect_with_config(port, cookie, &ConnectConfig::default())
    }

    pub fn connect_with_config(port: u16, cookie: &str, config: &ConnectConfig) -> Result<Mux> {
        let url = format!("ws://127.0.0.1:{port}/api/remote.mux");
        let mut request = url.into_client_request().map_err(|e| WireError::Auth(format!("ws request: {e}")))?;
        request.headers_mut().insert("cookie", cookie.parse().map_err(|_| WireError::Auth("bad cookie header".into()))?);
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_nodelay(true).ok();
        let (mut reader_ws, _resp) = tungstenite::client(request, stream).map_err(|e| WireError::Auth(format!("ws handshake: {e}")))?;

        let (write_tx, write_rx) = mpsc::channel::<String>();
        let (event_tx, event_rx) = mpsc::channel::<MuxEvent>();

        let write_sock = reader_ws.get_ref().try_clone()?;
        let keepalive = config.keepalive;
        // 死亡信号：读线程检测到 socket 死亡（Close/读错误）时置位并 shutdown 底层
        // socket——写线程借此在 250ms 内退出，而不是继续阻塞在 channel recv 上等
        // 消费方 drop。没有它，mux 死后写线程是握着死 socket 的僵尸（重连场景下
        // 每次重连泄漏一个线程 + 一个 fd）。
        let dead = Arc::new(AtomicBool::new(false));
        {
            let dead = Arc::clone(&dead);
            thread::spawn(move || {
                // 注意：写线程刻意不持有 event_tx——socket 死亡时读线程必然先于/同时感知
                // （Close 帧或读错误）并发终止事件；若写线程也持有克隆，channel 在 mux 死后
                // 永不断开（写线程阻塞在 recv），消费方无法靠 disconnect 判死。
                let mut writer = WebSocket::from_raw_socket(write_sock, tungstenite::protocol::Role::Client, None);
                // idle 计时服务 keepalive：只在「无流量超过 interval」时 ping（原语义），
                // recv_timeout 的 250ms 节拍同时承担 dead 轮询，ping 时机最多滑移一个节拍。
                let mut idle = Instant::now();
                loop {
                    match write_rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(text) => {
                            if writer.send(Message::Text(text.into())).is_err() || writer.flush().is_err() {
                                break;
                            }
                            idle = Instant::now();
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if dead.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Some(interval) = keepalive
                                && idle.elapsed() >= interval
                            {
                                if writer.send(Message::Ping(Vec::new().into())).is_err() || writer.flush().is_err() {
                                    break;
                                }
                                idle = Instant::now();
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        }

        thread::spawn(move || {
            let terminal = loop {
                match reader_ws.read() {
                    Ok(Message::Text(text)) => {
                        if debug_enabled() {
                            eprintln!("[mux-reader] frame {} bytes: {}", text.len(), &text[..text.len().min(150)]);
                        }
                        if let Some((stream_id, kind, value)) = decode_frame(&text) {
                            if event_tx.send(MuxEvent { stream_id, kind, value }).is_err() {
                                break None;
                            }
                        }
                    }
                    Ok(Message::Ping(_) | Message::Pong(_)) => {}
                    Ok(Message::Close(frame)) => {
                        let detail = match &frame {
                            Some(f) => serde_json::json!({"code": f.code.to_string(), "reason": f.reason.to_string()}),
                            None => serde_json::json!({}),
                        };
                        break Some(terminal_event("close-frame", "transport-close", detail));
                    }
                    Err(e) => {
                        break Some(terminal_event("read", "transport-error", serde_json::json!({"error": e.to_string()})));
                    }
                    _ => {}
                }
            };
            // 终止收尾：置 dead 让写线程在 250ms 节拍内退出；shutdown 底层 socket 使
            // 写线程任何在途 send/flush 立即失败，也让对端尽快收到 FIN（Close 帧路径下
            // 不回 close 应答就直接断 TCP——abrupt 但语义明确，服务端按连接死亡处理）。
            // 终止事件在 channel 断开前送达（event_tx 随本线程退出才 drop）。
            dead.store(true, Ordering::Relaxed);
            let _ = reader_ws.get_ref().shutdown(std::net::Shutdown::Both);
            if let Some(ev) = terminal {
                let _ = event_tx.send(ev);
            }
        });

        Ok(Mux { tx: write_tx, rx: event_rx })
    }

    /// 初始连接的重试包装：指数回退（100ms 起步 ×2，上限 2s），最多 `max_attempts` 次。
    /// 用于 host 刚 boot、mux 路由尚未就绪的窗口期。
    ///
    /// 注意：这只解决「首次连不上」。**已建立的 mux 死亡后不能原地重连**——流的
    /// 状态在服务端按连接持有，消费方必须重建整个 mux（重新 open 全部流、重新
    /// follow 会话、丢弃未完成的流内状态）。见模块文档。
    pub fn connect_retry(port: u16, cookie: &str, max_attempts: u32) -> Result<Mux> {
        let mut delay = Duration::from_millis(100);
        let mut last_err = None;
        for attempt in 1..=max_attempts.max(1) {
            match Self::connect(port, cookie) {
                Ok(mux) => return Ok(mux),
                Err(e) => {
                    last_err = Some(e);
                    if attempt < max_attempts {
                        thread::sleep(delay);
                        delay = (delay * 2).min(Duration::from_secs(2));
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| WireError::Auth("connect_retry: zero attempts".into())))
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

    #[test]
    fn decodes_stream_error_frame() {
        // 流级错误帧：原样进入事件 channel，StreamKind::Error，带 streamId。
        let (id, kind, v) = decode_frame(r#"{"type":"error","streamId":"s7","error":{"code":"session/not-found","message":"gone"}}"#).unwrap();
        assert_eq!(id, "s7");
        assert_eq!(kind, StreamKind::Error);
        assert_eq!(v["error"]["code"], "session/not-found");
    }

    #[test]
    fn terminal_event_shape() {
        let ev = terminal_event("close-frame", "transport-close", serde_json::json!({"code": "1000"}));
        assert_eq!(ev.stream_id, "");
        assert_eq!(ev.kind, StreamKind::Error);
        assert_eq!(ev.value["type"], "transport-close");
        assert_eq!(ev.value["cause"], "close-frame");
        assert_eq!(ev.value["code"], "1000");
    }
}
