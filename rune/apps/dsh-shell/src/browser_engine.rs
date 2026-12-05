//! Embedded interactive Chromium (Edge/Chrome) engine driven over CDP WebSocket
//! streaming BGRA frames into `rune::NativeSurface`.

#![allow(dead_code)]

use base64::Engine;
use rune::native_surface::{ByteFrame, ColorInfo, Format};
use rune::{Key, KeyEvent, Mods, NativeSurface, Waker};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::Message;
use tungstenite::stream::MaybeTlsStream;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone)]
pub(crate) enum BrowserCmd {
    Navigate(String),
    SetHtml(String),
    Back,
    Forward,
    Reload,
    Stop,
    Resize { width: u32, height: u32, dpr: f32 },
    MouseMove { x: f32, y: f32, mods: u32 },
    MouseButton { x: f32, y: f32, button: &'static str, down: bool, clicks: u32, mods: u32 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, mods: u32 },
    Key { down: bool, key: String, text: Option<String>, mods: u32 },
    InsertText(String),
    ImePreedit(String),
    SetSandbox(bool),
    SetColorScheme(bool),
    SetZoom(f32),
    Close,
}

#[derive(Debug, Clone)]
pub(crate) enum BrowserEvent {
    Navigated {
        tab_id: u64,
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
    },
    Loading {
        tab_id: u64,
        loading: bool,
    },
    PopupBlocked {
        tab_id: u64,
        url: String,
    },
    PopupRequested {
        tab_id: u64,
        url: String,
    },
    Error {
        tab_id: u64,
        message: String,
    },
}

struct ChromiumProc {
    child: Child,
    port: u16,
    browser_ws: String,
    profile_dir: PathBuf,
}

impl ChromiumProc {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile_dir);
    }
}

struct EngineInner {
    next_tab_id: u64,
    proc: Option<ChromiumProc>,
    waker: Option<Waker>,
    tabs: HashMap<u64, mpsc::Sender<BrowserCmd>>,
    event_tx: mpsc::Sender<BrowserEvent>,
    event_rx: mpsc::Receiver<BrowserEvent>,
}

#[derive(Clone)]
pub(crate) struct BrowserEngine {
    inner: Arc<Mutex<EngineInner>>,
}

impl std::fmt::Debug for BrowserEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserEngine").finish()
    }
}

impl Default for BrowserEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for BrowserEngine {
    fn drop(&mut self) {
        if Arc::strong_count(&self.inner) == 1 {
            self.shutdown();
        }
    }
}

