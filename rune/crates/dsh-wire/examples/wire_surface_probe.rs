//! wire-surface-probe：Phase 2 端点面的实证探针。
//! 起 host（真实 home）→ 认证 → 逐一实证类型化 helper 的 wire 形状：
//! modelCatalog / skills/list / session/rename / search / page（分页语义）/ fork /
//! cancel / selectModel / workspace create+rename+delete+follow baseline / $events/result 可达性 /
//! mux 终止事件（host 死亡检测）。
//!
//! 运行：cargo run -p dsh-wire --example wire_surface_probe
//! 输出：stdout 逐步结论 + wire-surface-probe-out.jsonl 原始证据。

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::types::*;
use dsh_wire::{Client, Mux, authenticate, rpc};
use serde_json::{Value, json};
use std::io::Write;
use std::time::{Duration, Instant};

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

struct Evidence(std::fs::File);
impl Evidence {
    fn record(&mut self, step: &str, data: Value) {
        let _ = writeln!(self.0, "{}", json!({"step": step, "data": data}));
    }
}

fn main() {
    let mut ev = Evidence(std::fs::File::create("wire-surface-probe-out.jsonl").expect("evidence file"));
    let pid = std::process::id();
    let token_str = format!("probe-xkcd-{pid}");

    println!("== boot ==");
    let mut host = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: None, // 真实 home（用户授权）
        profile: None,
        boot_timeout: Duration::from_secs(90),
    })
    .expect("spawn host");
    let alive = host.is_alive();
    println!("host ready port={} alive={}", host.port, alive);
    let cookie = authenticate(host.port, &host.token).expect("authenticate");
    let client = Client::new(host.port, &cookie);

    // ---------- 1. modelCatalog（类型化） ----------
    println!("\n== session/modelCatalog ==");
    match client.model_catalog() {
        Ok(cat) => {
            println!("default: {}/{} effort={:?}", cat.default.provider, cat.default.model, cat.default.reasoning_effort);
            println!("routableProviders: {:?}", cat.routable_providers);
            println!("groups: {} failures: {}", cat.groups.len(), cat.failures.len());
            for g in &cat.groups {
                println!("  group {} '{}': {} models", g.id, g.name, g.models.len());
            }
            for f in &cat.failures {
                println!("  failure {} '{}': {}", f.id, f.name, &f.message[..f.message.len().min(80)]);
            }
            ev.record("modelCatalog", serde_json::to_value(&cat).unwrap());
        }
        Err(e) => println!("ERROR: {e}"),
    }

    // ---------- 2. session/list 形状（raw，看分页字段） ----------
    println!("\n== session/list 形状 ==");
    match rpc(host.port, &cookie, "session/list", json!({"args":{"_request":{}}})) {
        Ok(v) => {
            let items = v.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            println!("items: {} | top-level keys: {:?}", items.len(), v.as_object().map(|o| o.keys().collect::<Vec<_>>()));
            if let Some(first) = items.first() {
                println!("first item keys: {:?}", first.as_object().map(|o| o.keys().collect::<Vec<_>>()));
            }
            ev.record("session-list-shape", v.clone());
        }
        Err(e) => println!("ERROR: {e}"),
    }

    // ---------- 3. 建会话 + rename ----------
    println!("\n== session/create + rename ==");
    let created = rpc(host.port, &cookie, "session/create", json!({"args":{"request":{}}})).expect("session/create");
    let session_id = created.get("sessionId").and_then(Value::as_str).expect("sessionId").to_string();
    println!("created session: {session_id}");
    let title = format!("wire-surface-probe-{pid}");
    match client.session_rename(&session_id, &title) {
        Ok(r) => {
            println!("rename ok: title={} seq={}", r.title, r.seq);
            ev.record("rename", serde_json::to_value(&r).unwrap());
        }
        Err(e) => println!("rename ERROR: {e}"),
    }

    // ---------- 4. skills/list ----------
    println!("\n== skills/list ==");
    match client.skills_list(&session_id) {
        Ok(r) => {
            println!("skills: {}", r.skills.len());
            for s in r.skills.iter().take(8) {
                println!("  {} invocable={} path={:?} desc={}", s.name, s.model_invocable, s.path, &s.description[..s.description.len().min(60)]);
            }
            ev.record("skills", serde_json::to_value(&r).unwrap());
        }
        Err(e) => println!("ERROR: {e}"),
    }

    // ---------- 5. selectModel ----------
    println!("\n== session/selectModel ==");
    match client.select_model(&session_id, "stepfun", "step-5-preview", None) {
        Ok(r) => println!("selected: {}/{} effort={:?}", r.selected.provider, r.selected.model, r.selected.reasoning_effort),
        Err(e) => println!("ERROR: {e}"),
    }
    // 错误路径：未配置的 provider
    match client.select_model(&session_id, "nonexistent-provider", "x", None) {
        Ok(r) => println!("unexpected ok: {:?}", r.selected.provider),
        Err(e) => println!("expected error path: {e}"),
    }

    // ---------- 6. mux + follow + prompt（为 page/search 准备历史） ----------
    println!("\n== prompt 生成历史 ==");
    let mux = Mux::connect(host.port, &cookie).expect("mux connect");
    let follow_sid = mux.open_stream("session/follow", dsh_wire::mux::follow_payload(&session_id));
    let prompt = json!({"args":{"request":{
        "requestId": format!("surface-{pid}"),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text": format!("Reply with exactly this token and nothing else: {token_str}")}],
    }}});
    match rpc(host.port, &cookie, "session/prompt", prompt) {
        Ok(v) => println!("prompt accepted: {v}"),
        Err(e) => println!("prompt ERROR: {e}"),
    }

    // 收集 follow 流：snapshot 形状 + 事件直到 turn/end
    let mut snapshot_shape = Value::Null;
    let mut max_seq = 0u64;
    let mut turn_done = false;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && !turn_done {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                if ev.stream_id != follow_sid {
                    continue;
                }
                let empty = json!({});
                let fval = ev.value.get("value").unwrap_or(&empty);
                if fval.get("type").and_then(Value::as_str) == Some("snapshot") {
                    snapshot_shape = fval.clone();
                    println!("snapshot keys: {:?}", fval.as_object().map(|o| o.keys().collect::<Vec<_>>()));
                    println!("  hasMore={:?} cursor={:?} records={}", fval.get("hasMore"), fval.get("cursor"), fval.get("records").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0));
                }
                if fval.get("type").and_then(Value::as_str) == Some("event") {
                    let seq = fval.pointer("/event/seq").and_then(Value::as_u64).unwrap_or(0);
                    max_seq = max_seq.max(seq);
                    let ty = fval.pointer("/event/type").and_then(Value::as_str).unwrap_or("?");
                    if ty == "turn/end" {
                        turn_done = true;
                        println!("turn/end at seq {seq}");
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("mux disconnected during prompt phase!");
                break;
            }
        }
    }
    ev.record("follow-snapshot", snapshot_shape.clone());
    println!("max seq observed: {max_seq}");

    // ---------- 7. session/page 分页语义调查 ----------
    println!("\n== session/page 语义 ==");
    let probe_page = |label: &str, req: PageRequest, ev: &mut Evidence| {
        let wire = serde_json::to_value(&req).unwrap();
        match client.session_page(&req) {
            Ok(page) => {
                let seqs: Vec<u64> = page.records.iter().map(|r| r.event.seq).collect();
                println!(
                    "{label}: records={} hasMore={} seqs={}{}",
                    page.records.len(),
                    page.has_more,
                    seqs.iter().take(3).map(|s| s.to_string()).collect::<Vec<_>>().join(","),
                    if seqs.len() > 3 { format!("…{} (last {})", seqs.len(), seqs.last().unwrap_or(&0)) } else { String::new() }
                );
                let types: Vec<&str> = page.records.iter().map(|r| r.event.event_type.as_str()).collect();
                println!("   types: {:?}", types);
                ev.record(&format!("page-{label}"), json!({"request": wire, "recordCount": page.records.len(), "hasMore": page.has_more, "seqs": seqs, "types": types}));
                Some(page)
            }
            Err(e) => {
                println!("{label}: ERROR {e}");
                ev.record(&format!("page-{label}"), json!({"request": wire, "error": e.to_string()}));
                None
            }
        }
    };

    let addr = || SessionAddress::session(&session_id);
    if max_seq > 0 {
        probe_page(
            "throughSeq=max",
            PageRequest { address: addr(), through_seq: max_seq as i64, before_seq: None, max_messages: None, turn_window: None },
            &mut ev,
        );
        probe_page(
            "throughSeq=max,maxMessages=2",
            PageRequest { address: addr(), through_seq: max_seq as i64, before_seq: None, max_messages: Some(2), turn_window: None },
            &mut ev,
        );
        probe_page(
            "throughSeq=1",
            PageRequest { address: addr(), through_seq: 1, before_seq: None, max_messages: None, turn_window: None },
            &mut ev,
        );
        probe_page(
            "throughSeq=max,beforeSeq=1",
            PageRequest { address: addr(), through_seq: max_seq as i64, before_seq: Some(1), max_messages: None, turn_window: None },
            &mut ev,
        );
        // turnWindow 形状
        probe_page(
            "throughSeq=max,turnWindow",
            PageRequest { address: addr(), through_seq: max_seq as i64, before_seq: None, max_messages: None, turn_window: Some(TurnWindow { min_messages: 1, min_turns: 1 }) },
            &mut ev,
        );
    } else {
        println!("no events observed — page probes skipped (prompt 未成功？) ");
    }

    // ---------- 8. session/search ----------
    println!("\n== session/search ==");
    for query in [token_str.as_str(), "the"] {
        match client.session_search(query) {
            Ok(r) => {
                println!("query {query:?}: items={} hasMore={}", r.items.len(), r.has_more);
                for item in r.items.iter().take(3) {
                    println!("  {} snippet={}", item.session_id, &item.snippet[..item.snippet.len().min(100)].replace('\n', " "));
                }
                ev.record(&format!("search-{query}"), serde_json::to_value(&r).unwrap());
            }
            Err(e) => println!("query {query:?}: ERROR {e}"),
        }
    }

    // ---------- 9. session/fork ----------
    println!("\n== session/fork ==");
    match client.session_fork(&session_id, None) {
        Ok(r) => {
            println!("fork (full): new sessionId={}", r.session_id);
            ev.record("fork-full", serde_json::to_value(&r).unwrap());
            // fork 出的会话应该出现在 search/list 里；这里直接再 cancel 它测试 cancel
            println!("== session/cancel（对 idle fork） ==");
            match client.session_cancel(&r.session_id) {
                Ok(accepted) => println!("cancel idle fork: accepted={accepted}"),
                Err(e) => println!("cancel ERROR: {e}"),
            }
        }
        Err(e) => println!("fork ERROR: {e}"),
    }
    if max_seq > 1 {
        match client.session_fork(&session_id, Some(1)) {
            Ok(r) => {
                println!("fork atSeq=1: new sessionId={}", r.session_id);
                ev.record("fork-atseq", serde_json::to_value(&r).unwrap());
            }
            Err(e) => println!("fork atSeq ERROR: {e}"),
        }
    }
    // 错误路径：不存在的会话
    match client.session_fork("nonexistent-session-id", None) {
        Ok(r) => println!("unexpected fork ok: {}", r.session_id),
        Err(e) => println!("expected fork error path: {e}"),
    }

    // ---------- 10. workspace create/rename/delete + follow baseline ----------
    println!("\n== workspace/follow baseline + CRUD ==");
    let ws_sid = mux.open_stream("workspace/follow", Client::workspace_follow_payload());
    let mut baseline: Option<WorkspaceBaseline> = None;
    let mut ws_events: Vec<String> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && baseline.is_none() {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(mev) => {
                if mev.stream_id != ws_sid {
                    continue;
                }
                let empty = json!({});
                let fval = mev.value.get("value").unwrap_or(&empty);
                match Client::parse_workspace_event(fval) {
                    Ok(WorkspaceEvent::Baseline { value }) => {
                        println!("baseline: {} workspaces, archived={}, pinned={}", value.items.len(), value.archived_session_ids.len(), value.pinned_session_ids.len());
                        for w in value.items.iter().take(5) {
                            println!("  {} '{}' path={} sessions={}", w.workspace_id, w.title, w.path, w.session_ids.len());
                        }
                        ev.record("workspace-baseline", serde_json::to_value(&value).unwrap());
                        baseline = Some(value);
                    }
                    Ok(other) => {
                        ws_events.push(format!("{other:?}"));
                        println!("workspace event (pre-baseline): {}", &ws_events.last().unwrap()[..ws_events.last().unwrap().len().min(120)]);
                    }
                    Err(e) => {
                        println!("unparsed workspace frame: {e} raw={}", &fval.to_string()[..fval.to_string().len().min(200)]);
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    // create → 应触发 upsert；重复 create 验证幂等；rename；delete 清理
    let ws_path = std::env::temp_dir().join(format!("dsh-ws-probe-{pid}")).to_string_lossy().to_string();
    std::fs::create_dir_all(&ws_path).ok();
    match client.workspace_create(&ws_path) {
        Ok(r) => {
            println!("workspace_create #1: id={} title={} created={}", r.workspace.workspace_id, r.workspace.title, r.created);
            ev.record("workspace-create-1", serde_json::to_value(&r).unwrap());
            let wid = r.workspace.workspace_id.clone();
            match client.workspace_create(&ws_path) {
                Ok(r2) => println!("workspace_create #2 (幂等?): created={} sameId={}", r2.created, r2.workspace.workspace_id == wid),
                Err(e) => println!("create #2 ERROR: {e}"),
            }
            match client.workspace_rename(&wid, &format!("probe-ws-{pid}")) {
                Ok(r3) => println!("workspace_rename: title={}", r3.workspace.title),
                Err(e) => println!("rename ERROR: {e}"),
            }
            // 收一会 upsert/rename 事件
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                match mux.rx.recv_timeout(Duration::from_millis(300)) {
                    Ok(mev) => {
                        if mev.stream_id == ws_sid {
                            let empty = json!({});
                            let fval = mev.value.get("value").unwrap_or(&empty);
                            if let Ok(evt) = Client::parse_workspace_event(fval) {
                                println!("workspace stream event: {:?}", format!("{evt:?}")[..format!("{evt:?}").len().min(130)].to_string());
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            match client.workspace_delete(&wid) {
                Ok(deleted) => println!("workspace_delete: deleted={deleted}"),
                Err(e) => println!("delete ERROR: {e}"),
            }
        }
        Err(e) => println!("workspace_create ERROR: {e}"),
    }

    // ---------- 11. $events/result 可达性（bogus id 错误路径） ----------
    println!("\n== $events/result 错误路径 ==");
    match client.answer_waterfall("bogus-client", "bogus-event", &Outcome::approve()) {
        Ok(v) => println!("unexpected ok: {v}"),
        Err(e) => println!("answer error (证明可达): {e}"),
    }

    // ---------- 12. host 死亡 → mux 终止事件 ----------
    println!("\n== host 死亡 → mux 终止事件 ==");
    drop(host); // kill host
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut terminal_seen = false;
    while Instant::now() < deadline {
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                let ty = ev.value.get("type").and_then(Value::as_str).unwrap_or("?");
                if ty == "transport-close" || ty == "transport-error" {
                    println!("terminal event: {}", ev.value);
                    terminal_seen = true;
                } else if !ev.stream_id.is_empty() {
                    // 残余流帧，忽略
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("mux channel disconnected (terminal_seen={terminal_seen})");
                break;
            }
        }
    }
    if !terminal_seen {
        println!("WARNING: no terminal event before disconnect");
    }

    println!("\n== done == evidence → wire-surface-probe-out.jsonl");
}
