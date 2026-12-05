//! HTTP/1.1 客户端。桌面 loopback 仍是 127.0.0.1 明文；origin 可以换主机、端口和 TLS。
//! 连接池的键是 scheme + host + port（以及证书 pin），不是单独的端口。
//! 不跟随重定向。调用方自己读 302/303 的 set-cookie。

use crate::{Origin, Result, WireError};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_IDLE_PER_KEY: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(25);
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    tls: bool,
    host: String,
    port: u16,
    pin: Option<[u8; 32]>,
}

pub(crate) enum IoStream {
    Plain(TcpStream),
    Tls(Arc<TlsSocket>),
}

/// 一条 rustls 连接，读和写各持有一个 TcpStream。
/// `conn` 不在阻塞的 socket read 期间持有，所以一端堵住时另一端仍能写。
pub(crate) struct TlsSocket {
    read_tcp: TcpStream,
    write_tcp: TcpStream,
    conn: Mutex<rustls::ClientConnection>,
}

impl IoStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            IoStream::Plain(s) => s.set_read_timeout(timeout),
            IoStream::Tls(s) => s.read_tcp.set_read_timeout(timeout),
        }
    }

    pub fn try_clone(&self) -> std::io::Result<IoStream> {
        match self {
            IoStream::Plain(s) => Ok(IoStream::Plain(s.try_clone()?)),
            IoStream::Tls(s) => Ok(IoStream::Tls(Arc::clone(s))),
        }
    }

    pub fn shutdown(&self, how: std::net::Shutdown) -> std::io::Result<()> {
        match self {
            IoStream::Plain(s) => s.shutdown(how),
            IoStream::Tls(s) => {
                let write = shutdown_tcp(&s.write_tcp, how);
                let read = shutdown_tcp(&s.read_tcp, how);
                write.and(read)
            }
        }
    }
}

fn shutdown_tcp(tcp: &TcpStream, how: std::net::Shutdown) -> std::io::Result<()> {
    match tcp.shutdown(how) {
        Err(e) if e.kind() == std::io::ErrorKind::NotConnected => Ok(()),
        other => other,
    }
}

impl Read for IoStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            IoStream::Plain(s) => s.read(buf),
            IoStream::Tls(s) => read_tls(s, buf),
        }
    }
}

impl Write for IoStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            IoStream::Plain(s) => s.write(buf),
            IoStream::Tls(s) => write_tls(s, buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            IoStream::Plain(s) => s.flush(),
            IoStream::Tls(s) => flush_tls(s),
        }
    }
}

struct PooledConn {
    reader: BufReader<IoStream>,
    last_used: Instant,
}

fn pool() -> &'static Mutex<HashMap<PoolKey, Vec<PooledConn>>> {
    static POOL: OnceLock<Mutex<HashMap<PoolKey, Vec<PooledConn>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dial_slot() -> &'static Mutex<Option<Origin>> {
    static DIAL: OnceLock<Mutex<Option<Origin>>> = OnceLock::new();
    DIAL.get_or_init(|| Mutex::new(None))
}

fn pool_key(origin: &Origin) -> PoolKey {
    PoolKey {
        tls: origin.tls,
        host: origin.host.clone(),
        port: origin.port,
        pin: origin.pin,
    }
}

fn host_header(origin: &Origin) -> String {
    format!("{}:{}", origin.host, origin.port)
}

/// 之后按端口发起的 RPC 走这个 origin。桌面不调用时，端口仍拨 127.0.0.1 明文。
pub fn install_dial(origin: &Origin) {
    *dial_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(origin.clone());
}

pub fn clear_dial() {
    *dial_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn origin_for_port(port: u16) -> Origin {
    let guard = dial_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(origin) = guard.as_ref()
        && origin.port == port
    {
        return origin.clone();
    }
    Origin::loopback(port)
}

fn is_stale_pool_io_err(e: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        e.kind(),
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
    )
}