pub(crate) fn find_chromium_binary() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("DSH_BROWSER_EXE") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates = Vec::new();
    for env_key in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(env_key) {
            let root = Path::new(&base);
            candidates.push(root.join("Microsoft\\Edge\\Application\\msedge.exe"));
            candidates.push(root.join("Google\\Chrome\\Application\\chrome.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

impl BrowserEngine {
    pub(crate) fn new() -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            inner: Arc::new(Mutex::new(EngineInner {
                next_tab_id: 1,
                proc: None,
                waker: None,
                tabs: HashMap::new(),
                event_tx,
                event_rx,
            })),
        }
    }

    pub(crate) fn set_waker(&self, waker: Waker) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.waker = Some(waker);
        }
    }

    pub(crate) fn alloc_tab_id(&self) -> u64 {
        let Ok(mut guard) = self.inner.lock() else {
            return 1;
        };
        let id = guard.next_tab_id;
        guard.next_tab_id += 1;
        id
    }

    pub(crate) fn start_tab(&self, tab_id: u64, sandbox: bool, initial_cmd: Option<BrowserCmd>) -> Option<NativeSurface> {
        if rune::is_headless() {
            return None;
        }
        let surface = NativeSurface::new();
        let (cmd_tx, cmd_rx) = mpsc::channel::<BrowserCmd>();
        if let Some(c) = initial_cmd {
            let _ = cmd_tx.send(c);
        }
        let (event_tx, waker) = {
            let Ok(mut guard) = self.inner.lock() else {
                return None;
            };
            if let Some(w) = &guard.waker {
                surface.set_waker(w.clone());
            }
            guard.tabs.insert(tab_id, cmd_tx);
            (guard.event_tx.clone(), guard.waker.clone())
        };

        let inner = Arc::clone(&self.inner);
        let surf_clone = surface.clone();
        thread::spawn(move || {
            run_tab_worker(tab_id, sandbox, inner, surf_clone, cmd_rx, event_tx, waker);
        });
        Some(surface)
    }

    pub(crate) fn send(&self, tab_id: u64, cmd: BrowserCmd) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        if let Some(tx) = guard.tabs.get(&tab_id) {
            if tx.send(cmd).is_ok() {
                return true;
            }
            guard.tabs.remove(&tab_id);
        }
        false
    }

    pub(crate) fn broadcast(&self, cmd: BrowserCmd) {
        if let Ok(guard) = self.inner.lock() {
            for tx in guard.tabs.values() {
                let _ = tx.send(cmd.clone());
            }
        }
    }

    pub(crate) fn close_tab(&self, tab_id: u64) {
        if let Ok(mut guard) = self.inner.lock()
            && let Some(tx) = guard.tabs.remove(&tab_id)
        {
            let _ = tx.send(BrowserCmd::Close);
        }
    }

    pub(crate) fn drain_events(&self) -> Vec<BrowserEvent> {
        let mut out = Vec::new();
        if let Ok(guard) = self.inner.lock() {
            while let Ok(ev) = guard.event_rx.try_recv() {
                out.push(ev);
            }
        }
        out
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            for (_, tx) in guard.tabs.drain() {
                let _ = tx.send(BrowserCmd::Close);
            }
            if let Some(mut p) = guard.proc.take() {
                p.kill();
            }
        }
    }
}

static LAUNCH_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();

fn ensure_chromium(inner: &Arc<Mutex<EngineInner>>) -> Result<(u16, String), String> {
    let _launch_guard = LAUNCH_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Browser launch lock poisoned".to_string())?;
    if let Ok(mut guard) = inner.lock()
        && let Some(proc_ref) = guard.proc.as_mut()
        && proc_ref.is_alive()
    {
        return Ok((proc_ref.port, proc_ref.browser_ws.clone()));
    }

    let bin = find_chromium_binary().ok_or_else(|| {
        "Microsoft Edge or Google Chrome not found; embedded browser unavailable.".to_string()
    })?;

    let profile_dir = std::env::temp_dir().join(format!("dsh-browser-profile-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&profile_dir);

    let mut cmd = Command::new(&bin);
    cmd.args([
        "--headless=new",
        "--window-size=1280,900",
        "--remote-debugging-port=0",
        "--disable-gpu-compositing",
        "--disable-extensions",
        "--no-first-run",
        "--no-default-browser-check",
        "--mute-audio",
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
    ]);
    cmd.arg(format!("--user-data-dir={}", profile_dir.display()));
    cmd.arg("about:blank");
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch headless browser ({}): {e}", bin.display()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Browser stderr unavailable".to_string())?;

    let (ws_tx, ws_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let reader = BufReader::new(stderr);
        let mut found = false;
        for line in reader.lines().map_while(Result::ok) {
            if !found
                && let Some(idx) = line.find("DevTools listening on ")
            {
                let url = line[idx + "DevTools listening on ".len()..].trim().to_string();
                let _ = ws_tx.send(url);
                found = true;
            }
        }
    });

    let browser_ws = match ws_rx.recv_timeout(Duration::from_secs(12)) {
        Ok(u) => u,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&profile_dir);
            return Err("Timed out waiting for Chromium DevTools port.".to_string());
        }
    };

    let port = browser_ws
        .strip_prefix("ws://127.0.0.1:")
        .or_else(|| browser_ws.strip_prefix("ws://localhost:"))
        .and_then(|rest| rest.split('/').next())
        .and_then(|p| p.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid DevTools URL: {browser_ws}"))?;

    if let Ok(mut guard) = inner.lock() {
        if let Some(old) = guard.proc.as_mut()
            && old.is_alive()
        {
            let res = (old.port, old.browser_ws.clone());
            let _ = child.kill();
            let _ = child.wait();
            return Ok(res);
        }
        guard.proc = Some(ChromiumProc {
            child,
            port,
            browser_ws: browser_ws.clone(),
            profile_dir,
        });
    }
    Ok((port, browser_ws))
}

