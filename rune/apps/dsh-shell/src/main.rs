//! dsh-shell — DeepSeek Harness 的 Rune 原生桌面客户端，Phase-1 垂直切片。
//! 后台线程起 host sidecar（真实 home）→ 认证 → mux + $events → session/list；
//! 会话时间线由 session/follow 事件流折叠而成；底部 composer 回车提交 prompt。
//! 运行：cargo run -p dsh-shell；快照：-- --snap slice.png [--scene demo]；
//! 冒烟：DSH_SHELL_SMOKE=1 或 -- --smoke（自动建会话 + 一条罐头 prompt）。

#![forbid(unsafe_code)]

mod net;
mod reduce;

use net::{Cmd, NetEvent, SessionInfo};
use reduce::{RowKind, Timeline};
use rune::tok::{self, type_};
use rune::{
    App, AppSpec, Color, Cx, El, ScrollSpec, TextEdit, Tx, Waker, col, el, row, spacer, text,
    text_input,
};
use std::sync::mpsc;
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Conn {
    Booting,
    Ready(u16),
    Failed(String),
}

struct State {
    input: TextEdit,
    conn: Conn,
    sessions: Vec<SessionInfo>,
    selected: Option<String>,
    timeline: Timeline,
    global_events: u64,
    host: Option<dsh_host::HostProcess>,
    smoke: bool,
    ui_rx: mpsc::Receiver<NetEvent>,
    ui_tx: mpsc::Sender<NetEvent>,
    cmd_tx: mpsc::Sender<Cmd>,
    cmd_rx: Option<mpsc::Receiver<Cmd>>,
}

fn smoke_enabled() -> bool {
    std::env::var("DSH_SHELL_SMOKE").is_ok_and(|v| v != "0")
        || rune::extra_args().iter().any(|a| a == "--smoke")
}

impl State {
    fn new() -> State {
        let (ui_tx, ui_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        State {
            input: TextEdit::new(""),
            conn: Conn::Booting,
            sessions: Vec::new(),
            selected: None,
            timeline: Timeline::default(),
            global_events: 0,
            host: None,
            smoke: smoke_enabled(),
            ui_rx,
            ui_tx,
            cmd_tx,
            cmd_rx: Some(cmd_rx),
        }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn select_session(&mut self, id: String) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected = Some(id.clone());
        self.timeline.clear();
        self.send(Cmd::Follow(id));
    }

    fn submit_prompt(&mut self) {
        let text = self.input.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(session_id) = self.selected.clone() else {
            self.timeline.rows.push(reduce::Row::new(
                RowKind::Error,
                "未选择会话：先点左侧会话或「+ 新会话」",
            ));
            return;
        };
        self.input.clear();
        self.send(Cmd::Prompt { session_id, text });
    }
}

fn setup(s: &mut State, waker: Waker) {
    if rune::is_headless() {
        eprintln!("[dsh-shell] headless: net thread skipped");
        return;
    }
    let Some(cmd_rx) = s.cmd_rx.take() else { return };
    let ui_tx = s.ui_tx.clone();
    let smoke = s.smoke;
    thread::spawn(move || net::run(ui_tx, cmd_rx, waker, smoke));
}

fn poll(s: &mut State, _clock: f64, _tx: &mut Tx) -> bool {
    let mut changed = false;
    while let Ok(ev) = s.ui_rx.try_recv() {
        changed = true;
        match ev {
            NetEvent::Booted { port, host } => {
                eprintln!("[dsh-shell] ui: booted port={port}");
                s.conn = Conn::Ready(port);
                s.host = Some(host);
            }
            NetEvent::BootFailed(e) => {
                s.conn = Conn::Failed(e);
            }
            NetEvent::MuxReady => {}
            NetEvent::Sessions(list) => {
                s.sessions = list;
                // 还没选中任何会话时自动选第一个，让首屏有内容。
                // smoke/follow 模式下不自动选：脚本化选择有自己的 follow 流，
                // 自动选会触发 Follow 命令把它 cancel 掉（实证竞态 ×2）。
                let scripted = s.smoke || std::env::var("DSH_SHELL_FOLLOW").is_ok();
                if s.selected.is_none()
                    && !scripted
                    && let Some(first) = s.sessions.first()
                {
                    let id = first.id.clone();
                    s.select_session(id);
                }
            }
            NetEvent::SessionCreated(id) => {
                eprintln!("[dsh-shell] ui: session created {id}");
                s.selected = Some(id.clone());
                s.timeline.clear();
                s.send(Cmd::RefreshSessions);
            }
            NetEvent::FollowItem { session_id, value } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.timeline.fold(&value);
                }
            }
            NetEvent::FollowEnd { session_id } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.timeline.rows.push(reduce::Row::new(RowKind::Log, "follow 流结束"));
                }
            }
            NetEvent::FollowError { session_id, error } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.timeline
                        .rows
                        .push(reduce::Row::new(RowKind::Error, format!("follow 流错误: {error}")));
                }
            }
            NetEvent::Global(value) => {
                s.global_events += 1;
                let ty = value.get("type").and_then(|t| t.as_str()).unwrap_or("?");
                if ty == "ready" {
                    eprintln!("[dsh-shell] lifecycle: events-ready {}", net::preview(&value, 160));
                }
            }
            NetEvent::PromptResult { session_id, result } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    match result {
                        Ok(_) => {}
                        Err(e) => s
                            .timeline
                            .rows
                            .push(reduce::Row::new(RowKind::Error, format!("prompt 被拒: {e}"))),
                    }
                }
            }
            NetEvent::Error(e) => {
                s.timeline.rows.push(reduce::Row::new(RowKind::Error, e));
            }
            NetEvent::MuxDied => {
                s.conn = Conn::Failed("mux 连接断开".into());
            }
        }
    }
    changed
}

