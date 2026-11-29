//! wire-keepalive-probe：mux 空闲存活性实证。
//! 连接 mux 开 $events 流后**完全静默 100 秒**，逐帧打印到达时间与内容类型：
//! - 若服务端主动断开（Close/错误）→ 需要客户端 ping keepalive
//! - 若安然无恙 → 服务端无空闲超时，tungstenite 自动回 pong 足够
//!
//! 运行：cargo run -p dsh-wire --example wire_keepalive_probe

use dsh_host::{HostProcess, SpawnOptions};
use dsh_wire::{Mux, authenticate};
use serde_json::Value;
use std::time::{Duration, Instant};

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
    // DSH_KEEPALIVE_MS=<ms> 时走 ConnectConfig.keepalive opt-in ping 路径（验证不死连）
    let mux = if let Ok(ms) = std::env::var("DSH_KEEPALIVE_MS") {
        let interval = Duration::from_millis(ms.parse().unwrap_or(2000));
        println!("[keepalive] client ping enabled every {interval:?}");
        Mux::connect_with_config(host.port, &cookie, &dsh_wire::mux::ConnectConfig { keepalive: Some(interval) }).expect("mux connect")
    } else {
        Mux::connect(host.port, &cookie).expect("mux connect")
    };
    let sid = mux.open_stream("$events", dsh_wire::mux::events_payload());
    println!("[keepalive] mux open, $events={sid}");
    let start = Instant::now();
    let idle_secs: u64 = std::env::var("DSH_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(100);
    let deadline = start + Duration::from_secs(idle_secs);
    let mut frames = 0u32;
    loop {
        let now = Instant::now();
        if now >= deadline {
            println!("[keepalive] {idle_secs}s elapsed, connection still alive — no server idle timeout");
            break;
        }
        match mux.rx.recv_timeout(Duration::from_millis(500)) {
            Ok(ev) => {
                frames += 1;
                let ty = ev.value.get("type").and_then(Value::as_str).unwrap_or("?");
                let inner_ty = ev.value.pointer("/value/type").and_then(Value::as_str).unwrap_or("-");
                println!("[keepalive] {:5.1}s frame#{frames} stream={} type={ty} inner={inner_ty}", now.duration_since(start).as_secs_f64(), ev.stream_id);
                if ty == "transport-close" || ty == "transport-error" {
                    println!("[keepalive] TERMINAL: {}", ev.value);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("[keepalive] {:5.1}s CHANNEL DISCONNECTED", start.elapsed().as_secs_f64());
                break;
            }
        }
    }
    println!("[keepalive] done frames={frames}");
    let tail = host.stderr_tail(30);
    if !tail.is_empty() {
        println!("[keepalive] host stderr tail:
{tail}");
    } else {
        println!("[keepalive] host stderr empty");
    }
}
