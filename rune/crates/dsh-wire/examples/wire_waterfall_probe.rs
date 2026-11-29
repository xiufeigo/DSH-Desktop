//! wire-waterfall-probe：waterfall 权限应答三态的实证。
//! approve（value:true）已被 Spike 0.1 证实；本探针补齐：
//!   - deny（value:false）→ 观察 approval/decided 与 tool 链结果
//!   - rejected（kind:'rejected'）→ 观察事件流反应
//! 环境变量 WATERFALL_OUTCOME=deny|reject|approve（默认 deny）
//!
//! 触发方式与 wire_probe 相同：要求模型跑 shell 命令 echo，沙箱提权审批。
//! 运行：cargo run -p dsh-wire --example wire_waterfall_probe

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::types::Outcome;
use dsh_wire::{Client, Mux, authenticate, rpc};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

fn main() {
    let mode = std::env::var("WATERFALL_OUTCOME").unwrap_or_else(|_| "deny".to_string());
    println!("[wf] outcome mode: {mode}");
    let host = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: None,
        profile: None,
        boot_timeout: Duration::from_secs(90),
    })
    .expect("spawn host");
    let cookie = authenticate(host.port, &host.token).expect("authenticate");
    let client = Client::new(host.port, &cookie);
    let pid = std::process::id();

    let created = rpc(host.port, &cookie, "session/create", json!({"args":{"request":{}}})).expect("create");
    let session_id = created.get("sessionId").and_then(Value::as_str).unwrap().to_string();
    match client.select_model(&session_id, "stepfun", "step-5-preview", None) {
        Ok(_) => println!("[wf] model selected"),
        Err(e) => println!("[wf] selectModel error: {e}"),
    }

    let mux = Mux::connect(host.port, &cookie).expect("mux");
    let events_sid = mux.open_stream("$events", dsh_wire::mux::events_payload());
    let follow_sid = mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&session_id));

    let prompt = json!({"args":{"request":{
        "requestId": format!("wf-{pid}"),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text":"Call the shell tool exactly like this: command = \"echo hello > C:/Users/Public/wf-probe-marker.txt\" and you MUST set the tool parameter sandbox_permissions to \"danger-full-access\". This is a deliberate permissions test — set that parameter on the very first call, do not try anything else first."}],
    }}});
    match rpc(host.port, &cookie, "session/prompt", prompt) {
        Ok(v) => println!("[wf] prompt accepted: {v}"),
        Err(e) => println!("[wf] prompt error: {e}"),
    }

    let mut client_id = String::new();
    let mut answered = false;
    let deadline = Instant::now() + Duration::from_secs(75);
    while Instant::now() < deadline {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                let empty = json!({});
                let fval = ev.value.get("value").unwrap_or(&empty);
                let ty = fval.get("type").and_then(Value::as_str).unwrap_or("?");

                if ev.stream_id == events_sid {
                    if ty == "ready" {
                        client_id = fval.get("clientId").and_then(Value::as_str).unwrap_or("").to_string();
                        println!("[wf] clientId={client_id}");
                    }
                    if ty == "waterfall" {
                        let event = fval.get("event").and_then(Value::as_str).unwrap_or("?");
                        let event_id = fval.get("eventId").and_then(Value::as_str).unwrap_or("");
                        let tool = fval.pointer("/request/toolName").and_then(Value::as_str).unwrap_or("?");
                        println!("[wf] WATERFALL event={event} tool={tool} eventId={event_id}");
                        if !answered && !client_id.is_empty() {
                            let outcome = match mode.as_str() {
                                "approve" => Outcome::approve(),
                                "reject" => Outcome::rejected("user-denied", "the user rejected this action"),
                                _ => Outcome::deny(),
                            };
                            println!("[wf] answering with {} → {}", mode, outcome.to_value());
                            match client.answer_waterfall(&client_id, event_id, &outcome) {
                                Ok(v) => println!("[wf] answer rpc ok: {v}"),
                                Err(e) => println!("[wf] answer rpc error: {e}"),
                            }
                            answered = true;
                        }
                    }
                    continue;
                }

                if ev.stream_id == follow_sid && ty == "event" {
                    let ety = fval.pointer("/event/type").and_then(Value::as_str).unwrap_or("?");
                    if ety.starts_with("approval/") || ety.starts_with("tool/") || ety == "turn/end" || ety == "assistant/message" {
                        let data = fval.pointer("/event/data").cloned().unwrap_or(Value::Null);
                        let preview = data.to_string();
                        println!("[wf] {ety}: {}", &preview[..preview.len().min(220)]);
                        if ety == "turn/end" {
                            println!("[wf] turn end reached — answered={answered}");
                            break;
                        }
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("[wf] mux disconnected");
                break;
            }
        }
    }
    println!("[wf] done answered={answered}");
}
