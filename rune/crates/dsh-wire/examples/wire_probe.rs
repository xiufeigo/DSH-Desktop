//! wire-probe：Rust 版 Spike 0.1 全链路验证。
//! 起 host（临时 DSH_HOME）→ 认证 → session/create → mux → session/follow →
//! session/prompt → 收集 15 秒事件，打印直方图。
//! 运行：cargo run -p dsh-wire --example wire_probe

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::{mux::StreamKind, rpc, authenticate, Mux};
use serde_json::json;
use std::time::{Duration, Instant};

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

fn main() {
    let use_real = std::env::var("DSH_PROBE_HOME").ok().as_deref() == Some("real");
    let home = std::env::temp_dir().join(format!("dsh-wire-probe-{}", std::process::id()));
    if !use_real { std::fs::create_dir_all(&home).expect("temp home"); }
    println!("[probe] home mode: {}", if use_real { "real".to_string() } else { home.display().to_string() });

    let host = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: if use_real { None } else { Some(home.to_str().expect("utf8")) },
        profile: if std::env::var("DSH_PROBE_PROFILE").as_deref().ok() == Some("desktop") { Some("desktop") } else { None },
        boot_timeout: Duration::from_secs(60),
    })
    .expect("spawn host");
    println!("[probe] host ready port={} token={}…", host.port, &host.token[..host.token.len().min(8)]);

    let cookie = authenticate(host.port, &host.token).expect("authenticate");
    println!("[probe] auth ok: {}…", &cookie[..cookie.len().min(30)]);

    let created = rpc(host.port, &cookie, "session/create", json!({"args":{"request":{}}})).expect("session/create");
    let session_id = created.get("sessionId").or_else(|| created.get("id")).and_then(|v| v.as_str()).expect("sessionId").to_string();
    println!("[probe] session created: {session_id}");

    // 模型目录探测 + 按用户要求选择 stepfun/step-5-preview
    if let Ok(catalog) = rpc(host.port, &cookie, "session/modelCatalog", json!({"args":{}})) {
        let txt = serde_json::to_string(&catalog).unwrap_or_default();
        println!("[probe] modelCatalog {} bytes: {}", txt.len(), &txt[..txt.len().min(400)]);
        if let Ok(mut f) = std::fs::File::create("wire-probe-catalog.json") {
            use std::io::Write;
            let _ = f.write_all(txt.as_bytes());
        }
    }
    match rpc(host.port, &cookie, "session/selectModel", json!({"args":{"request":{"sessionId":session_id,"provider":"stepfun","model":"step-5-preview"}}})) {
        Ok(v) => println!("[probe] selectModel stepfun/step-5-preview ok: {v}"),
        Err(e) => println!("[probe] selectModel error: {e}"),
    }

    let mux = Mux::connect(host.port, &cookie).expect("mux connect");
    let events_id = mux.open_stream("$events", dsh_wire::mux::events_payload());
    let follow_id = mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&session_id));
    println!("[probe] streams open: $events={events_id} follow={follow_id}");

    let prompt = json!({"args":{"request":{
        "requestId": format!("probe-{}", std::process::id()),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text":"Use the shell or terminal tool to run exactly this command: echo probe-test"}],
    }}});
    match rpc(host.port, &cookie, "session/prompt", prompt) {
        Ok(v) => println!("[probe] prompt accepted: {v}"),
        Err(e) => println!("[probe] prompt error (may be fine): {e}"),
    }

    let mut client_id = String::new();
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut histogram: std::collections::BTreeMap<String, u32> = Default::default();
    let mut waterfall = 0u32;
    while Instant::now() < deadline {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                // waterfall 捕获与自动应答
                let empty = json!({});
                let fval = ev.value.get("value").unwrap_or(&empty);
                if fval.get("type").and_then(|v| v.as_str()) == Some("waterfall") {
                    let event = fval.get("event").and_then(|v| v.as_str()).unwrap_or("?");
                    let event_id = fval.get("eventId").and_then(|v| v.as_str()).unwrap_or("");
                    println!("[probe] WATERFALL event={event} eventId={event_id}");
                    println!("[probe] waterfall request: {}", serde_json::to_string_pretty(fval.get("request").unwrap_or(&json!(null))).unwrap_or_default());
                    waterfall += 1;
                    if !client_id.is_empty() && !event_id.is_empty() {
                        let result = json!({"args":{"clientId":client_id,"eventId":event_id,"outcome":{"kind":"result","value":true}}});
                        match rpc(host.port, &cookie, "$events/result", result) {
                            Ok(v) => println!("[probe] waterfall answered true: {v}"),
                            Err(e) => println!("[probe] waterfall answer error: {e}"),
                        }
                    }
                }
                if fval.get("type").and_then(|v| v.as_str()) == Some("ready") {
                    if let Some(cid) = fval.get("clientId").and_then(|v| v.as_str()) {
                        client_id = cid.to_string();
                        println!("[probe] clientId={cid}");
                    }
                }
                eprintln!("[probe] recv event stream={} kind={:?}", ev.stream_id, ev.kind);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("wire-probe-frames.jsonl") { use std::io::Write; let _ = writeln!(f, "{}", serde_json::json!({"stream":ev.stream_id,"frame":ev.value})); }
                let ty = ev.value.get("type").and_then(|v| v.as_str()).unwrap_or("?");
                let name = ev.value.get("event").and_then(|v| v.as_str()).unwrap_or(ty);
                let label = match ev.kind {
                    StreamKind::Item => format!("item:{name}"),
                    StreamKind::End => "end".to_string(),
                    StreamKind::Error => format!("error:{name}"),
                };
                *histogram.entry(label).or_insert(0) += 1;
                if ty == "waterfall" {
                    waterfall += 1;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                println!("[probe] mux disconnected");
                break;
            }
        }
    }
    println!("[probe] event histogram:");
    for (k, n) in &histogram {
        println!("  {k}: {n}");
    }
    println!("[probe] waterfall frames: {waterfall}");
    println!("[probe] done");
}

use std::sync::mpsc;