fn conn_label(s: &State) -> String {
    match &s.conn {
        Conn::Booting => "连接 host 中…".to_string(),
        Conn::Ready(port) => format!("已连接 · 127.0.0.1:{port}"),
        Conn::Failed(e) => format!("连接失败: {e}"),
    }
}

fn chip<'a>(key: &'static str, label: &'static str, accent: bool) -> El {
    let t = tok::theme(true);
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(26.0)
        .px(10.0)
        .radius(6.0)
        .center_y()
        .fill(if accent { tok::accent(0, true).alpha(0.85) } else { t.control_off.alpha(0.75) })
        .child(text(label).font(type_::LABEL).color(if accent { Color::WHITE } else { t.text }))
}

fn session_row(s: &State, info: &SessionInfo, index: usize) -> El {
    let t = tok::theme(true);
    let on = s.selected.as_deref() == Some(info.id.as_str());
    let title = if info.title.is_empty() {
        format!("会话 {}", &info.id[..info.id.len().min(8)])
    } else {
        info.title.clone()
    };
    let id = info.id.clone();
    row()
        .key(format!("session-{index}"))
        .role("button")
        .label(title.clone())
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .fill(if on { tok::accent(0, true).alpha(0.85) } else { Color::TRANSPARENT })
        .child(
            col()
                .grow(1.0)
                .gap(1.0)
                .min_w(0.0)
                .child(
                    text(title)
                        .font(type_::BODY)
                        .color(if on { Color::WHITE } else { t.text })
                        .truncate(),
                )
                .child(
                    text(format!("#{}", &info.id[..info.id.len().min(12)]))
                        .font(type_::LABEL)
                        .color(if on { Color::WHITE.alpha(0.7) } else { t.text_secondary.alpha(0.7) }),
                ),
        )
        .on_press(move |s: &mut State| s.select_session(id.clone()))
}