fn take_conn(origin: &Origin, read_timeout: Duration) -> Result<(BufReader<IoStream>, bool)> {
    let key = pool_key(origin);
    let mut guard = pool().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = guard.get_mut(&key) {
        let now = Instant::now();
        while let Some(c) = list.pop() {
            if now.duration_since(c.last_used) <= IDLE_TTL {
                let _ = c.reader.get_ref().set_read_timeout(Some(read_timeout));
                return Ok((c.reader, true));
            }
        }
    }
    drop(guard);
    take_fresh(origin, read_timeout)
}

fn return_conn(origin: &Origin, reader: BufReader<IoStream>) {
    if !reader.buffer().is_empty() {
        return;
    }
    let _ = reader.get_ref().set_read_timeout(Some(DEFAULT_READ_TIMEOUT));
    let mut guard = pool().lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.entry(pool_key(origin)).or_default();
    let now = Instant::now();
    list.retain(|c| now.duration_since(c.last_used) <= IDLE_TTL);
    if list.len() < MAX_IDLE_PER_KEY {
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
    let origin = origin_for_port(port);
    request(&origin, "GET", path, cookie, None, None, DEFAULT_READ_TIMEOUT)
}

pub fn get_origin(origin: &Origin, path: &str, cookie: Option<&str>) -> Result<Response> {
    request(origin, "GET", path, cookie, None, None, DEFAULT_READ_TIMEOUT)
}

pub fn get_timeout(port: u16, path: &str, cookie: Option<&str>, read_timeout: Duration) -> Result<Response> {
    let origin = origin_for_port(port);
    request(&origin, "GET", path, cookie, None, None, read_timeout)
}

pub fn post_json(port: u16, path: &str, cookie: &str, body: &[u8]) -> Result<Response> {
    let origin = origin_for_port(port);
    request(&origin, "POST", path, Some(cookie), Some("application/json"), Some(body), DEFAULT_READ_TIMEOUT)
}

pub fn post_json_origin(origin: &Origin, path: &str, cookie: Option<&str>, body: &[u8]) -> Result<Response> {
    request(origin, "POST", path, cookie, Some("application/json"), Some(body), DEFAULT_READ_TIMEOUT)
}

pub fn post_json_timeout(port: u16, path: &str, cookie: &str, body: &[u8], read_timeout: Duration) -> Result<Response> {
    let origin = origin_for_port(port);
    request(&origin, "POST", path, Some(cookie), Some("application/json"), Some(body), read_timeout)
}

pub fn post_bytes(port: u16, path: &str, cookie: &str, content_type: &str, body: &[u8]) -> Result<Response> {
    let origin = origin_for_port(port);
    request(&origin, "POST", path, Some(cookie), Some(content_type), Some(body), Duration::from_secs(90))
}

/// 给 mux 用的新连接。明文是 TcpStream；TLS 已经握完手。
pub(crate) fn connect_stream(origin: &Origin) -> Result<IoStream> {
    dial(origin)
}

fn request(
    origin: &Origin,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    content_type: Option<&str>,
    body: Option<&[u8]>,
    read_timeout: Duration,
) -> Result<Response> {
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: keep-alive\r\n",
        host_header(origin)
    );
    if origin.tls {
        head.push_str(&format!("Origin: {}\r\n", origin.authority()));
    }
    if let Some(c) = cookie {
        head.push_str(&format!("Cookie: {c}\r\n"));
    }
    if let Some(b) = body {
        let ct = content_type.unwrap_or("application/octet-stream");
        head.push_str(&format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");

    let (mut reader, mut from_pool) = take_conn(origin, read_timeout)?;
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
                let (fresh, _) = take_fresh(origin, read_timeout)?;
                reader = fresh;
                from_pool = false;
                continue;
            }
            return Err(e.into());
        }

        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(n) if n > 0 => break line,
            Ok(_) if from_pool => {
                let (fresh, _) = take_fresh(origin, read_timeout)?;
                reader = fresh;
                from_pool = false;
                continue;
            }
            Err(ref e) if from_pool && is_stale_pool_io_err(e) => {
                let (fresh, _) = take_fresh(origin, read_timeout)?;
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
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        (buf, false)
    };
    if can_reuse {
        return_conn(origin, reader);
    }
    Ok(Response { status, headers, body })
}

