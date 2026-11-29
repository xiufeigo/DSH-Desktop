//! dsh-host：dsh Host sidecar 进程的生命周期管理。
//! 启动 `node <bin.js> --profile web --no-open --host 127.0.0.1 --port 0`，
//! 从 stdout 解析 `dsh web: http://127.0.0.1:<port>/?token=<token>`，
//! Drop 时终止进程树。

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub struct HostProcess {
    child: Child,
    pub port: u16,
    pub token: String,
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

impl HostProcess {
    pub fn spawn(opts: &SpawnOptions) -> std::io::Result<HostProcess> {
        let mut cmd = Command::new(opts.node);
        cmd.arg(opts.bin_js)
            .args(["--profile", opts.profile.unwrap_or("web"), "--no-open", "--host", "127.0.0.1", "--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null());
        if let Some(home) = opts.dsh_home {
            cmd.env("DSH_HOME", home);
        }
        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, rx) = mpsc::channel::<String>();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });

        let deadline = Instant::now() + opts.boot_timeout;
        let mut banner = String::new();
        loop {
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                let _ = child.kill();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("dsh host boot timeout; output so far: {banner}"),
                ));
            }
            match rx.recv_timeout(remain.min(Duration::from_millis(500))) {
                Ok(line) => {
                    banner.push_str(&line);
                    banner.push('\n');
                    if let Some(found) = parse_banner(&line) {
                        return Ok(HostProcess { child, port: found.0, token: found.1 });
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(std::io::Error::other(format!("dsh host exited during boot: {banner}")));
                }
            }
        }
    }
}

/// 解析 `dsh web: http://127.0.0.1:<port>/?token=<token>` 行。
fn parse_banner(line: &str) -> Option<(u16, String)> {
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
    use super::parse_banner;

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
}