fn timeline_row(i: usize, r: &reduce::Row) -> El {
    let t = tok::theme(true);
    let accent = tok::accent(0, true);
    let (label, color, fill) = match r.kind {
        RowKind::User => ("你", t.text, accent.alpha(0.18)),
        RowKind::Assistant => ("dsh", t.text, t.control_off.alpha(0.35)),
        RowKind::Reasoning => ("思考", t.text_secondary, Color::TRANSPARENT),
        RowKind::System => ("系统", t.text_secondary, Color::TRANSPARENT),
        RowKind::Tool => ("工具", tok::accent(4, true), Color::TRANSPARENT),
        RowKind::Error => ("错误", tok::accent(2, true), Color::TRANSPARENT),
        RowKind::Boundary => ("", t.text_secondary.alpha(0.8), Color::TRANSPARENT),
        RowKind::Log => ("·", t.text_secondary.alpha(0.75), Color::TRANSPARENT),
    };
    if r.kind == RowKind::Boundary {
        return row()
            .key(format!("tl-{i}"))
            .w_full()
            .py(4.0)
            .center_y()
            .child(el().h(1.0).grow(1.0).fill(t.separator))
            .child(text(r.text.clone()).font(type_::LABEL).color(color).px(8.0))
            .child(el().h(1.0).grow(1.0).fill(t.separator));
    }
    let font = match r.kind {
        RowKind::Log | RowKind::Reasoning | RowKind::Tool => type_::LABEL.lh(17.0),
        _ => type_::BODY.lh(20.0),
    };
    // 思维链很长，切片里截断显示（原文在 capture/日志里）。
    let body = if r.kind == RowKind::Reasoning && r.text.len() > 500 {
        format!("{}…（思考链共 {} 字符，截断显示）", &r.text[..500], r.text.len())
    } else {
        r.text.clone()
    };
    row()
        .key(format!("tl-{i}"))
        .w_full()
        .py(3.0)
        .gap(8.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w(28.0),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .radius(8.0)
                .px(10.0)
                .py(6.0)
                .fill(fill)
                .child(text(body).font(font).color(color).selectable(true).w_full().wrap()),
        )
}