fn take_fresh(origin: &Origin, read_timeout: Duration) -> Result<(BufReader<IoStream>, bool)> {
    let stream = dial(origin)?;
    let _ = stream.set_read_timeout(Some(read_timeout));
    Ok((BufReader::new(stream), false))
}

fn dial(origin: &Origin) -> Result<IoStream> {
    let mut last = None;
    let addrs = (origin.host.as_str(), origin.port)
        .to_socket_addrs()
        .map_err(|e| WireError::Io(e))?;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(tcp) => {
                let _ = tcp.set_nodelay(true);
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(10)));
                return if origin.tls { wrap_tls(tcp, origin) } else { Ok(IoStream::Plain(tcp)) };
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last
        .unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no address"))
        .into())
}

fn read_chunked(reader: &mut BufReader<IoStream>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line)?;
        let size = usize::from_str_radix(size_line.trim(), 16).map_err(|e| WireError::Json(format!("bad chunk size: {e}")))?;
        if size == 0 {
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

fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    static CELL: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    CELL.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())).clone()
}

fn wrap_tls(tcp: TcpStream, origin: &Origin) -> Result<IoStream> {
    let write_tcp = tcp.try_clone()?;
    let _ = write_tcp.set_nodelay(true);
    if let Ok(timeout) = tcp.write_timeout() {
        let _ = write_tcp.set_write_timeout(timeout);
    }
    let config = rustls::ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| WireError::Auth(format!("tls versions: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { pin: origin.pin }))
        .with_no_client_auth();
    let name = server_name(&origin.host)?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| WireError::Auth(format!("tls: {e}")))?;
    Ok(IoStream::Tls(Arc::new(TlsSocket {
        read_tcp: tcp,
        write_tcp,
        conn: Mutex::new(conn),
    })))
}

fn lock_conn(shared: &TlsSocket) -> std::sync::MutexGuard<'_, rustls::ClientConnection> {
    shared.conn.lock().unwrap_or_else(|e| e.into_inner())
}

fn tls_io(err: rustls::Error) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, err)
}

/// rustls 明文缓冲是 64KB。一次读保持在这以下，读进来的密文才能全部喂进去。
const TLS_READ_CHUNK: usize = 16 * 1024;

fn read_tls(shared: &TlsSocket, buf: &mut [u8]) -> std::io::Result<usize> {
    if buf.is_empty() {
        return Ok(0);
    }
    loop {
        let mut conn = lock_conn(shared);
        match conn.reader().read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => return Err(e),
            Err(_) => {}
        }
        if conn.wants_write() {
            write_pending(&mut conn, &shared.write_tcp)?;
            drop(conn);
            continue;
        }
        let need_read = conn.wants_read();
        drop(conn);
        if !need_read {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let n = read_ciphertext(shared)?;
        if n == 0 {
            return lock_conn(shared).reader().read(buf);
        }
    }
}

fn write_tls(shared: &TlsSocket, buf: &[u8]) -> std::io::Result<usize> {
    finish_handshake(shared)?;
    let mut conn = lock_conn(shared);
    let n = conn.writer().write(buf)?;
    write_pending(&mut conn, &shared.write_tcp)?;
    Ok(n)
}

fn flush_tls(shared: &TlsSocket) -> std::io::Result<()> {
    finish_handshake(shared)?;
    let mut conn = lock_conn(shared);
    write_pending(&mut conn, &shared.write_tcp)?;
    conn.writer().flush()
}

fn finish_handshake(shared: &TlsSocket) -> std::io::Result<()> {
    loop {
        {
            let mut conn = lock_conn(shared);
            if !conn.is_handshaking() {
                return Ok(());
            }
            write_pending(&mut conn, &shared.write_tcp)?;
            if !conn.is_handshaking() {
                return Ok(());
            }
            if !conn.wants_read() {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "tls handshake stalled"));
            }
        }
        if read_ciphertext(shared)? == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "tls handshake closed"));
        }
    }
}

fn read_ciphertext(shared: &TlsSocket) -> std::io::Result<usize> {
    let mut buf = [0u8; TLS_READ_CHUNK];
    let n = read_socket(&shared.read_tcp, &mut buf)?;
    let mut conn = lock_conn(shared);
    if let Err(e) = ingest(&mut conn, &buf[..n]) {
        let _ = write_pending(&mut conn, &shared.write_tcp);
        return Err(e);
    }
    Ok(n)
}

