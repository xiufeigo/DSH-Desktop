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
    let home = std::env::temp_dir().join(format!("dsh-wire-probe-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("temp home");
    println!("[probe] temp home: {}", home.display());

    let host = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: Some(home.to_str().expect("utf8")),
        boot_timeout: Duration::from_secs(60),
    })
    .expect("spawn host");
    println!("[probe] host ready port={} token={}…", host.port, &host.token[..host.token.len().min(8)]);

    let cookie = authenticate(host.port, &host.token).expect("authenticate");
    println!("[probe] auth ok: {}…", &cookie[..cookie.len().min(30)]);

    let created = rpc(host.port, &cookie, "session/create", json!({"args":{"request":{}}})).expect("session/create");
    let session_id = created.get("sessionId").or_else(|| created.get("id")).and_then(|v| v.as_str()).expect("sessionId").to_string();
    println!("[probe] session created: {session_id}");

    let mux = Mux::connect(host.port, &cookie).expect("mux connect");
    let events_id = mux.open_stream("$events", dsh_wire::mux::events_payload());
    let follow_id = mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&session_id));
    println!("[probe] streams open: $events={events_id} follow={follow_id}");

    let prompt = json!({"args":{"request":{
        "requestId": format!("probe-{}", std::process::id()),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text":"Say hello in one word."}],
    }}});
    match rpc(host.port, &cookie, "session/prompt", prompt) {
        Ok(v) => println!("[probe] prompt accepted: {v}"),
        Err(e) => println!("[probe] prompt error (may be fine): {e}"),
    }

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut histogram: std::collections::BTreeMap<String, u32> = Default::default();
    let mut waterfall = 0u32;
    while Instant::now() < deadline {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                eprintln!("[probe] recv event stream={} kind={:?}", ev.stream_id, ev.kind);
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