fn create_page_target(port: u16, browser_ws: &str) -> Result<String, String> {
    let (mut ws, _) =
        tungstenite::connect(browser_ws).map_err(|e| format!("Failed to connect browser CDP channel: {e}"))?;
    let req = json!({
        "id": 1,
        "method": "Target.createTarget",
        "params": { "url": "about:blank" }
    });
    ws.send(Message::Text(req.to_string().into()))
        .map_err(|e| format!("Failed to send Target.createTarget: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(txt)) => {
                if let Ok(v) = serde_json::from_str::<Value>(&txt)
                    && v.get("id").and_then(Value::as_u64) == Some(1)
                {
                    if let Some(tid) = v
                        .get("result")
                        .and_then(|r| r.get("targetId"))
                        .and_then(Value::as_str)
                    {
                        let _ = ws.close(None);
                        return Ok(tid.to_string());
                    }
                    let err = v
                        .get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    return Err(format!("Failed to create page target (port {port}): {err}"));
                }
            }
            Ok(_) => {}
            Err(e) => return Err(format!("Failed to read createTarget response: {e}")),
        }
    }
    Err("Timed out creating browser page target.".to_string())
}

static REQ_SEQ: AtomicU64 = AtomicU64::new(100);

fn next_cdp_id() -> u64 {
    REQ_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// 文档预览（沙箱页）不把每一张截图都送进界面。浏览器标签页仍然逐帧送。
pub(crate) fn push_screencast_frame(document_preview: bool, since_last_ms: u128) -> bool {
    !document_preview || since_last_ms >= 50
}

fn start_screencast<S>(ws: &mut tungstenite::WebSocket<S>, max_w: u32, max_h: u32, document_preview: bool)
where
    S: std::io::Read + std::io::Write,
{
    let mut params = json!({
        "format": "jpeg",
        "quality": if document_preview { 60 } else { 85 },
        "maxWidth": max_w,
        "maxHeight": max_h,
    });
    if document_preview {
        params["everyNthFrame"] = json!(2);
    }
    send_cdp(ws, "Page.startScreencast", params);
}

fn dispatch_mouse_move<S>(ws: &mut tungstenite::WebSocket<S>, x: f32, y: f32, mods: u32)
where
    S: std::io::Read + std::io::Write,
{
    send_cdp(
        ws,
        "Input.dispatchMouseEvent",
        json!({"type": "mouseMoved", "x": x, "y": y, "modifiers": mods}),
    );
}

fn send_cdp<S>(ws: &mut tungstenite::WebSocket<S>, method: &str, params: Value) -> u64
where
    S: std::io::Read + std::io::Write,
{
    let id = next_cdp_id();
    let msg = json!({
        "id": id,
        "method": method,
        "params": params,
    });
    let _ = ws.send(Message::Text(msg.to_string().into()));
    id
}

fn emit(tx: &mpsc::Sender<BrowserEvent>, waker: &Option<Waker>, ev: BrowserEvent) {
    let _ = tx.send(ev);
    if let Some(w) = waker {
        w();
    }
}

#[derive(Clone, Copy)]
enum PendingHistAction {
    UpdateOnly,
    Back,
    Forward,
}

struct TabCleanup(u64, Arc<Mutex<EngineInner>>);

impl Drop for TabCleanup {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.1.lock() {
            guard.tabs.remove(&self.0);
        }
    }
}

