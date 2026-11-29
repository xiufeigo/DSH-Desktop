//! net：dsh-shell 的后台网络线程。
//! 拥有 HostProcess 启动、认证、mux 连接与全部 RPC；UI 经命令通道驱动，
//! 事件经 NetEvent 通道回流（每推一条唤醒一次 waker，poll 里排空）。

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::{Mux, StreamKind, authenticate, rpc};
use serde_json::{Value, json};
use std::sync::mpsc;
use std::time::Duration;

pub const DSH_BIN: &str =
    "C:/sensorsdata/main/program/DSH-Desktop/node_modules/@deepseek-ai/dsh/lib/bin.js";

/// UI → net 命令。
#[derive(Debug)]
pub enum Cmd {
    RefreshSessions,
    CreateSession,
    Follow(String),
    Prompt { session_id: String, text: String },
    Shutdown,
}

/// net → UI 事件。
pub enum NetEvent {
    /// 认证完成；host 进程所有权移交给 UI（close 时 Drop 杀子进程）。
    Booted { port: u16, host: HostProcess },
    BootFailed(String),
    MuxReady,
    Sessions(Vec<SessionInfo>),
    SessionCreated(String),
    FollowItem { session_id: String, value: Value },
    FollowEnd { session_id: String },
    FollowError { session_id: String, error: String },
    Global(Value),
    PromptResult { session_id: String, result: Result<Value, String> },
    Error(String),
    MuxDied,
}

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
}

