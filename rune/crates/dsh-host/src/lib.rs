//! dsh-host：dsh Host sidecar 进程的生命周期管理。
//! 启动 `node <bin.js> --profile web --no-open --host 127.0.0.1 --port 0`，
//! 从 stdout 解析 `dsh web: http://127.0.0.1:<port>/?token=<token>`，
//! Drop 时终止进程树。
//!
//! 加固语义（Phase 2）：
//! - stderr 全程 drain 进 64 KiB 字节界环形缓冲（`stderr_tail` 可取回），boot 失败自动附带；
//! - stdout 在 boot 完成后继续 drain（丢弃），防止 pipe 写满或 broken pipe 反噬 host；
//! - `spawn_with_env` 透传额外环境变量；`is_alive`/`exit_status` 检测 boot 后的 host 死亡。

#![deny(unsafe_code)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// stderr 环形缓冲的字节上限（按行内容字节数计，超出丢弃最旧的行）。
const STDERR_CAP_BYTES: usize = 64 * 1024;

/// 字节界行环形缓冲：只留尾部，push 时逐出最旧的行直到预算内。
#[derive(Default)]
struct RingBuffer {
    lines: VecDeque<String>,
    bytes: usize,
}

impl RingBuffer {
    fn push(&mut self, line: String, cap: usize) {
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.bytes > cap && self.lines.len() > 1 {
            if let Some(old) = self.lines.pop_front() {
                self.bytes -= old.len() + 1;
            }
        }
    }

    fn tail(&self, max_lines: usize) -> String {
        let start = self.lines.len().saturating_sub(max_lines);
        self.lines.iter().skip(start).cloned().collect::<Vec<_>>().join("\n")
    }
}

pub struct HostProcess {
    child: Child,
    pub port: u16,
    pub token: String,
    stderr_buf: Arc<Mutex<RingBuffer>>,
}

pub struct SpawnOptions<'a> {
    /// `@deepseek-ai/dsh` 的 bin.js 路径。
    pub bin_js: &'a str,
    /// node 可执行文件（PATH 内则填 "node"）。
    pub node: &'a str,
    /// DSH_HOME；None 用宿主默认（真实用户 home）。
    pub dsh_home: Option<&'a str>,
    /// dsh profile（web/desktop）；默认 web。
    pub profile: Option<&'a str>,
    pub boot_timeout: Duration,
}

/// spawn 的扩展项：环境变量透传 + 额外 CLI 参数（如 `--patch overlay.yml`）。
/// 全部可选，`Default` 等价裸 `spawn`。
///
/// 参数位置语义（bin.js launcher 规则：launcher 只解析自己的 flag，
/// 第一个不认识的 token 起全部内透给 app）：
/// - `node_args` 排在 `bin_js` **之前**——node 自己的 flag（如 `--expose-internals`）必须在这里；
/// - `launcher_args` 插在 `--profile X` 之后、app 参数之前——`--patch` 必须走这里；
/// - `args` 追加在末尾，进 app 自己的 flag 族（web-startup 的 `--no-open/--host/--port` 同族）。
#[derive(Default)]
pub struct SpawnExtras<'a> {
    /// 额外环境变量（覆盖同名宿主变量）。
    pub env: Vec<(&'a str, &'a str)>,
    /// node 可执行文件自身的参数，位置敏感见上。
    pub node_args: Vec<&'a str>,
    /// launcher 级参数（`--patch <yml>` 等），位置敏感见上。
    pub launcher_args: Vec<&'a str>,
    /// app 级参数，追加在标准启动参数之后（按序）。
    pub args: Vec<&'a str>,
}

impl HostProcess {
    pub fn spawn(opts: &SpawnOptions) -> std::io::Result<HostProcess> {
        Self::spawn_ext(opts, &SpawnExtras::default())
    }

    /// 同 `spawn`，额外透传环境变量（如 `DSH_*` 调试开关）。后者覆盖前者重复键。
    pub fn spawn_with_env(opts: &SpawnOptions, env: &[(&str, &str)]) -> std::io::Result<HostProcess> {
        Self::spawn_ext(opts, &SpawnExtras { env: env.to_vec(), node_args: Vec::new(), launcher_args: Vec::new(), args: Vec::new() })
    }