fn run_tab_worker(
    tab_id: u64,
    mut sandbox: bool,
    inner: Arc<Mutex<EngineInner>>,
    surface: NativeSurface,
    cmd_rx: mpsc::Receiver<BrowserCmd>,
    event_tx: mpsc::Sender<BrowserEvent>,
    waker: Option<Waker>,
) {
    let _cleanup = TabCleanup(tab_id, Arc::clone(&inner));
    let (port, browser_ws) = match ensure_chromium(&inner) {
        Ok(x) => x,
        Err(e) => {
            emit(&event_tx, &waker, BrowserEvent::Error { tab_id, message: e });
            return;
        }
    };
    let target_id = match create_page_target(port, &browser_ws) {
        Ok(id) => id,
        Err(e) => {
            emit(&event_tx, &waker, BrowserEvent::Error { tab_id, message: e });
            return;
        }
    };
    let page_ws_url = format!("ws://127.0.0.1:{port}/devtools/page/{target_id}");
    let (mut ws, _) = match tungstenite::connect(&page_ws_url) {
        Ok(x) => x,
        Err(e) => {
            emit(
                &event_tx,
                &waker,
                BrowserEvent::Error { tab_id, message: format!("Failed to connect page CDP: {e}") },
            );
            return;
        }
    };

    if let MaybeTlsStream::Plain(tcp) = ws.get_ref() {
        let _ = tcp.set_read_timeout(Some(Duration::from_millis(16)));
    }

    let mut cur_w: u32 = 800;
    let mut cur_h: u32 = 600;
    let mut cur_dpr: f32 = 1.0;
    let mut cur_zoom: f32 = 1.0;
    let mut frame_seq: u64 = 1;
    let mut hist_reqs: HashMap<u64, PendingHistAction> = HashMap::new();
    let mut nav_reqs: HashMap<u64, String> = HashMap::new();
    let mut window_id: Option<u64> = None;

    send_cdp(&mut ws, "Page.enable", json!({}));
    send_cdp(&mut ws, "Network.enable", json!({}));
    send_cdp(&mut ws, "Runtime.enable", json!({}));
    send_cdp(&mut ws, "Target.setDiscoverTargets", json!({"discover": true}));
    let mut win_req_id: Option<u64> = Some(send_cdp(
        &mut ws,
        "Browser.getWindowForTarget",
        json!({"targetId": target_id}),
    ));
    send_cdp(
        &mut ws,
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": cur_w,
            "height": cur_h,
            "screenWidth": cur_w,
            "screenHeight": cur_h,
            "deviceScaleFactor": cur_dpr,
            "mobile": false
        }),
    );
    send_cdp(
        &mut ws,
        "Page.setDownloadBehavior",
        json!({"behavior": if sandbox { "deny" } else { "default" }}),
    );
    start_screencast(&mut ws, cur_w, cur_h, sandbox);
    let mut last_frame_push = Instant::now() - Duration::from_millis(500);
    let mut last_move: Option<(f32, f32, u32)> = None;

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            if let BrowserCmd::MouseMove { x, y, mods } = cmd {
                last_move = Some((x, y, mods));
                continue;
            }
            if let Some((x, y, mods)) = last_move.take() {
                dispatch_mouse_move(&mut ws, x, y, mods);
            }
            match cmd {
                BrowserCmd::Close => {
                    send_cdp(&mut ws, "Page.close", json!({}));
                    let _ = ws.close(None);
                    return;
                }
                BrowserCmd::Navigate(url) => {
                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: true });
                    let id = send_cdp(&mut ws, "Page.navigate", json!({"url": url}));
                    nav_reqs.insert(id, url);
                }
                BrowserCmd::SetHtml(html) => {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(html.as_bytes());
                    let data_url = format!("data:text/html;charset=utf-8;base64,{b64}");
                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: true });
                    let id = send_cdp(&mut ws, "Page.navigate", json!({"url": data_url}));
                    nav_reqs.insert(id, "html".to_string());
                }
                BrowserCmd::Back => {
                    let id = send_cdp(&mut ws, "Page.getNavigationHistory", json!({}));
                    hist_reqs.insert(id, PendingHistAction::Back);
                }
                BrowserCmd::Forward => {
                    let id = send_cdp(&mut ws, "Page.getNavigationHistory", json!({}));
                    hist_reqs.insert(id, PendingHistAction::Forward);
                }
                BrowserCmd::Reload => {
                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: true });
                    send_cdp(&mut ws, "Page.reload", json!({"ignoreCache": false}));
                }
                BrowserCmd::Stop => {
                    send_cdp(&mut ws, "Page.stopLoading", json!({}));
                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                }
                BrowserCmd::Resize { width, height, dpr } => {
                    let nw = width.clamp(120, 3840);
                    let nh = height.clamp(120, 2400);
                    if nw != cur_w || nh != cur_h || (dpr - cur_dpr).abs() > 0.01 {
                        cur_w = nw;
                        cur_h = nh;
                        cur_dpr = dpr.clamp(1.0, 3.0);
                        if let Some(wid) = window_id {
                            send_cdp(
                                &mut ws,
                                "Browser.setWindowBounds",
                                json!({
                                    "windowId": wid,
                                    "bounds": {"width": cur_w, "height": cur_h, "windowState": "normal"}
                                }),
                            );
                        }
                        send_cdp(
                            &mut ws,
                            "Emulation.setDeviceMetricsOverride",
                            json!({
                                "width": cur_w,
                                "height": cur_h,
                                "screenWidth": cur_w,
                                "screenHeight": cur_h,
                                "deviceScaleFactor": cur_dpr,
                                "mobile": false
                            }),
                        );
                        send_cdp(&mut ws, "Page.stopScreencast", json!({}));
                        let max_w = (cur_w as f32 * cur_dpr).round() as u32;
                        let max_h = (cur_h as f32 * cur_dpr).round() as u32;
                        start_screencast(&mut ws, max_w, max_h, sandbox);
                    }
                }
                BrowserCmd::MouseMove { x, y, mods } => dispatch_mouse_move(&mut ws, x, y, mods),
                BrowserCmd::MouseButton { x, y, button, down, clicks, mods } => {
                    let ty = if down { "mousePressed" } else { "mouseReleased" };
                    send_cdp(
                        &mut ws,
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": ty,
                            "x": x,
                            "y": y,
                            "button": button,
                            "clickCount": clicks,
                            "modifiers": mods
                        }),
                    );
                }
                BrowserCmd::Wheel { x, y, dx, dy, mods } => {
                    send_cdp(
                        &mut ws,
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": "mouseWheel",
                            "x": x,
                            "y": y,
                            "deltaX": dx,
                            "deltaY": dy,
                            "modifiers": mods
                        }),
                    );
                }
                BrowserCmd::Key { down, key, text, mods } => {
                    let ty = if down { "keyDown" } else { "keyUp" };
                    let mut p = json!({"type": ty, "key": key, "modifiers": mods});
                    if let Some(vk) = cdp_virtual_key_code(&key) {
                        p["windowsVirtualKeyCode"] = json!(vk);
                        p["nativeVirtualKeyCode"] = json!(vk);
                    }
                    if down && let Some(t) = text {
                        p["text"] = json!(t);
                        p["unmodifiedText"] = json!(t);
                    }
                    send_cdp(&mut ws, "Input.dispatchKeyEvent", p);
                }
                BrowserCmd::InsertText(t) => {
                    send_cdp(&mut ws, "Input.insertText", json!({"text": t}));
                }
                BrowserCmd::ImePreedit(t) => {
                    let pos = t.chars().count();
                    send_cdp(
                        &mut ws,
                        "Input.imeSetComposition",
                        json!({"text": t, "selectionStart": pos, "selectionEnd": pos}),
                    );
                }
                BrowserCmd::SetSandbox(on) => {
                    sandbox = on;
                    send_cdp(
                        &mut ws,
                        "Page.setDownloadBehavior",
                        json!({"behavior": if sandbox { "deny" } else { "default" }}),
                    );
                }
                BrowserCmd::SetColorScheme(dark) => {
                    send_cdp(
                        &mut ws,
                        "Emulation.setEmulatedMedia",
                        json!({
                            "features": [{
                                "name": "prefers-color-scheme",
                                "value": if dark { "dark" } else { "light" }
                            }]
                        }),
                    );
                }
                BrowserCmd::SetZoom(z) => {
                    let clamped = z.clamp(0.5, 2.0);
                    cur_zoom = clamped;
                    send_cdp(
                        &mut ws,
                        "Runtime.evaluate",
                        json!({"expression": format!("document.documentElement.style.zoom = '{clamped:.2}'")}),
                    );
                }
            }
        }
        if let Some((x, y, mods)) = last_move.take() {
            dispatch_mouse_move(&mut ws, x, y, mods);
        }

        loop {
            match ws.read() {
                Ok(Message::Text(txt)) => {
                    let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                        continue;
                    };
                    if let Some(rid) = v.get("id").and_then(Value::as_u64) {
                        if win_req_id == Some(rid) {
                            win_req_id = None;
                            if let Some(wid) = v
                                .get("result")
                                .and_then(|r| r.get("windowId"))
                                .and_then(Value::as_u64)
                            {
                                window_id = Some(wid);
                                send_cdp(
                                    &mut ws,
                                    "Browser.setWindowBounds",
                                    json!({
                                        "windowId": wid,
                                        "bounds": {"width": cur_w, "height": cur_h, "windowState": "normal"}
                                    }),
                                );
                            }
                            continue;
                        }
                        if let Some(_nav_url) = nav_reqs.remove(&rid) {
                            if let Some(err_txt) = v
                                .get("result")
                                .and_then(|r| r.get("errorText"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                                emit(
                                    &event_tx,
                                    &waker,
                                    BrowserEvent::Error {
                                        tab_id,
                                        message: err_txt.to_string(),
                                    },
                                );
                            } else if let Some(err_msg) = v
                                .get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                                emit(
                                    &event_tx,
                                    &waker,
                                    BrowserEvent::Error {
                                        tab_id,
                                        message: err_msg.to_string(),
                                    },
                                );
                            }
                            continue;
                        }
                        if let Some(act) = hist_reqs.remove(&rid)
                            && let Some(res) = v.get("result")
                        {
                            let idx = res.get("currentIndex").and_then(Value::as_u64).unwrap_or(0) as usize;
                            let entries = res.get("entries").and_then(Value::as_array);
                            if let Some(arr) = entries
                                && !arr.is_empty()
                            {
                                let first_real = arr
                                    .iter()
                                    .position(|e| e.get("url").and_then(Value::as_str) != Some("about:blank"))
                                    .unwrap_or(0);
                                match act {
                                    PendingHistAction::Back => {
                                        if idx > first_real
                                            && let Some(eid) = arr[idx - 1].get("id").and_then(Value::as_i64)
                                        {
                                            send_cdp(&mut ws, "Page.navigateToHistoryEntry", json!({"entryId": eid}));
                                        }
                                    }
                                    PendingHistAction::Forward => {
                                        if idx + 1 < arr.len()
                                            && let Some(eid) = arr[idx + 1].get("id").and_then(Value::as_i64)
                                        {
                                            send_cdp(&mut ws, "Page.navigateToHistoryEntry", json!({"entryId": eid}));
                                        }
                                    }
                                    PendingHistAction::UpdateOnly => {}
                                }
                                let cur = arr.get(idx);
                                let url = cur.and_then(|e| e.get("url")).and_then(Value::as_str).unwrap_or("").to_string();
                                let title = cur.and_then(|e| e.get("title")).and_then(Value::as_str).unwrap_or("").to_string();
                                if !url.is_empty() && url != "about:blank" {
                                    emit(
                                        &event_tx,
                                        &waker,
                                        BrowserEvent::Navigated {
                                            tab_id,
                                            url,
                                            title,
                                            can_go_back: idx > first_real,
                                            can_go_forward: idx + 1 < arr.len(),
                                        },
                                    );
                                }
                            }
                        }
                        continue;
                    }

                    let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                    let params = v.get("params").unwrap_or(&Value::Null);
                    match method {
                        "Page.screencastFrame" => {
                            if let Some(sid) = params.get("sessionId").and_then(Value::as_i64) {
                                send_cdp(&mut ws, "Page.screencastFrameAck", json!({"sessionId": sid}));
                            }
                            let since_ms = last_frame_push.elapsed().as_millis();
                            if !push_screencast_frame(sandbox, since_ms) {
                                continue;
                            }
                            if let Some(b64) = params.get("data").and_then(Value::as_str)
                                && let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64)
                                && let Ok(img) = image::load_from_memory(&raw)
                            {
                                let rgba = img.to_rgba8();
                                let (w, h) = rgba.dimensions();
                                let mut buf = rgba.into_raw();
                                for px in buf.chunks_exact_mut(4) {
                                    px.swap(0, 2);
                                }
                                let frame = ByteFrame {
                                    width: w,
                                    height: h,
                                    format: Format::Bgra,
                                    color: ColorInfo::default(),
                                    planes: [buf, Vec::new()],
                                };
                                let fid = frame_seq;
                                frame_seq += 1;
                                let _ = surface.push_bytes(frame, fid);
                                last_frame_push = Instant::now();
                            }
                        }
                        "Page.frameStartedLoading" => {
                            emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: true });
                        }
                        "Page.loadEventFired" | "Page.navigatedWithinDocument" | "Page.frameNavigated" => {
                            let is_top = method != "Page.frameNavigated"
                                || params
                                    .get("frame")
                                    .and_then(|f| f.get("parentId"))
                                    .is_none();
                            let nav_url = params
                                .get("frame")
                                .and_then(|f| f.get("url"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if is_top {
                                if method == "Page.loadEventFired" {
                                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                                }
                                if (cur_zoom - 1.0).abs() > 0.01 && method != "Page.navigatedWithinDocument" {
                                    send_cdp(
                                        &mut ws,
                                        "Runtime.evaluate",
                                        json!({"expression": format!("document.documentElement.style.zoom = '{cur_zoom:.2}'")}),
                                    );
                                }
                                if method != "Page.frameNavigated" || (nav_url != "about:blank" && !nav_url.is_empty()) {
                                    let id = send_cdp(&mut ws, "Page.getNavigationHistory", json!({}));
                                    hist_reqs.insert(id, PendingHistAction::UpdateOnly);
                                }
                            }
                        }
                        "Network.loadingFailed" => {
                            let is_doc = params.get("type").and_then(Value::as_str) == Some("Document");
                            let canceled = params.get("canceled").and_then(Value::as_bool) == Some(true);
                            if is_doc && !canceled {
                                let err_txt = params
                                    .get("errorText")
                                    .and_then(Value::as_str)
                                    .unwrap_or("net::ERR_FAILED")
                                    .to_string();
                                emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                                emit(&event_tx, &waker, BrowserEvent::Error { tab_id, message: err_txt });
                            }
                        }
                        "Page.javascriptDialogOpening" => {
                            // Always dismiss JS dialogs in headless engine to prevent CDP deadlock
                            send_cdp(&mut ws, "Page.handleJavaScriptDialog", json!({"accept": false}));
                            if sandbox {
                                let msg = params.get("message").and_then(Value::as_str).unwrap_or("");
                                emit(
                                    &event_tx,
                                    &waker,
                                    BrowserEvent::PopupBlocked {
                                        tab_id,
                                        url: format!("dialog:{msg}"),
                                    },
                                );
                            }
                        }
                        "Target.targetCreated" => {
                            if let Some(ti) = params.get("targetInfo")
                                && ti.get("openerId").and_then(Value::as_str) == Some(target_id.as_str())
                            {
                                let pop_url = ti.get("url").and_then(Value::as_str).unwrap_or("").to_string();
                                if let Some(tid) = ti.get("targetId").and_then(Value::as_str) {
                                    send_cdp(&mut ws, "Target.closeTarget", json!({"targetId": tid}));
                                }
                                if sandbox {
                                    emit(&event_tx, &waker, BrowserEvent::PopupBlocked { tab_id, url: pop_url });
                                } else if !pop_url.is_empty() && pop_url != "about:blank" {
                                    emit(&event_tx, &waker, BrowserEvent::PopupRequested { tab_id, url: pop_url });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    break;
                }
                Err(_) => {
                    emit(&event_tx, &waker, BrowserEvent::Loading { tab_id, loading: false });
                    emit(
                        &event_tx,
                        &waker,
                        BrowserEvent::Error {
                            tab_id,
                            message: "Browser CDP connection closed".to_string(),
                        },
                    );
                    return;
                }
            }
        }
    }
}

