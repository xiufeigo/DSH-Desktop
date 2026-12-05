//! 连接串在边界解析成一种 [`Link`]。直连和两种 FRP 访客不是并列的开关。

use crate::Origin;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrpMode {
    /// `mode=xtcp`：打洞，失败后回落到 stcp。
    Punch,
    /// `mode=stcp`：只走中继。
    Relay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Direct { origin: Origin, token: String },
    Frp {
        mode: FrpMode,
        server: String,
        control_port: u16,
        name: String,
        secret: String,
        auth_token: String,
        bind_port: u16,
        fingerprint: Option<String>,
    },
}

pub fn parse_link(input: &str) -> Result<Link, String> {
    let input = input.trim();
    if let Some(rest) = input.strip_prefix("dsh-remote://") {
        return parse_visitor(rest);
    }
    parse_direct(input)
}

pub fn optional_pin(fp: Option<&str>) -> Result<Option<[u8; 32]>, String> {
    match fp.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => decode_sha256(s).map(Some).ok_or_else(|| "fingerprint is not a sha256 hex".into()),
    }
}

/// 访客 frpc.toml，对齐 `DSH-Remote packages/gateway/src/frp.ts` 的 `renderVisitorToml`。
/// xtcp 写 stcp（bindPort -1）和 xtcp（keepTunnelOpen、fallbackTo、fallbackTimeoutMs = 800）。
/// stcp 只写一个 stcp visitor。
pub fn render_visitor_toml(link: &Link) -> Result<String, String> {
    let Link::Frp {
        mode,
        server,
        control_port,
        name,
        secret,
        auth_token,
        bind_port,
        ..
    } = link
    else {
        return Err("visitor toml requires an frp link".into());
    };
    let visitor_name = format!("{name}-visitor");
    let common = format!(
        "# 由 dsh-remote visitor 自动生成 —— 访客侧 frpc 配置\n\
         # 用法：frpc -c frpc-visitor.toml 之后访问 https://127.0.0.1:{bind_port}\n\
         serverAddr = {server}\n\
         serverPort = {control_port}\n\
         \n\
         auth.token = {token}\n\
         loginFailExit = false\n\
         transport.tls.enable = true\n\
         transport.heartbeatInterval = 25\n\
         transport.heartbeatTimeout = 90\n",
        server = toml_string(server),
        token = toml_string(auth_token),
    );
    let body = match mode {
        FrpMode::Relay => format!(
            "\n\
             [[visitors]]\n\
             name = {visitor}\n\
             type = \"stcp\"\n\
             serverName = {server_name}\n\
             secretKey = {secret}\n\
             bindAddr = \"127.0.0.1\"\n\
             bindPort = {bind_port}\n",
            visitor = toml_string(&visitor_name),
            server_name = toml_string(name),
            secret = toml_string(secret),
        ),
        FrpMode::Punch => {
            let stcp_visitor = format!("{name}-stcp-visitor");
            let stcp_server = format!("{name}-stcp");
            format!(
                "\n\
                 [[visitors]]\n\
                 name = {stcp_visitor}\n\
                 type = \"stcp\"\n\
                 serverName = {stcp_server}\n\
                 secretKey = {secret}\n\
                 bindPort = -1\n\
                 \n\
                 [[visitors]]\n\
                 name = {visitor}\n\
                 type = \"xtcp\"\n\
                 serverName = {server_name}\n\
                 secretKey = {secret}\n\
                 bindAddr = \"127.0.0.1\"\n\
                 bindPort = {bind_port}\n\
                 keepTunnelOpen = true\n\
                 fallbackTo = {fallback}\n\
                 fallbackTimeoutMs = 800\n",
                stcp_visitor = toml_string(&stcp_visitor),
                stcp_server = toml_string(&stcp_server),
                secret = toml_string(secret),
                visitor = toml_string(&visitor_name),
                server_name = toml_string(name),
                fallback = toml_string(&stcp_visitor),
            )
        }
    };
    Ok(format!("{common}{body}"))
}

/// 当前进程能执行的 frpc。没有就返回 None，调用方不得假装隧道已通。
pub fn frpc_binary() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("DSH_FRPC") {
        let path = std::path::PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let names = ["frpc", "frpc.exe"];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for candidate in ["/data/local/tmp/frpc", "/data/local/tmp/frpc.exe"] {
        let path = std::path::PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn parse_direct(input: &str) -> Result<Link, String> {
    let (tls, rest) = if let Some(rest) = input.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = input.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("direct link must be http or https".into());
    };
    let Some((before, query)) = rest.split_once('?') else {
        return Err("direct link is missing token".into());
    };
    let authority = before.split(['/', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("direct link is missing a host".into());
    }
    let (host, port) = split_host_port(authority, if tls { 443 } else { 80 })?;
    let query = query.split('#').next().unwrap_or(query);
    let token = query_get(query, "token")
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "direct link is missing token".to_string())?;
    Ok(Link::Direct {
        origin: Origin { host, port, tls, pin: None },
        token,
    })
}

fn parse_visitor(rest: &str) -> Result<Link, String> {
    let Some(query) = rest.strip_prefix("visitor?").or_else(|| rest.strip_prefix("visitor/?")) else {
        return Err("visitor link must be dsh-remote://visitor".into());
    };
    let query = query.split('#').next().unwrap_or(query);
    if query_get(query, "v").as_deref() != Some("1") {
        return Err("visitor link version is not 1".into());
    }
    let mode = match query_get(query, "mode").as_deref() {
        Some("xtcp") => FrpMode::Punch,
        Some("stcp") => FrpMode::Relay,
        _ => return Err("visitor mode must be xtcp or stcp".into()),
    };
    let server = required(query, "server")?;
    let control_port = parse_port(&required(query, "cport")?)?;
    let name = required(query, "name")?;
    let secret = match query_get(query, "sk") {
        Some(s) if !s.is_empty() => s,
        _ => return Err("visitor link is missing sk".into()),
    };
    let auth_token = required(query, "token")?;
    let bind_port = parse_port(&required(query, "bport")?)?;
    let fingerprint = query_get(query, "fp").filter(|s| !s.is_empty());
    Ok(Link::Frp {
        mode,
        server,
        control_port,
        name,
        secret,
        auth_token,
        bind_port,
        fingerprint,
    })
}

fn required(query: &str, key: &str) -> Result<String, String> {
    query_get(query, key).filter(|v| !v.is_empty()).ok_or_else(|| format!("visitor link is missing {key}"))
}

fn query_get(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key { Some(percent_decode(v)) } else { None }
    })
}

