//! wire-codegen-probe：gen_proto 生成类型对真实 host 的端到端验证。
//! 用生成的 typed fns 走一遍 create → prompt → page，验证：
//! 1. 生成类型序列化出的 payload 被服务端接受（形状正确）
//! 2. 真实响应能反序列化进生成类型（schema 与实际一致）
//! 3. 与手写类型结果一致性抽查
//!
//! 运行：cargo run -p dsh-wire --example wire_codegen_probe

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::gen_proto::*;
use dsh_wire::{Client, authenticate};
use serde_json::json;
use std::time::Duration;

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

fn main() {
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

    // 1. 生成的 session_create：全空请求 + 带 cwd 请求
    println!("== generated session_create ==");
    let req = SessionCreateRequest { agent_preset: None, cwd: None, session_id: None, workspace_id: None };
    // 序列化形状检查：全 None 应产生 {}
    let wire = serde_json::to_value(&req).unwrap();
    println!("empty request serializes to: {wire}");
    assert_eq!(wire, json!({}), "全 None 字段应全部 skip");
    match session_create(&client, &req) {
        Ok(res) => {
            println!("create ok: sessionId={} agentPreset={:?}", res.session_id, res.agent_preset);
            let session_id = res.session_id.clone();

            // 2. 生成的 session_prompt
            println!("\n== generated session_prompt ==");
            let prompt = SessionPromptRequest {
                client_time_zone: None,
                content: vec![SessionPromptRequestContentItem::Text { text: format!("codegen probe {pid}: reply with just ok") }],
                mode: SessionPromptRequestMode::Queue,
                request_id: format!("codegen-{pid}"),
                session_id: session_id.clone(),
            };
            let wire_prompt = serde_json::to_value(&prompt).unwrap();
            println!("prompt serializes to: {}", &wire_prompt.to_string()[..wire_prompt.to_string().len().min(220)]);
            match session_prompt(&client, &prompt) {
                Ok(res) => println!("prompt accepted={}", res.accepted),
                Err(e) => println!("prompt ERROR: {e}"),
            }

            // 等一会让事件落盘
            std::thread::sleep(Duration::from_secs(12));

            // 3. 生成的 session_page：先越界拿 tip，再翻页
            println!("\n== generated session_page ==");
            let probe = SessionPageRequest {
                address: SessionPageRequestAddress::Session { session_id: session_id.clone() },
                before_seq: None,
                max_messages: None,
                through_seq: 1_000_000_000,
                turn_window: None,
            };
            let mut tip = -1i64;
            if let Err(e) = session_page(&client, &probe) {
                let msg = e.to_string();
                if let Some(pos) = msg.find("past cursor ") {
                    tip = msg[pos + "past cursor ".len()..].trim().parse().unwrap_or(-1);
                }
                println!("tip discovery via error: tip={tip}");
            }
            if tip >= 0 {
                let page_req = SessionPageRequest {
                    address: SessionPageRequestAddress::Session { session_id: session_id.clone() },
                    before_seq: None,
                    max_messages: Some(1),
                    through_seq: tip,
                    turn_window: None,
                };
                match session_page(&client, &page_req) {
                    Ok(page) => {
                        println!("page: records={} hasMore={}", page.records.len(), page.has_more);
                        for rec in page.records.iter().take(4) {
                            println!("  seq={} type={} time={} data-len={}", rec.event.seq, rec.event.type_, rec.event.time, rec.event.data.to_string().len());
                        }
                        // 与手写类型对比：同参数跑一遍 types::PageRequest
                        let manual = client
                            .session_page(&dsh_wire::types::PageRequest {
                                address: dsh_wire::types::SessionAddress::session(&session_id),
                                through_seq: tip,
                                before_seq: None,
                                max_messages: Some(1),
                                turn_window: None,
                            })
                            .expect("manual page");
                        let gen_seqs: Vec<i64> = page.records.iter().map(|r| r.event.seq).collect();
                        let man_seqs: Vec<u64> = manual.records.iter().map(|r| r.event.seq).collect();
                        println!("generated seqs={:?} manual seqs={:?} equal={}", gen_seqs, man_seqs, gen_seqs.iter().map(|s| *s as u64).collect::<Vec<_>>() == man_seqs);
                    }
                    Err(e) => println!("page ERROR: {e}"),
                }
            } else {
                println!("no prompt events yet (model slow?) — page skipped");
            }
        }
        Err(e) => println!("create ERROR: {e}"),
    }
    println!("\ndone");
}