/// 从 session/list 的返回里防御式抠出会话数组。
/// 真实形状未 documentation-driven 确认过：可能是数组本身，也可能包在
/// `sessions`/`items`/`list`/`value` 之类的键下。
pub fn parse_session_list(value: &Value) -> Vec<SessionInfo> {
    eprintln!("[dsh-shell] session/list raw value: {}", preview(value, 600));
    let array = if let Some(a) = value.as_array() {
        Some(a.clone())
    } else {
        ["sessions", "items", "list", "value", "result"]
            .iter()
            .find_map(|k| value.get(*k).and_then(Value::as_array).cloned())
    };
    let Some(items) = array else { return Vec::new() };
    items
        .iter()
        .filter_map(|it| {
            let id = it
                .get("sessionId")
                .or_else(|| it.get("id"))
                .or_else(|| it.get("session_id"))
                .and_then(Value::as_str)?
                .to_string();
            // 实证：标题在 projections.values.title（session/list items）。
            let title = it
                .get("projections")
                .and_then(|p| p.get("values"))
                .and_then(|v| v.get("title"))
                .and_then(Value::as_str)
                .or_else(|| it.get("title").and_then(Value::as_str))
                .or_else(|| it.get("name").and_then(Value::as_str))
                .or_else(|| it.get("summary").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            Some(SessionInfo { id, title })
        })
        .collect()
}

pub fn preview(v: &Value, max: usize) -> String {
    let s = v.to_string();
    if s.len() <= max { s } else { format!("{}…(+{} bytes)", &s[..max], s.len() - max) }
}

fn send(ui: &mpsc::Sender<NetEvent>, waker: &rune::Waker, ev: NetEvent) {
    if ui.send(ev).is_ok() {
        (waker)();
    }
}

fn list_sessions(port: u16, cookie: &str) -> Result<Vec<SessionInfo>, String> {
    let v = rpc(port, cookie, "session/list", json!({"args":{"_request":{}}}))
        .map_err(|e| format!("session/list: {e}"))?;
    Ok(parse_session_list(&v))
}

fn create_session(port: u16, cookie: &str) -> Result<String, String> {
    let v = rpc(port, cookie, "session/create", json!({"args":{"request":{}}}))
        .map_err(|e| format!("session/create: {e}"))?;
    v.get("sessionId")
        .or_else(|| v.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("session/create: no sessionId in {}", preview(&v, 300)))
}

fn send_prompt(port: u16, cookie: &str, session_id: &str, text: &str) -> Result<Value, String> {
    let payload = json!({"args":{"request":{
        "requestId": uuid::Uuid::new_v4().to_string(),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text": text}],
    }}});
    rpc(port, cookie, "session/prompt", payload).map_err(|e| format!("session/prompt: {e}"))
}

pub fn run(
    ui: mpsc::Sender<NetEvent>,
    cmd: mpsc::Receiver<Cmd>,
    waker: rune::Waker,
    smoke: bool,
) {
    eprintln!("[dsh-shell] net: spawning host (real home)…");
    let host = match HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: None,
        profile: None,
        boot_timeout: Duration::from_secs(90),
    }) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("[dsh-shell] net: host boot FAILED: {e}");
            send(&ui, &waker, NetEvent::BootFailed(format!("{e}")));
            return;
        }
    };
    eprintln!("[dsh-shell] lifecycle: host-ready port={}", host.port);

    let cookie = match authenticate(host.port, &host.token) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[dsh-shell] net: auth FAILED: {e}");
            send(&ui, &waker, NetEvent::BootFailed(format!("auth: {e}")));
            return;
        }
    };
    eprintln!("[dsh-shell] lifecycle: auth-ok");

    let port = host.port;
    send(&ui, &waker, NetEvent::Booted { port, host });

    let mux = match Mux::connect(port, &cookie) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[dsh-shell] net: mux connect FAILED: {e}");
            send(&ui, &waker, NetEvent::Error(format!("mux: {e}")));
            return;
        }
    };
    let events_sid = mux.open_stream("$events", dsh_wire::mux::events_payload());
    eprintln!("[dsh-shell] lifecycle: mux-ready $events={events_sid}");
    send(&ui, &waker, NetEvent::MuxReady);

    // smoke/follow 模式：把所有 mux item 帧原文落到临时文件，供事件形状分析与回放验证。
    let capture_enabled = smoke || std::env::var("DSH_SHELL_FOLLOW").is_ok();
    let mut capture = if capture_enabled {
        let path = std::env::temp_dir().join("dsh-shell-capture.jsonl");
        match std::fs::File::create(&path) {
            Ok(f) => {
                eprintln!("[dsh-shell] smoke: capturing frames to {}", path.display());
                Some(f)
            }
            Err(e) => {
                eprintln!("[dsh-shell] smoke: capture file failed: {e}");
                None
            }
        }
    } else {
        None
    };

    match list_sessions(port, &cookie) {
        Ok(list) => {
            eprintln!("[dsh-shell] lifecycle: sessions-listed count={}", list.len());
            send(&ui, &waker, NetEvent::Sessions(list));
        }
        Err(e) => {
            eprintln!("[dsh-shell] net: initial session/list FAILED: {e}");
            send(&ui, &waker, NetEvent::Error(e));
        }
    }

    let mut follow_sid: Option<String> = None;
    let mut follow_session: Option<String> = None;

    // DSH_SHELL_FOLLOW=<session-id>：直接 follow 一个既有会话（不建不发），
    // 用真实历史验证 snapshot 折叠与渲染，无需可用模型。
    if let Ok(follow_id) = std::env::var("DSH_SHELL_FOLLOW") {
        if !follow_id.is_empty() {
            follow_sid = Some(mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&follow_id)));
            follow_session = Some(follow_id.clone());
            eprintln!("[dsh-shell] follow-mode: following {follow_id} as {:?}", follow_sid);
            send(&ui, &waker, NetEvent::SessionCreated(follow_id));
        }
    } else if smoke {
        // smoke：自动建会话 + 一条罐头 prompt，验证流式链路。
        match create_session(port, &cookie) {
            Ok(id) => {
                eprintln!("[dsh-shell] smoke: session created {id}");
                follow_sid = Some(mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&id)));
                follow_session = Some(id.clone());
                eprintln!("[dsh-shell] smoke: following {} as {:?}", id, follow_sid);
                send(&ui, &waker, NetEvent::SessionCreated(id.clone()));
                // 触发工具调用的 prompt：覆盖 tool/call、tool/result、多 step 的完整链路。
                match send_prompt(port, &cookie, &id, "Read the file Cargo.toml in the current workspace root and reply with just the workspace member list, one line.") {
                    Ok(v) => eprintln!("[dsh-shell] smoke: prompt accepted: {}", preview(&v, 200)),
                    Err(e) => eprintln!("[dsh-shell] smoke: prompt FAILED: {e}"),
                }
            }
            Err(e) => eprintln!("[dsh-shell] smoke: create FAILED: {e}"),
        }
    }

    loop {
        // 命令全部是非阻塞排空；RPC 本身很快（loopback）。
        while let Ok(c) = cmd.try_recv() {
            match c {
                Cmd::RefreshSessions => match list_sessions(port, &cookie) {
                    Ok(list) => {
                        eprintln!("[dsh-shell] lifecycle: sessions-listed count={}", list.len());
                        send(&ui, &waker, NetEvent::Sessions(list));
                    }
                    Err(e) => send(&ui, &waker, NetEvent::Error(e)),
                },
                Cmd::CreateSession => match create_session(port, &cookie) {
                    Ok(id) => {
                        if let Some(old) = follow_sid.take() {
                            mux.cancel_stream(&old);
                        }
                        follow_sid =
                            Some(mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&id)));
                        follow_session = Some(id.clone());
                        send(&ui, &waker, NetEvent::SessionCreated(id));
                    }
                    Err(e) => send(&ui, &waker, NetEvent::Error(e)),
                },
                Cmd::Follow(id) => {
                    if follow_session.as_deref() != Some(id.as_str()) {
                        if let Some(old) = follow_sid.take() {
                            mux.cancel_stream(&old);
                        }
                        follow_sid =
                            Some(mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&id)));
                        follow_session = Some(id);
                    }
                }
                Cmd::Prompt { session_id, text } => {
                    let result = send_prompt(port, &cookie, &session_id, &text);
                    if let Err(e) = &result {
                        eprintln!("[dsh-shell] net: prompt error: {e}");
                    }
                    send(&ui, &waker, NetEvent::PromptResult { session_id, result });
                }
                Cmd::Shutdown => {
                    eprintln!("[dsh-shell] net: shutdown");
                    return;
                }
            }
        }
        match mux.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => {
                if let Some(cap) = capture.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(cap, "{}", ev.value);
                }
                let inner = ev.value.get("value").cloned().unwrap_or(Value::Null);
                if ev.stream_id == events_sid {
                    send(&ui, &waker, NetEvent::Global(inner));
                    continue;
                }
                if Some(&ev.stream_id) == follow_sid.as_ref() {
                    let session_id = follow_session.clone().unwrap_or_default();
                    match ev.kind {
                        StreamKind::Item => {
                            send(&ui, &waker, NetEvent::FollowItem { session_id, value: inner })
                        }
                        StreamKind::End => {
                            send(&ui, &waker, NetEvent::FollowEnd { session_id })
                        }
                        StreamKind::Error => {
                            send(&ui, &waker, NetEvent::FollowError {
                                session_id,
                                error: preview(&inner, 300),
                            })
                        }
                    }
                    continue;
                }
                // 不再跟踪的旧 follow 流的尾帧：丢掉。
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                eprintln!("[dsh-shell] net: mux disconnected");
                send(&ui, &waker, NetEvent::MuxDied);
                return;
            }
        }
    }
}