fn split_host_port(authority: &str, default_port: u16) -> Result<(String, u16), String> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return Err("direct link has a bad ipv6 host".into());
        };
        let port = if let Some(p) = after.strip_prefix(':') {
            parse_port(p)?
        } else if after.is_empty() {
            default_port
        } else {
            return Err("direct link has a bad host".into());
        };
        return Ok((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            Ok((host.to_string(), parse_port(port)?))
        }
        _ => Ok((authority.to_string(), default_port)),
    }
}

fn parse_port(raw: &str) -> Result<u16, String> {
    raw.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("bad port {raw}"))
}

fn percent_decode(raw: &str) -> String {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = &raw[i + 1..i + 3];
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn decode_sha256(fp: &str) -> Option<[u8; 32]> {
    let hex: String = fp.chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_direct_url_and_both_visitor_urls_reject_missing_sk() {
        let direct = parse_link("http://127.0.0.1:8787/connect?token=abc%2B1").unwrap();
        match direct {
            Link::Direct { origin, token } => {
                assert_eq!(origin.host, "127.0.0.1");
                assert_eq!(origin.port, 8787);
                assert!(!origin.tls);
                assert_eq!(token, "abc+1");
            }
            Link::Frp { .. } => panic!("direct url parsed as frp"),
        }

        let https = parse_link("https://edge.example/path?x=1&token=sek").unwrap();
        match https {
            Link::Direct { origin, token } => {
                assert_eq!(origin.host, "edge.example");
                assert_eq!(origin.port, 443);
                assert!(origin.tls);
                assert_eq!(token, "sek");
            }
            Link::Frp { .. } => panic!("https url parsed as frp"),
        }

        let punch = parse_link(
            "dsh-remote://visitor?v=1&mode=xtcp&server=frp.example&cport=7000&name=desk&sk=s3cret&token=auth&bport=17443&fp=ab",
        )
        .unwrap();
        match punch {
            Link::Frp {
                mode: FrpMode::Punch,
                server,
                control_port,
                name,
                secret,
                auth_token,
                bind_port,
                fingerprint,
            } => {
                assert_eq!(server, "frp.example");
                assert_eq!(control_port, 7000);
                assert_eq!(name, "desk");
                assert_eq!(secret, "s3cret");
                assert_eq!(auth_token, "auth");
                assert_eq!(bind_port, 17443);
                assert_eq!(fingerprint.as_deref(), Some("ab"));
            }
            other => panic!("expected punch, got {other:?}"),
        }

        let relay = parse_link(
            "dsh-remote://visitor?v=1&mode=stcp&server=frp.example&cport=7000&name=desk&sk=s3cret&token=auth&bport=17443",
        )
        .unwrap();
        assert!(matches!(relay, Link::Frp { mode: FrpMode::Relay, fingerprint: None, .. }));

        let missing = parse_link(
            "dsh-remote://visitor?v=1&mode=stcp&server=frp.example&cport=7000&name=desk&token=auth&bport=17443",
        );
        assert!(missing.is_err(), "visitor url without sk must be rejected");
    }

    #[test]
    fn xtcp_visitor_toml_sets_800ms_fallback_and_both_visitors() {
        let link = parse_link(
            "dsh-remote://visitor?v=1&mode=xtcp&server=frp.example&cport=7000&name=desk&sk=s3cret&token=auth&bport=17443",
        )
        .unwrap();
        let toml = render_visitor_toml(&link).unwrap();
        assert!(toml.contains("fallbackTimeoutMs = 800"));
        assert!(toml.contains("type = \"xtcp\""));
        assert!(toml.contains("type = \"stcp\""));
        assert!(toml.contains("bindPort = -1"));
        assert!(toml.contains("keepTunnelOpen = true"));
        assert_eq!(toml.matches("[[visitors]]").count(), 2);
    }

    #[test]
    fn stcp_visitor_toml_has_one_visitor_and_no_xtcp() {
        let link = parse_link(
            "dsh-remote://visitor?v=1&mode=stcp&server=frp.example&cport=7000&name=desk&sk=s3cret&token=auth&bport=17443",
        )
        .unwrap();
        let toml = render_visitor_toml(&link).unwrap();
        assert_eq!(toml.matches("[[visitors]]").count(), 1);
        assert!(toml.contains("type = \"stcp\""));
        assert!(!toml.contains("xtcp"));
        assert!(!toml.contains("fallbackTimeoutMs"));
    }
}
