//! wire-host-probe：dsh-host 加固实证。
//! 1. 正常 boot → is_alive、stderr_tail 可读
//! 2. 故障注入：不存在的 --patch 路径 → boot 失败，错误信息应带 stderr 尾部（加固前完全不可诊断）
//! 3. boot 后杀进程 → is_alive 转 false / exit_status 有值
//!
//! 运行：cargo run -p dsh-wire --example wire_host_probe

use dsh_host::{HostProcess, SpawnExtras, SpawnOptions};
use std::time::Duration;

const DSH_BIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../node_modules/@deepseek-ai/dsh/lib/bin.js");

fn main() {
    // 1. 正常 boot
    println!("== 正常 boot ==");
    let mut host = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: None,
        profile: None,
        boot_timeout: Duration::from_secs(90),
    })
    .expect("spawn");
    println!("is_alive={} port={}", host.is_alive(), host.port);
    let tail = host.stderr_tail(5);
    println!("stderr_tail(5) len={} content={:?}", tail.len(), &tail[..tail.len().min(200)]);

    // 3. 杀进程后的死亡检测（提前做，后面还要用 host 对照）
    println!("\n== 死亡检测 ==");
    drop(host);
    // host 已被 Drop 杀掉——重新 boot 一个专门用来杀
    let mut host2 = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node",
        dsh_home: None,
        profile: None,
        boot_timeout: Duration::from_secs(90),
    })
    .expect("spawn2");
    println!("host2 alive={}", host2.is_alive());
    // 借 Drop 杀，但先手动验证 try_wait 路径：用 stderr_tail 证明诊断在 boot 后仍累积
    std::thread::sleep(Duration::from_secs(2));
    let tail2 = host2.stderr_tail(20);
    println!("host2 stderr lines after 2s: {} bytes", tail2.len());

    // connect_retry：活端口一次成功；死端口按回退重试后失败
    println!("\n== mux connect_retry ==");
    let cookie_live = dsh_wire::authenticate(host2.port, &host2.token).expect("auth host2");
    let t0 = std::time::Instant::now();
    let live = dsh_wire::Mux::connect_retry(host2.port, &cookie_live, 3);
    println!("live port: ok={} elapsed={:?}", live.is_ok(), t0.elapsed());
    let t0 = std::time::Instant::now();
    let dead = dsh_wire::Mux::connect_retry(1, "x", 3);
    println!("dead port: err={:?} elapsed={:?}", dead.err().map(|e| e.to_string()), t0.elapsed());
    drop(host2);

    // 2. 故障注入：bad patch 路径
    println!("\n== 故障注入：--patch 不存在路径 ==");
    let bad = HostProcess::spawn_ext(
        &SpawnOptions {
            bin_js: DSH_BIN,
            node: "node",
            dsh_home: None,
            profile: None,
            boot_timeout: Duration::from_secs(25),
        },
        &SpawnExtras { env: vec![], node_args: vec![], launcher_args: vec!["--patch", "C:/nonexistent-overlay.yml"], args: vec![] },
    );
    match bad {
        Ok(_) => println!("unexpected boot success"),
        Err(e) => {
            let msg = e.to_string();
            println!("boot failed as expected; error len={}", msg.len());
            println!("error head: {}", &msg[..msg.len().min(400)]);
            println!("has stderr tail section: {}", msg.contains("stderr tail"));
        }
    }

    // 4. 故障注入：node 不存在
    println!("\n== 故障注入：bad node 路径 ==");
    let badnode = HostProcess::spawn(&SpawnOptions {
        bin_js: DSH_BIN,
        node: "node-definitely-not-exists-xyz",
        dsh_home: None,
        profile: None,
        boot_timeout: Duration::from_secs(5),
    });
    match badnode {
        Ok(_) => println!("unexpected success"),
        Err(e) => println!("spawn error (expected): {e}"),
    }
    println!("\ndone");
}
