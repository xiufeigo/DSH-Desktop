//! wire-search-probe：用 `--patch` overlay 开启 session-query 全文索引，实证 session/search。
//! 上游文档（dsh-base/cordis.patch.yml 注释）：`openAt: never` 是默认；
//! 部署方可在更后层 patch 覆盖为 `first-search`/`startup` 开启内容索引。
//!
//! 真实 home 已被新版 harness 的 job/registered 事件污染（索引整体失败——见 wire-facts），
//! 故开心路径用临时 home 验证：建会话 + 塞入唯一 token 的 prompt（模型不存在没关系，
//! user/message 落盘即可索引）。
//!
//! 运行：cargo run -p dsh-wire --example wire_search_probe

use dsh_host::{HostProcess, SpawnExtras, SpawnOptions};
use dsh_wire::{Client, authenticate};
use serde_json::json;
use std::time::Duration;

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

fn main() {
    let overlay_path = std::env::temp_dir().join(format!("dsh-search-overlay-{}.yml", std::process::id()));
    std::fs::write(
        &overlay_path,
        "- id: session-query-sqlite\n  config:\n    path: ':memory:'\n    openAt: first-search\n",
    )
    .expect("write overlay");
    println!("overlay: {}", overlay_path.display());

    let temp_home = std::env::temp_dir().join(format!("dsh-search-home-{}", std::process::id()));
    std::fs::create_dir_all(&temp_home).ok();
    let temp_home_str = temp_home.to_string_lossy().to_string();
    let overlay = overlay_path.to_string_lossy().to_string();
    let host = HostProcess::spawn_ext(
        &SpawnOptions {
            bin_js: DSH_BIN,
            node: "node",
            dsh_home: Some(temp_home_str.as_str()),
            profile: None,
            boot_timeout: Duration::from_secs(90),
        },
        &SpawnExtras { env: vec![], node_args: vec![], launcher_args: vec!["--patch", overlay.as_str()], args: vec![] },
    )
    .expect("spawn host");
    println!("host booted with --patch overlay, temp home {}", temp_home_str);
    let cookie = authenticate(host.port, &host.token).expect("authenticate");
    let client = Client::new(host.port, &cookie);

    let created = client.rpc("session/create", json!({"args":{"request":{}}})).expect("create");
    let sid = created.get("sessionId").and_then(serde_json::Value::as_str).unwrap().to_string();
    let token = format!("needle-xyzzy-{}", std::process::id());
    let prompt = json!({"args":{"request":{
        "requestId": format!("search-{}", std::process::id()),
        "sessionId": sid,
        "mode": "queue",
        "content": [{"type":"text","text": format!("say {token} back please")}],
    }}});
    match client.rpc("session/prompt", prompt) {
        Ok(v) => println!("prompt accepted: {v}"),
        Err(e) => println!("prompt error (无模型预期内，user/message 落盘即可): {e}"),
    }
    std::thread::sleep(Duration::from_secs(6));

    println!("\n-- 搜索验证 --");
    for query in [token.as_str(), "needle-xyzzy", "nonexistent-token-qwqw"] {
        match client.session_search(query) {
            Ok(r) => {
                println!("query {query:?}: items={} hasMore={}", r.items.len(), r.has_more);
                for item in r.items.iter().take(5) {
                    let snip = item.snippet[..item.snippet.len().min(120)].replace('\n', " ").replace('\r', "");
                    println!("  {} snippet={}", item.session_id, snip);
                }
            }
            Err(e) => println!("query {query:?}: ERROR {e}"),
        }
    }
    match client.session_search("") {
        Ok(r) => println!("empty query: items={}", r.items.len()),
        Err(e) => println!("empty query ERROR: {e}"),
    }

    // 对照：同临时 home 无 overlay——应报 disabled
    drop(host);
    println!("\n-- 对照：无 overlay（同临时 home） --");
    let host2 = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: Some(temp_home_str.as_str()),
        profile: None,
        boot_timeout: Duration::from_secs(90),
    })
    .expect("spawn host2");
    let cookie2 = authenticate(host2.port, &host2.token).expect("auth2");
    let client2 = Client::new(host2.port, &cookie2);
    match client2.session_search("needle-xyzzy") {
        Ok(r) => println!("unexpected ok: items={}", r.items.len()),
        Err(e) => println!("default deployment: {e}"),
    }
    println!("\ndone");
}