fn cdp_virtual_key_code(key: &str) -> Option<u32> {
    match key {
        "Backspace" => Some(8),
        "Tab" => Some(9),
        "Enter" => Some(13),
        "Escape" => Some(27),
        "PageUp" => Some(33),
        "PageDown" => Some(34),
        "End" => Some(35),
        "Home" => Some(36),
        "ArrowLeft" => Some(37),
        "ArrowUp" => Some(38),
        "ArrowRight" => Some(39),
        "ArrowDown" => Some(40),
        "Insert" => Some(45),
        "Delete" => Some(46),
        _ if key.starts_with('F') => key[1..]
            .parse::<u32>()
            .ok()
            .and_then(|n| (1..=12).contains(&n).then_some(111 + n)),
        _ if key.len() == 1 => {
            let b = key.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                Some(b.to_ascii_uppercase() as u32)
            } else {
                match b {
                    b' ' => Some(32),
                    b';' => Some(186),
                    b'=' => Some(187),
                    b',' => Some(188),
                    b'-' => Some(189),
                    b'.' => Some(190),
                    b'/' => Some(191),
                    b'`' => Some(192),
                    b'[' => Some(219),
                    b'\\' => Some(220),
                    b']' => Some(221),
                    b'\'' => Some(222),
                    _ => None,
                }
            }
        }
        _ => None,
    }
}

