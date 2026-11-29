//! wire-page-probe：session/page 分页语义系统实证（第二轮）。
//! 已知：throughSeq 越界（> 会话 tip）报错 "past cursor N"——错误信息本身泄露 tip。
//! 本轮：beforeSeq/maxMessages 精确语义 + 链式翻页重建全量。
//! 环境变量 PAGE_PROBE_SESSION 指定会话；缺省用最早的 wire-surface-probe 标题会话。
//!
//! 运行：cargo run -p dsh-wire --example wire_page_probe

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::types::*;
use dsh_wire::{Client, authenticate, rpc};
use serde_json::{Value, json};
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

    let list = rpc(host.port, &cookie, "session/list", json!({"args":{"_request":{}}})).expect("session/list");
    let items = list.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let session_id = std::env::var("PAGE_PROBE_SESSION").ok().unwrap_or_else(|| {
        let mut cands: Vec<&Value> = items
            .iter()
            .filter(|it| it.pointer("/projections/values/title").and_then(Value::as_str).map(|t| t.contains("wire-surface-probe")).unwrap_or(false))
            .collect();
        cands.sort_by_key(|it| it.get("updatedAt").and_then(Value::as_f64).unwrap_or(0.0) as i64);
        cands.first().and_then(|it| it.get("sessionId")).and_then(Value::as_str).unwrap_or_default().to_string()
    });
    println!("session: {session_id}");

    let page = |label: &str, through: i64, before: Option<i64>, max_msgs: Option<u64>| -> Vec<u64> {
        match client.session_page(&PageRequest {
            address: SessionAddress::session(&session_id),
            through_seq: through,
            before_seq: before,
            max_messages: max_msgs,
            turn_window: None,
        }) {
            Ok(p) => {
                let seqs: Vec<u64> = p.records.iter().map(|r| r.event.seq).collect();
                let types: Vec<&str> = p.records.iter().map(|r| r.event.event_type.as_str()).collect();
                println!("{label}: n={} hasMore={} seqs={:?}", p.records.len(), p.has_more, seqs);
                println!("    types={:?}", types);
                seqs
            }
            Err(e) => {
                println!("{label}: ERROR {e}");
                vec![]
            }
        }
    };

    // tip 发现：故意越界一次，从错误信息里拿 cursor
    println!("-- tip 发现 --");
    let mut tip: i64 = -1;
    match client.session_page(&PageRequest { address: SessionAddress::session(&session_id), through_seq: 1_000_000_000, before_seq: None, max_messages: None, turn_window: None }) {
        Ok(p) => {
            println!("throughSeq=1e9 没报错？ n={}", p.records.len());
            tip = p.records.iter().map(|r| r.event.seq).max().unwrap_or(0) as i64;
        }
        Err(e) => {
            let msg = e.to_string();
            println!("expected error: {msg}");
            if let Some(pos) = msg.find("past cursor ") {
                tip = msg[pos + "past cursor ".len()..].trim().parse().unwrap_or(-1);
            }
        }
    }
    println!("tip = {tip}");
    if tip < 0 {
        println!("no tip — abort");
        return;
    }

    println!("\n-- 全量基准 --");
    let full = page("throughSeq=tip", tip, None, None);

    println!("\n-- beforeSeq 语义 --");
    page("beforeSeq=6", tip, Some(6), None);
    page("beforeSeq=6,maxMessages=1", tip, Some(6), Some(1));
    page("beforeSeq=6,maxMessages=2", tip, Some(6), Some(2));
    page("beforeSeq=0", tip, Some(0), None);
    page("throughSeq=10,beforeSeq=6", 10, Some(6), None);
    page("throughSeq=4,beforeSeq=6", 4, Some(6), None);

    println!("\n-- maxMessages 计数对象 --");
    for n in [1u64, 2, 3] {
        page(&format!("maxMessages={n}"), tip, None, Some(n));
    }

    println!("\n-- 链式翻页重建 --");
    let mut chain: Vec<u64> = vec![];
    let mut before = tip + 1; // 初始：拿含 tip 的最后一页
    for hop in 0..12 {
        let seqs = page(&format!("hop{hop} beforeSeq={before} maxMessages=1"), tip, Some(before), Some(1));
        if seqs.is_empty() {
            println!("  hop{hop}: empty — chain end");
            break;
        }
        let oldest = *seqs.first().unwrap() as i64;
        chain.splice(0..0, seqs.iter().cloned());
        if oldest == 0 {
            println!("  reached seq 0");
            break;
        }
        before = oldest;
    }
    chain.sort_unstable();
    chain.dedup();
    println!("chain  = {:?}", chain);
    println!("full   = {:?}", full);
    println!("chain covers full: {}", chain == full);

    println!("\ndone");
}