fn read_socket(tcp: &TcpStream, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut sock = tcp;
    loop {
        match sock.read(buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            other => return other,
        }
    }
}

fn write_pending(conn: &mut rustls::ClientConnection, tcp: &TcpStream) -> std::io::Result<()> {
    let mut sock = tcp;
    while conn.wants_write() {
        match conn.write_tls(&mut sock) {
            Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "tls write stalled")),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    sock.flush()
}

fn ingest(conn: &mut rustls::ClientConnection, bytes: &[u8]) -> std::io::Result<()> {
    if bytes.is_empty() {
        let _ = conn.read_tls(&mut std::io::empty())?;
        return conn.process_new_packets().map(|_| ()).map_err(tls_io);
    }
    let mut chunk = Ciphertext(bytes);
    loop {
        match conn.read_tls(&mut chunk) {
            Ok(0) => {
                let _ = conn.process_new_packets().map_err(tls_io)?;
                return Ok(());
            }
            Ok(_) => {
                let _ = conn.process_new_packets().map_err(tls_io)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

struct Ciphertext<'a>(&'a [u8]);

impl Read for Ciphertext<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let n = buf.len().min(self.0.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

fn server_name(host: &str) -> Result<rustls::pki_types::ServerName<'static>> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        Ok(rustls::pki_types::ServerName::IpAddress(ip.into()))
    } else {
        rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| WireError::Auth(format!("bad tls host {host}")))
    }
}

#[derive(Debug)]
struct PinVerifier {
    pin: Option<[u8; 32]>,
}

impl rustls::client::danger::ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if let Some(pin) = self.pin {
            let dig = ring::digest::digest(&ring::digest::SHA256, end_entity.as_ref());
            if dig.as_ref() != pin.as_slice() {
                return Err(rustls::Error::General("sha256 pin mismatch".into()));
            }
        }
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &crypto_provider().signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &crypto_provider().signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        crypto_provider().signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn pool_key_includes_host_and_scheme() {
        let loopback = Origin::loopback(9);
        let other_host = Origin { host: "10.0.2.2".into(), port: 9, tls: false, pin: None };
        let https = Origin { host: "127.0.0.1".into(), port: 9, tls: true, pin: None };
        assert_ne!(pool_key(&loopback), pool_key(&other_host));
        assert_ne!(pool_key(&loopback), pool_key(&https));
        assert_eq!(host_header(&loopback), "127.0.0.1:9");
    }

    #[test]
    fn installed_dial_is_what_port_requests_use() {
        let port = 9;
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                clear_dial();
            }
        }
        let _reset = Reset;
        clear_dial();
        assert_eq!(origin_for_port(port).host, "127.0.0.1");
        assert!(!origin_for_port(port).tls);
        install_dial(&Origin { host: "10.0.2.2".into(), port, tls: true, pin: None });
        let got = origin_for_port(port);
        assert_eq!(got.host, "10.0.2.2");
        assert!(got.tls);
        assert_eq!(origin_for_port(port + 1).host, "127.0.0.1");
        clear_dial();
        assert_eq!(origin_for_port(port).host, "127.0.0.1");
    }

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
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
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
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok1").unwrap();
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
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok2").unwrap();
            sock.flush().unwrap();
        });
        assert_eq!(get(port, "/a", None).unwrap().text_lossy(), "ok1");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(get(port, "/b", None).unwrap().text_lossy(), "ok2");
        srv.join().unwrap();
    }

    #[test]
    fn pooled_read_timeout_does_not_retry_post() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let req_count = Arc::new(AtomicUsize::new(0));
        let req_count_srv = Arc::clone(&req_count);
        let srv = thread::spawn(move || {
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
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
            sock.flush().unwrap();
            let mut cl = 0usize;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    return;
                }
                if line.to_ascii_lowercase().starts_with("content-length:") {
                    cl = line.split(':').nth(1).unwrap().trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0u8; cl];
            reader.read_exact(&mut body).unwrap();
            req_count_srv.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(250));
        });

        assert_eq!(get(port, "/warm", None).unwrap().text_lossy(), "ok");
        let err = post_json_timeout(port, "/slow", "c=1", b"{}", Duration::from_millis(60));
        assert!(err.is_err(), "timeout must fail instead of retrying");
        assert_eq!(req_count.load(Ordering::SeqCst), 1, "slow POST on pooled socket must not be retried");
        srv.join().unwrap();
    }

    #[test]
    fn tls_clone_reads_and_writes_overlapping_bytes() {
        use std::sync::mpsc;

        const PING: &[u8] = b"ping";
        const PONG: &[u8] = b"pong";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || -> std::io::Result<()> {
            let (tcp, _) = listener.accept()?;
            tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
            tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
            let mut tls = local_tls_server(tcp)?;
            let mut buf = [0u8; 4];
            tls.read_exact(&mut buf)?;
            if &buf != PING {
                return Err(std::io::Error::other("server expected ping"));
            }
            tls.write_all(PONG)?;
            tls.flush()?;
            Ok(())
        });

        let origin = Origin { host: "127.0.0.1".into(), port, tls: true, pin: None };
        let mut writer = connect_stream(&origin).unwrap();
        writer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = writer.try_clone().unwrap();
        writer.flush().unwrap();

        let (read_tx, read_rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 4];
            let result = reader.read_exact(&mut buf);
            let _ = read_tx.send((result, buf));
        });
        // 读线程先堵在 read 上。整条流一把锁会让后面的写一直进不去。
        thread::sleep(Duration::from_millis(400));

        let (write_tx, write_rx) = mpsc::channel();
        thread::spawn(move || {
            let result = writer.write_all(PING).and_then(|_| writer.flush());
            let _ = write_tx.send(result);
        });
        write_rx.recv_timeout(Duration::from_secs(3)).expect("write blocked while the read waited").unwrap();
        let (read_result, got) = read_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        read_result.unwrap();
        assert_eq!(&got, PONG);
        srv.join().unwrap().unwrap();
    }

    fn local_tls_server(tcp: TcpStream) -> std::io::Result<rustls::StreamOwned<rustls::ServerConnection, TcpStream>> {
        use rustls::pki_types::pem::PemObject;
        let cert = rustls::pki_types::CertificateDer::from_pem_slice(TEST_CERT_PEM)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(TEST_KEY_PEM)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let config = rustls::ServerConfig::builder_with_provider(crypto_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| std::io::Error::other(e.to_string()))?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let conn = rustls::ServerConnection::new(Arc::new(config)).map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(rustls::StreamOwned::new(conn, tcp))
    }

    const TEST_CERT_PEM: &[u8] = b"\
-----BEGIN CERTIFICATE-----
MIIBKjCB0qADAgECAgEBMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCTEyNy4wLjAu
MTAgFw0yNDAxMDEwMDAwMDBaGA8yMDk5MDEwMTAwMDAwMFowFDESMBAGA1UEAwwJ
MTI3LjAuMC4xMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEO4eY934FYfWY2Lo5
c5597VyRHOevD2ubzkvEqdnM5F7yAoLhDEYHF+2MDc/07reicblB/cOG6ppn9BaF
B9wzqqMTMBEwDwYDVR0RBAgwBocEfwAAATAKBggqhkjOPQQDAgNHADBEAiAM2KKq
7u+3ymWyVRswFM7dr8E7aTFxNAS8ZOLwVIMYlQIgakdlQXNvbSXmJkzP1hKiKExS
cVBsdGMvFHkpg/Nlb7w=
-----END CERTIFICATE-----
";

    const TEST_KEY_PEM: &[u8] = b"\
-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgI/Z7KjqH/152eXsy
3UtXRL3S7p0rUxP6z3RilZ6D7NyhRANCAAQ7h5j3fgVh9ZjYujlznn3tXJEc568P
a5vOS8Sp2czkXvICguEMRgcX7YwNz/Tut6JxuUH9w4bqmmf0FoUH3DOq
-----END PRIVATE KEY-----
";
}