fn sidebar(s: &State) -> El {
    let t = tok::theme(true);
    let mut list = col().w_full().px(8.0).py(6.0).gap(2.0);
    for (i, info) in s.sessions.iter().enumerate() {
        list = list.child(session_row(s, info, i));
    }
    if s.sessions.is_empty() {
        list = list.child(
            text(if matches!(s.conn, Conn::Ready(_)) { "没有会话" } else { "加载中…" })
                .font(type_::LABEL)
                .color(t.text_secondary)
                .px(4.0)
                .py(6.0),
        );
    }
    col()
        .w(230.0)
        .h_full()
        .fill(t.card)
        .child(
            row()
                .w_full()
                .h(44.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .child(text("会话").font(type_::TITLE).color(t.text))
                .child(spacer())
                .child(
                    chip("refresh", "刷新", false)
                        .on_press(|s: &mut State| s.send(Cmd::RefreshSessions)),
                )
                .child(
                    chip("new-session", "+ 新会话", true)
                        .on_press(|s: &mut State| s.send(Cmd::CreateSession)),
                ),
        )
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(
            col()
                .key("session-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        )
}

fn main_area(s: &State) -> El {
    let t = tok::theme(true);
    let title = if !s.timeline.title.is_empty() {
        s.timeline.title.clone()
    } else if let Some(id) = &s.selected {
        format!("会话 {}", &id[..id.len().min(12)])
    } else {
        "未选择会话".to_string()
    };

    let mut rows_el = col().w_full().px(12.0).py(10.0).gap(4.0);
    for (i, r) in s.timeline.rows.iter().enumerate() {
        rows_el = rows_el.child(timeline_row(i, r));
    }
    if s.timeline.rows.is_empty() {
        rows_el = rows_el.child(
            text(if s.selected.is_some() {
                "等待事件…（snapshot 或 prompt 响应会出现在这里）"
            } else {
                "选择左侧会话，或点「+ 新会话」开始"
            })
            .font(type_::BODY)
            .color(t.text_secondary)
            .py(8.0),
        );
    }

    let timeline = col()
        .key("timeline-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .child(rows_el);

    let field = text_input(&s.input, type_::BODY.lh(22.0))
        .key("composer")
        .label("输入消息")
        .grow(1.0)
        .color(t.text)
        .placeholder("输入消息，Enter 发送，Shift+Enter 换行…", t.text_secondary)
        .on_edit(|s: &mut State| &mut s.input)
        .on_submit(|s: &mut State, _tx| s.submit_prompt());

    let composer = row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .center_y()
        .child(field)
        .child(chip("send", "发送", true).on_press(|s: &mut State| s.submit_prompt()));

    let status = format!(
        "{} · {} 个全局事件{}",
        conn_label(s),
        s.global_events,
        if s.smoke { " · smoke" } else { "" },
    );

    col()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .child(
            row()
                .w_full()
                .h(44.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .child(text(title).font(type_::TITLE).color(t.text).truncate())
                .child(spacer())
                .child(text(status).font(type_::LABEL).color(t.text_secondary)),
        )
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(timeline)
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(composer)
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = tok::theme(true);
    col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(sidebar(s))
                .child(el().w(1.0).h_full().fill(t.separator))
                .child(main_area(s)),
        )
}

/// 回放 smoke 捕获的真实帧（%TEMP%/dsh-shell-capture.jsonl 里 follow 流的 item），
/// 让 headless 快照渲染出与 live 完全一致的时间线，供端到端核对。
fn replay_scene(s: &mut State) {
    s.conn = Conn::Ready(65278);
    s.sessions = vec![
        SessionInfo { id: "session-82fa844f-dc88-45b5-a135-78a9eb08ffd3".into(), title: "Count from 1 to 30".into() },
        SessionInfo { id: "session-207516fa-99f6-44da-9b09-50c9d2864eb4".into(), title: "Ocean essay writing request".into() },
    ];
    s.selected = Some("session-82fa844f-dc88-45b5-a135-78a9eb08ffd3".into());
    let path = std::env::temp_dir().join("dsh-shell-capture.jsonl");
    let Ok(text) = std::fs::read_to_string(&path) else {
        s.timeline.rows.push(reduce::Row::new(RowKind::Error, format!("无 capture 文件: {}", path.display())));
        return;
    };
    for line in text.lines() {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if frame.get("streamId").and_then(serde_json::Value::as_str) != Some("s2") {
            continue;
        }
        if frame.get("type").and_then(serde_json::Value::as_str) != Some("item") {
            continue;
        }
        if let Some(value) = frame.get("value") {
            s.timeline.fold(value);
        }
    }
}

fn demo_scene(s: &mut State) {
    s.conn = Conn::Ready(57760);
    s.sessions = vec![
        SessionInfo { id: "01JZX4A1demo0001".into(), title: "重构 wire 客户端".into() },
        SessionInfo { id: "01JZX4A1demo0002".into(), title: "Rust 里怎么写状态机".into() },
        SessionInfo { id: "01JZX4A1demo0003".into(), title: String::new() },
    ];
    s.selected = Some("01JZX4A1demo0001".into());
    s.timeline.title = "重构 wire 客户端".into();
    let r = &mut s.timeline.rows;
    r.push(reduce::Row::new(RowKind::System, "会话已创建，模型 deepseek-chat"));
    r.push(reduce::Row::new(RowKind::User, "帮我把这个 RPC 客户端改成复用连接"));
    r.push(reduce::Row::new(
        RowKind::Assistant,
        "好的。当前 `rpc` 每次新建 TCP 连接，开销在 loopback 上大约 1-2ms。\n\n建议改成 keep-alive 复用：",
    ));
    r.push(reduce::Row::new(RowKind::Boundary, "— turn 结束 (seq 12) —"));
    r.push(reduce::Row::new(RowKind::Reasoning, "用户想要复用连接。先看看 http.rs 里现在怎么写的……"));
    r.push(reduce::Row::new(RowKind::Tool, "→ read  src/http.rs"));
    r.push(reduce::Row::new(RowKind::Tool, "← pub fn get(port: u16, path: &str) -> …"));
    r.push(reduce::Row::new(RowKind::User, "先别改，列出要动的文件就行"));
    r.push(reduce::Row::new(
        RowKind::Assistant,
        "涉及三个文件：\n1. `src/http.rs` — 连接池\n2. `src/lib.rs` — rpc 签名\n3. `src/mux.rs` — 复用同一 Connector",
    ));
    r.push(reduce::Row::new(RowKind::Error, "api-session/error: rate limited, retrying"));
}

fn main() {
    env_logger_init();
    let spec = AppSpec::<State> {
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[("demo", demo_scene), ("replay", replay_scene)],
        ..AppSpec::new("dsh — DeepSeek Harness", (1100.0, 760.0), State::new, view)
    };
    App::new(spec)
        .on_close(|s: &mut State, _tx| {
            // Drop HostProcess → 杀 sidecar 子进程树。
            s.host = None;
            s.send(Cmd::Shutdown);
        })
        .run();
}

fn env_logger_init() {
    eprintln!(
        "[dsh-shell] starting{}",
        if smoke_enabled() { " (smoke mode)" } else { "" }
    );
}
