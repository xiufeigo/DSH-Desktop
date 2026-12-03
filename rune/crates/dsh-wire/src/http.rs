//! HTTP/1.1 客户端（127.0.0.1 明文）：支持 keep-alive 连接池、TCP_NODELAY、content-length 与 chunked。
//! 只覆盖 dsh wire 需要的语义（小 JSON body、无 TLS、无重定向跟随）。

use crate::{Result, WireError};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_IDLE_PER_PORT: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(25);

struct PooledConn {
    reader: BufReader<TcpStream>,
    last_used: Instant,
}

fn pool() -> &'static Mutex<HashMap<u16, Vec<PooledConn>>> {
    static POOL: OnceLock<Mutex<HashMap<u16, Vec<PooledConn>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn take_conn(port: u16) -> Result<(BufReader<TcpStream>, bool)> {
    let mut guard = pool().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = guard.get_mut(&port) {
        let now = Instant::now();
        while let Some(c) = list.pop() {
            if now.duration_since(c.last_used) <= IDLE_TTL {
                return Ok((c.reader, true));
            }
        }
    }
    drop(guard);
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    let _ = stream.set_nodelay(true);
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    Ok((BufReader::new(stream), false))
}

fn return_conn(port: u16, reader: BufReader<TcpStream>) {
    if !reader.buffer().is_empty() {
        return;
    }
    let mut guard = pool().lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.entry(port).or_default();
    let now = Instant::now();
    list.retain(|c| now.duration_since(c.last_used) <= IDLE_TTL);
    if list.len() < MAX_IDLE_PER_PORT {
        list.push(PooledConn { reader, last_used: now });
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub fn get(port: u16, path: &str, cookie: Option<&str>) -> Result<Response> {
    request(port, "GET", path, cookie, None, None)
}

pub fn post_json(port: u16, path: &str, cookie: &str, body: &[u8]) -> Result<Response> {
    request(port, "POST", path, Some(cookie), Some("application/json"), Some(body))
}

pub fn post_bytes(port: u16, path: &str, cookie: &str, content_type: &str, body: &[u8]) -> Result<Response> {
    request(port, "POST", path, Some(cookie), Some(content_type), Some(body))
}

fn request(port: u16, method: &str, path: &str, cookie: Option<&str>, content_type: Option<&str>, body: Option<&[u8]>) -> Result<Response> {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: keep-alive\r\n");
    if let Some(c) = cookie {
        head.push_str(&format!("Cookie: {c}\r\n"));
    }
    if let Some(b) = body {
        let ct = content_type.unwrap_or("application/octet-stream");
        head.push_str(&format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");

    let (mut reader, mut from_pool) = take_conn(port)?;
    let status_line = loop {
        let write_res = (|| -> std::io::Result<()> {
            let stream = reader.get_mut();
            stream.write_all(head.as_bytes())?;
            if let Some(b) = body {
                stream.write_all(b)?;
            }
            stream.flush()
        })();
        if let Err(e) = write_res {
            if from_pool {
                let (fresh, _) = take_fresh(port)?;
                reader = fresh;
                from_pool = false;
                continue;
            }
            return Err(e.into());
        }

        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(n) if n > 0 => break line,
            Ok(_) | Err(_) if from_pool => {
                let (fresh, _) = take_fresh(port)?;
                reader = fresh;
                from_pool = false;
                continue;
            }
            Err(e) => return Err(e.into()),
            Ok(_) => {
                return Err(WireError::Http(0, "unexpected EOF reading status line".into()));
            }
        }
    };

    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| WireError::Http(0, format!("bad status line: {status_line}")))?;

    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    let server_close = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("connection") && v.to_ascii_lowercase().contains("close"));
    let chunked = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    let content_length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok());

    let (body, can_reuse) = if chunked {
        let b = read_chunked(&mut reader)?;
        (b, !server_close)
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        (buf, !server_close)
    } else {
        // EOF-delimited 响应禁止归还连接池
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        (buf, false)
    };
    if can_reuse {
        return_conn(port, reader);
    }
    Ok(Response { status, headers, body })
}

fn take_fresh(port: u16) -> Result<(BufReader<TcpStream>, bool)> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    let _ = stream.set_nodelay(true);
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    Ok((BufReader::new(stream), false))
}

fn read_chunked(reader: &mut BufReader<TcpStream>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line)?;
        let size = usize::from_str_radix(size_line.trim(), 16).map_err(|e| WireError::Json(format!("bad chunk size: {e}")))?;
        if size == 0 {
            // trailer + final CRLF
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line)?;
                if line.trim().is_empty() {
                    break;
                }
            }
            break;
        }
        let mut buf = vec![0u8; size];
        reader.read_exact(&mut buf)?;
        out.extend_from_slice(&buf);
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn keep_alive_reuses_same_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            for reply in ["first", "second"] {
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                sock.write_all(resp.as_bytes()).unwrap();
                sock.flush().unwrap();
            }
        });
        assert_eq!(get(port, "/one", None).unwrap().text_lossy(), "first");
        assert_eq!(get(port, "/two", None).unwrap().text_lossy(), "second");
        srv.join().unwrap();
    }

    #[test]
    fn keep_alive_retries_once_on_stale_pooled_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            {
                let (mut sock, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(sock.try_clone().unwrap());
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                }
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok1")
                    .unwrap();
                sock.flush().unwrap();
            }
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
            }
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok2")
                .unwrap();
            sock.flush().unwrap();
        });
        assert_eq!(get(port, "/a", None).unwrap().text_lossy(), "ok1");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(get(port, "/b", None).unwrap().text_lossy(), "ok2");
        srv.join().unwrap();
    }
}