pub(crate) fn cdp_modifiers(mods: Mods) -> u32 {
    let mut m = 0u32;
    if mods.alt { m |= 1; }
    if mods.ctrl { m |= 2; }
    if mods.cmd { m |= 4; }
    if mods.shift { m |= 8; }
    m
}

pub(crate) fn map_rune_key_to_cdp(ev: &KeyEvent) -> Option<(String, Option<String>)> {
    match &ev.key {
        Key::Text(t) => {
            if (ev.mods.ctrl || ev.mods.cmd || ev.mods.alt) && !(ev.mods.ctrl && ev.mods.alt) {
                Some((t.clone(), None))
            } else {
                Some((t.clone(), Some(t.clone())))
            }
        }
        Key::Enter => Some(("Enter".to_string(), Some("\r".to_string()))),
        Key::Backspace => Some(("Backspace".to_string(), None)),
        Key::Tab => Some(("Tab".to_string(), Some("\t".to_string()))),
        Key::Escape => Some(("Escape".to_string(), None)),
        Key::Delete => Some(("Delete".to_string(), None)),
        Key::Home => Some(("Home".to_string(), None)),
        Key::End => Some(("End".to_string(), None)),
        Key::PageUp => Some(("PageUp".to_string(), None)),
        Key::PageDown => Some(("PageDown".to_string(), None)),
        Key::Insert => Some(("Insert".to_string(), None)),
        Key::Up => Some(("ArrowUp".to_string(), None)),
        Key::Down => Some(("ArrowDown".to_string(), None)),
        Key::Left => Some(("ArrowLeft".to_string(), None)),
        Key::Right => Some(("ArrowRight".to_string(), None)),
        Key::Function(n) => Some((format!("F{n}"), None)),
        Key::Command(ch) => Some((ch.to_string(), None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_binary_discovery_runs_cleanly() {
        let found = find_chromium_binary();
        if let Some(p) = found {
            assert!(p.is_file());
        }
    }

    #[test]
    fn a_document_preview_does_not_upload_every_screencast_frame() {
        assert!(!push_screencast_frame(true, 0));
        assert!(!push_screencast_frame(true, 49));
        assert!(push_screencast_frame(true, 50));
        assert!(push_screencast_frame(false, 0));
    }

    #[test]
    fn cdp_modifiers_and_key_mapping_match_spec() {
        let mods = Mods { shift: true, cmd: false, alt: true, ctrl: true, logo: false };
        assert_eq!(cdp_modifiers(mods), 1 | 2 | 8);
        let ev = KeyEvent { key: Key::Enter, mods: Mods::default() };
        assert_eq!(map_rune_key_to_cdp(&ev), Some(("Enter".to_string(), Some("\r".to_string()))));
    }
}