    /// 全量控制：环境变量 + 额外 CLI 参数（`--patch` 等）。
    pub fn spawn_ext(opts: &SpawnOptions, extras: &SpawnExtras) -> std::io::Result<HostProcess> {
        let mut cmd = Command::new(opts.node);
        cmd.args(&extras.node_args)
            .arg(opts.bin_js)
            .args(["--profile", opts.profile.unwrap_or("web")])
            .args(&extras.launcher_args)
            .args(["--no-open", "--host", "127.0.0.1", "--port", "0"])
            .args(&extras.args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        if let Some(home) = opts.dsh_home {
            cmd.env("DSH_HOME", home);
        }
        let has_compile_cache_override = extras.env.iter().any(|(k, _)| *k == "NODE_COMPILE_CACHE")
            || std::env::var_os("NODE_COMPILE_CACHE").is_some()
            || std::env::var("DSH_NO_COMPILE_CACHE").as_deref() == Ok("1");
        if !has_compile_cache_override {
            if let Some(cache_dir) = resolve_node_compile_cache_dir() {
                if std::fs::create_dir_all(&cache_dir).is_ok() {
                    cmd.env("NODE_COMPILE_CACHE", cache_dir);
                }
            }
        }
        for (k, v) in &extras.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        orphan_guard(&child);
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        // stderr：全程 drain 进环形缓冲，boot 失败与事后诊断都靠它。
        let stderr_buf = Arc::new(Mutex::new(RingBuffer::default()));
        {
            let buf = Arc::clone(&stderr_buf);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            loop {
                match next_text_line(&mut reader) {
                    Ok(Some(line)) => {
                        if let Ok(mut b) = buf.lock() {
                            b.push(line, STDERR_CAP_BYTES);
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        });
        }

        // stdout：boot 期间逐行推入 channel；之后继续 drain 但丢弃——
        // 若直接退出线程，host 写满 pipe 会阻塞，写 broken pipe 甚至可能让 node 进程崩溃。
        let (tx, rx) = mpsc::channel::<String>();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut draining_only = false;
            loop {
                // 非法 UTF-8 按替换字符保留。`lines()` 遇非法字节会结束迭代，
                // 线程退出会关掉 stdout，node 接着以 EPIPE 退出，所有连接一起复位。
                match next_text_line(&mut reader) {
                    Ok(Some(line)) => {
                        if !draining_only && tx.send(line).is_err() {
                            draining_only = true;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        });

        let deadline = Instant::now() + opts.boot_timeout;
        let mut banner = String::new();
        loop {
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                let _ = child.kill();
                let stderr_tail = stderr_buf.lock().map(|b| b.tail(40)).unwrap_or_default();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("dsh host boot timeout; output so far: {banner}\nstderr tail:\n{stderr_tail}"),
                ));
            }
            match rx.recv_timeout(remain.min(Duration::from_millis(500))) {
                Ok(line) => {
                    banner.push_str(&line);
                    banner.push('\n');
                    if let Some(found) = parse_banner(&line) {
                        return Ok(HostProcess { child, port: found.0, token: found.1, stderr_buf });
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // host 可能已死：stdout 还在但进程没了的情况靠 try_wait 提前发现。
                    if let Ok(Some(status)) = child.try_wait() {
                        let stderr_tail = stderr_buf.lock().map(|b| b.tail(40)).unwrap_or_default();
                        return Err(std::io::Error::other(format!(
                            "dsh host exited during boot ({status}); output so far: {banner}\nstderr tail:\n{stderr_tail}"
                        )));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let stderr_tail = stderr_buf.lock().map(|b| b.tail(40)).unwrap_or_default();
                    return Err(std::io::Error::other(format!(
                        "dsh host exited during boot: {banner}\nstderr tail:\n{stderr_tail}"
                    )));
                }
            }
        }
    }

    /// host 进程是否仍在运行（boot 之后的死亡检测）。
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// 子进程 pid——外部故障注入（taskkill）与日志关联用。
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// `Ok(None)` = 仍在运行；`Ok(Some(status))` = 已退出。
    pub fn exit_status(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// stderr 环形缓冲的尾部（最多 `max_lines` 行，总量 ≤ 64 KiB 中最新的部分）。
    /// boot 失败原因、运行时崩溃诊断都从这里取。
    pub fn stderr_tail(&self, max_lines: usize) -> String {
        self.stderr_buf.lock().map(|b| b.tail(max_lines)).unwrap_or_default()
    }
}

/// 默认 Node.js 24 V8 编译缓存目录：开启后二次冷启动可复用字节码显著加速。
fn resolve_node_compile_cache_dir() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("AppData").join("Local").into_os_string()))
            .map(|p| std::path::PathBuf::from(p).join("dsh-shell").join("node-compile-cache"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
            .map(|p| p.join("dsh-shell").join("node-compile-cache"))
    }
}

/// 读到下一行。非法 UTF-8 用替换字符留下，不把这次读取变成错误。
/// `Ok(None)` 是对端关闭。错误只留给真正的读失败。
fn next_text_line(reader: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

/// 解析 `dsh web: http://127.0.0.1:<port>/?token=<token>` 行。
pub fn parse_banner(line: &str) -> Option<(u16, String)> {
    let idx = line.find("http://127.0.0.1:")?;
    let rest = &line[idx + "http://127.0.0.1:".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let port: u16 = digits.parse().ok()?;
    let token_start = rest.find("token=")? + "token=".len();
    let token: String = rest[token_start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect();
    if token.is_empty() {
        return None;
    }
    Some((port, token))
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::{next_text_line, parse_banner, RingBuffer};

    #[test]
    fn a_bad_byte_stays_in_the_log_line() {
        let mut input: &[u8] = b"ready \xff now\r\n";
        let line = next_text_line(&mut input).unwrap().unwrap();
        assert!(line.starts_with("ready "));
        assert!(line.contains('\u{FFFD}'));
        assert!(line.ends_with("now"));
        assert!(next_text_line(&mut input).unwrap().is_none());
    }

    #[test]
    fn parses_banner() {
        let line = "dsh web: http://127.0.0.1:57760/?token=abc-def_123.xyz open in browser";
        let (port, token) = parse_banner(line).expect("should parse");
        assert_eq!(port, 57760);
        assert_eq!(token, "abc-def_123.xyz");
    }

    #[test]
    fn rejects_noise() {
        assert!(parse_banner("listening on port 3080").is_none());
    }

    #[test]
    fn ring_buffer_bounded_in_bytes() {
        let mut buf = RingBuffer::default();
        for i in 0..100 {
            buf.push(format!("line-{i:03}-xxxxxxxxxx"), 90);
        }
        // 每行 20 字节（19 字符 + 1 记账），容量 90 → 最多留 4 行（5×20=100 > 90 触发逐出）
        assert!(buf.lines.len() <= 4, "len={}", buf.lines.len());
        assert!(buf.bytes <= 90 + 20);
        let tail = buf.tail(2);
        assert!(tail.contains("line-099"), "tail keeps newest: {tail}");
        assert!(tail.contains("line-098"), "tail(2) has newest two: {tail}");
    }

    #[test]
    fn ring_buffer_tail_order() {
        let mut buf = RingBuffer::default();
        buf.push("a".into(), 1024);
        buf.push("b".into(), 1024);
        buf.push("c".into(), 1024);
        assert_eq!(buf.tail(2), "b\nc");
        assert_eq!(buf.tail(99), "a\nb\nc");
    }
}


/// 孤儿防护（Windows Job Object）：shell 进程无论以何种方式死亡——崩溃、
/// taskkill /F、调试器强停——OS 关闭全部句柄时触发 KILL_ON_JOB_CLOSE，
/// host 子进程随之被内核终结。此前 taskkill shell 会留下 `--profile web`
/// 孤儿 node 进程成群存活，它们持有会话写租约导致后续实例的写路径 RPC
/// （commands/list、feedback put）全员 `session/writer-held` 失败。
/// job 句柄刻意不关闭：进程生命周期内必须保活，退出时由 OS 回收即触发杀。
#[cfg(windows)]
#[allow(unsafe_code)] // OS 句柄操作无安全抽象——本 crate 唯一合法 unsafe
fn orphan_guard(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject,
        JobObjectExtendedLimitInformation, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 || AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
            CloseHandle(job);
        }
        // 成功路径：不 CloseHandle——句柄保活到进程退出（见文档注释）。
    }
}

#[cfg(not(windows))]
fn orphan_guard(_child: &std::process::Child) {}
