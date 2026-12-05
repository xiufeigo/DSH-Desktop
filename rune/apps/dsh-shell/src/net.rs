//! net：dsh-shell 的后台网络线程。
//! 拥有 HostProcess 启动、认证、mux 连接与全部 RPC；UI 经命令通道驱动，
//! 事件经 NetEvent 通道回流（每推一条唤醒一次 waker，poll 里排空）。
//!
//! ## waterfall 审批应答形状（2026-11-29 实证 + host 源码核对）
//!
//! - `$events` 流下行帧：`{type:"waterfall",event:"approval/request",eventId,agentId,
//!   request:{toolName,callId,reason,displayReason{en,zh}}}`（exactKeys 校验，见
//!   host `dsh-api-gateway` parseRemoteEventFrame）。同流还可能有 `{type:"cancel",eventId}`。
//! - 应答：unary RPC `$events/result`，payload `{args:{clientId,eventId,outcome}}`——
//!   没有 request 包装层，envelope 严格校验 exactKeys[clientId,eventId,outcome]。
//! - outcome 三态（host parseRemoteEventResult）：`{kind:"result",value?}` /
//!   `{kind:"next"}`（传给下一个 listener）/ `{kind:"rejected",error:{name,message,code?,details?}}`。
//! - **关键**：approval 场景下 value 必须是审批四态字符串之一——
//!   批准 `{"kind":"result","value":"allowed-once"}`，拒绝 `{"kind":"result","value":"rejected"}`。
//!   host ApprovalService.decide 把 waterfall 返回值对 `["allowed-once","rejected",
//!   "cancelled","unavailable"]` 词汇表归一化，**任何其他值（含 boolean true）一律落到
//!   "unavailable"（fail closed，等于拒绝）**。wire-facts 早期记录的 `value:true` 批准
//!   是误读：turn 照样 completed（模型收到工具错误继续走），但 approval/decided 的
//!   outcome 实为 "unavailable"，工具并未执行——本文件实证矫正（见 capture 与 stderr 日志）。
//! - clientId 来自 `$events` 流首帧 `{type:"ready",clientId,host:{home}}`。
//!
//! ## 分页（session/page，2026-11-29 探针实证 + host 类型声明核对）
//!
//! - 请求 `{args:{request:{address:{kind:"session",sessionId},throughSeq,beforeSeq?,
//!   maxMessages?,turnWindow?{minMessages,minTurns}}}}`，返回 `{records,hasMore}`。
//! - **throughSeq 固定** = follow opening snapshot 的 cursor（含头日志切点，host 校验
//!   不得大于日志当前 cursor——"through seq N is past cursor M"；-1 = 空切点返回 0 条）。
//!   它不随分页移动；**beforeSeq 才是移动的游标**（排他下界：页 = seq < min(beforeSeq,
//!   throughSeq+1)）。
//! - 页按 append-origin user/assistant message 条数（maxMessages）反向切出，升序连续；
//!   hasMore = 页下界 > 0。翻更老页：beforeSeq = 已加载最老 seq，返回与窗口严格相接、
//!   无重叠。实证样例：deny 会话 26 条，ts=25 bq=14 mm=1 → seqs [11,12,13] hasMore=true。
//! - follow 请求的 request 同样可以带 maxMessages/turnWindow 控制 opening 快照页大小
//!   （实证 mm=2 → snapshot 仅 [16..25] hasMore=true）。省略时 host 默认只留 50 条
//!   message，长回合会从中间切开，用户原话和 turn/start 都不在页里。opening 与翻页
//!   都传官方 HISTORY_PAGE_OPTIONS：maxMessages 500、minMessages 50、minTurns 2。

use dsh_host::{HostProcess, SpawnExtras, SpawnOptions};
use dsh_wire::{Mux, StreamKind, authenticate, http as wire_http, rpc, rpc_with_timeout};
use serde_json::{Value, json};

fn rpc_long(port: u16, cookie: &str, endpoint: &str, payload: Value) -> dsh_wire::Result<Value> {
    rpc_with_timeout(port, cookie, endpoint, payload, std::time::Duration::from_secs(90))
}
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// host 进程的共享所有权槽：net 线程（spawn/重生/崩溃检测/smoke 退出杀）与 UI
/// （窗口关闭时同步杀）共持。Slot 语义——`None` 只在 boot 进行中或已被杀时短暂出现。
/// 锁只做 take/replace/瞬态检查，跨锁无阻塞调用，无死锁面。
pub type SharedHost = Arc<Mutex<Option<HostProcess>>>;

/// 从共享槽取出 host 并在锁外 drop（杀子进程树 + reap）。幂等：谁先取到谁杀，
/// 后到者拿到 None 空转。UI on_close 与 net 的 shutdown/smoke-exit 共用此原语。
pub fn kill_shared_host(host: &SharedHost) {
    let taken = host.lock().ok().and_then(|mut g| g.take());
    drop(taken);
}

pub const DSH_BIN: &str =
    "C:/sensorsdata/main/program/DSH-Desktop/node_modules/@deepseek-ai/dsh/lib/bin.js";
pub const DESKTOP_BOOT_JS: &str =
    "C:/sensorsdata/main/program/DSH-Desktop/scripts/boot-desktop-profile.mjs";

/// 产物 app 目录（`<payload>/app`，内含 `node_modules` 与 `boot-desktop-profile.mjs`）。
///
/// 发现顺序：`DSH_PAYLOAD_APP_DIR`（显式，dev/验证用）→ exe 同级 `app/`（`pack-rune.mjs`
/// 的发布布局）。产物树带裁剪闭包、zod hoist 与 installation resolution cache；实测同一
/// desktop profile 下后端 ready 比 repo 开发树快约 2.1s，所以它优先于 repo 树。
fn payload_app_dir() -> Option<std::path::PathBuf> {
    if let Ok(raw) = std::env::var("DSH_PAYLOAD_APP_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let dir = std::path::PathBuf::from(trimmed);
            if dir.is_dir() {
                return Some(dir);
            }
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.join("app");
    dir.is_dir().then_some(dir)
}

fn payload_dsh_bin(app_dir: &std::path::Path) -> std::path::PathBuf {
    app_dir
        .join("node_modules")
        .join("@deepseek-ai")
        .join("dsh")
        .join("lib")
        .join("bin.js")
}

fn payload_desktop_boot_js(app_dir: &std::path::Path) -> std::path::PathBuf {
    app_dir.join("boot-desktop-profile.mjs")
}

fn payload_node_exe(app_dir: &std::path::Path) -> std::path::PathBuf {
    app_dir.join("..").join("node").join(if cfg!(windows) {
        "node.exe"
    } else {
        "bin/node"
    })
}

/// desktop boot 入口解析顺序：显式 `DSH_DESKTOP_BOOT_JS` → 产物内置入口 → repo 脚本。
fn resolve_desktop_boot_js_with(
    env_override: Option<&str>,
    payload_boot: Option<&str>,
    repo_boot: &str,
) -> String {
    if let Some(p) = env_override.map(str::trim).filter(|s| !s.is_empty())
        && std::path::Path::new(p).is_file()
    {
        return p.to_string();
    }
    if let Some(p) = payload_boot.map(str::trim).filter(|s| !s.is_empty())
        && std::path::Path::new(p).is_file()
    {
        return p.to_string();
    }
    repo_boot.to_string()
}

/// dsh bin 解析顺序：显式 `DSH_BIN_JS` → 产物树 → repo 开发树 → 全局 npm → repo 常量兜底。
fn resolve_dsh_bin_with(
    env_override: Option<&str>,
    payload_bin: Option<&str>,
    repo_bin: &str,
    appdata: Option<&str>,
) -> String {
    if let Some(p) = env_override.map(str::trim).filter(|s| !s.is_empty())
        && std::path::Path::new(p).is_file()
    {
        return p.to_string();
    }
    if let Some(p) = payload_bin.map(str::trim).filter(|s| !s.is_empty())
        && std::path::Path::new(p).is_file()
    {
        return p.to_string();
    }
    if std::path::Path::new(repo_bin).is_file() {
        return repo_bin.to_string();
    }
    if let Some(app) = appdata.map(str::trim).filter(|s| !s.is_empty()) {
        let global = std::path::Path::new(app)
            .join("npm")
            .join("node_modules")
            .join("@deepseek-ai")
            .join("dsh")
            .join("lib")
            .join("bin.js");
        if global.is_file() {
            return global.to_string_lossy().replace('\\', "/");
        }
    }
    repo_bin.to_string()
}

pub(crate) fn resolve_dsh_bin() -> String {
    let env_override = std::env::var("DSH_BIN_JS").ok();
    let appdata = std::env::var("APPDATA").ok();
    // 产物优先：exe 同级 app/ 或 DSH_PAYLOAD_APP_DIR 指向的那棵树。
    let payload_bin = payload_app_dir()
        .map(|dir| payload_dsh_bin(&dir))
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().replace('\\', "/"));
    resolve_dsh_bin_with(
        env_override.as_deref(),
        payload_bin.as_deref(),
        DSH_BIN,
        appdata.as_deref(),
    )
}

fn resolve_node_exe() -> String {
    if let Ok(p) = std::env::var("DSH_NODE_EXE")
        && std::path::Path::new(&p).is_file()
    {
        return p;
    }
    // 产物自带的 node 与产物树配套（`<payload>/app` + `<payload>/node`）。
    if let Some(dir) = payload_app_dir() {
        let bundled = payload_node_exe(&dir);
        if bundled.is_file() {
            return bundled.to_string_lossy().into_owned();
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir.join("node").join(if cfg!(windows) { "node.exe" } else { "bin/node" });
        if bundled.is_file() {
            return bundled.to_string_lossy().into_owned();
        }
    }
    "node".to_string()
}

fn resolve_spawn_plan_with(
    env_profile: Option<&str>,
    desktop_pkg_exists: bool,
    boot_js_exists: bool,
    dsh_bin: &str,
    desktop_boot_js: &str,
) -> (String, String) {
    let profile = env_profile
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if desktop_pkg_exists && boot_js_exists {
                "desktop".to_string()
            } else {
                "web".to_string()
            }
        });
    let script = if profile.eq_ignore_ascii_case("desktop") && boot_js_exists {
        desktop_boot_js.to_string()
    } else {
        dsh_bin.to_string()
    };
    (script, profile)
}

pub(crate) fn resolve_spawn_plan() -> (String, String) {
    let env_profile = std::env::var("DSH_PROFILE").ok();
    let desktop_pkg_exists = resolve_dsh_home_dir()
        .map(|h| h.join("profiles").join("desktop").join("package.json").is_file())
        .unwrap_or(false);
    let boot_js_env = std::env::var("DSH_DESKTOP_BOOT_JS").ok();
    let payload_boot = payload_app_dir()
        .map(|dir| payload_desktop_boot_js(&dir))
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().replace('\\', "/"));
    let boot_js = resolve_desktop_boot_js_with(
        boot_js_env.as_deref(),
        payload_boot.as_deref(),
        DESKTOP_BOOT_JS,
    );
    let boot_js_exists = std::path::Path::new(&boot_js).is_file();
    let dsh_bin = resolve_dsh_bin();
    resolve_spawn_plan_with(
        env_profile.as_deref(),
        desktop_pkg_exists,
        boot_js_exists,
        &dsh_bin,
        &boot_js,
    )
}

pub(crate) fn extract_stream_error(v: &Value, max_len: usize) -> String {
    if let Some(msg) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .or_else(|| v.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return msg.chars().take(max_len).collect();
    }
    preview(v, max_len)
}

/// host spawn 参数单源：首次 boot 与崩溃重生共用。
fn spawn_host() -> std::io::Result<HostProcess> {
    #[cfg(target_os = "android")]
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "android client does not spawn a node host",
        ));
    }
    #[cfg(not(target_os = "android"))]
    {
    // 全文搜索启用：host 部署默认 `openAt: never`（cordis.patch.yml 实证——
    // 搜索是 opt-in），启用路径是官方文档化的 `--patch` overlay 机制。
    // 按 web 部署自己的 restatement 形状：`:memory:` + `first-search`——
    // 首次搜索才 import node:sqlite，Node 22 启动保持安静；launcher_args
    // 只作用于我们 spawn 的 host 进程，不侵入用户共享的 profile 配置。
    let overlay = std::env::temp_dir().join("dsh-shell-host-patch.yml");
    let yaml = concat!(
        "# dsh-shell 生成：启用全文会话搜索 + 运行期调优（上游源码不动）\n",
        "# 形状照 web 部署 restatement——:memory: + first-search（cordis.patch.yml 文档实证）\n",
        "# overlay 语义：条目级合并、config 整块替换——必填字段必须原样重述，否则 host 拒绝启动。\n",
        "- id: session-query-sqlite\n",
        "  config:\n",
        "    path: ':memory:'\n",
        "    openAt: first-search\n",
        "    # 冷会话 follow 复用的已准备 observation 数（默认 5）。本机实测 5→32：\n",
        "    # 6 个大会话轮转时 follow 冷开 81ms→47ms、二次 80ms→44ms。\n",
        "    preparedSessionCacheSize: 32\n",
        "    # 批量冷读并发（默认 4）；list 热读约 -9%。\n",
        "    persistedReadConcurrency: 8\n",
        "- id: session-persistence-jsonl\n",
        "  config:\n",
        "    root: !!js dshHomePath('sessions')\n",
        "    # 列表 header/stat 并发上限（默认 3）。\n",
        "    listConcurrency: 16\n",
    );
    if let Err(e) = std::fs::write(&overlay, yaml) {
        eprintln!("[dsh-shell] host patch overlay 写入失败（搜索与调优配置不生效）: {e}");
    }
    let overlay_str = overlay.to_string_lossy().replace('\\', "/");
    let (bin_js, profile_name) = resolve_spawn_plan();
    let node_exe = resolve_node_exe();
    HostProcess::spawn_ext(
        &SpawnOptions {
            bin_js: &bin_js,
            node: &node_exe,
            dsh_home: None,
            profile: Some(profile_name.as_str()),
            boot_timeout: Duration::from_secs(90),
        },
        &SpawnExtras {
            env: Vec::new(),
            // cordis-plugin-loader 的 fast path；本机实测启动约 -50ms（Tauri/CLI 路径早已加）。
            node_args: vec!["--expose-internals"],
            // 同步消费：spawn_ext 返回前 launcher_args 已用完，局部借用生命周期足够。
            launcher_args: vec!["--patch", overlay_str.as_str()],
            args: Vec::new(),
        },
    )
    }
}

/// modelCatalog 的一组（provider 维度）模型。serde 全字段解析实证见 wire-facts。
/// catalog 单模型：reasoning 元数据随 catalog 下发（wire schema 实证
/// ModelCatalogModel.reasoning = {efforts:[{id,name,description?}], defaultEffort?}）——
/// 无 reasoning 键 = 模型不支持 effort 维度（UI 隐藏选择器）。
#[derive(Debug, Clone)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub efforts: Vec<(String, String)>,
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CatalogGroup {
    pub id: String,
    pub name: String,
    /// CatalogModel 集——efforts 空 = 不支持 effort 维度。
    pub models: Vec<CatalogModel>,
}

/// session/modelCatalog 的 UI 侧投影：default 是 host 级默认（新会话继承），
/// groups 是全部可选模型（按 provider 分组）。
#[derive(Debug, Clone)]
pub struct CatalogInfo {
    /// "provider/model" 组合串（selectModel 需要拆开的两半）。
    pub default_spec: Option<String>,
    pub groups: Vec<CatalogGroup>,
}

/// permissionPresets/catalog 选项与目录。
#[derive(Debug, Clone)]
pub struct PermissionOption {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PermissionCatalog {
    pub options: Vec<PermissionOption>,
    #[allow(dead_code)]
    pub default_options: Vec<PermissionOption>,
    #[allow(dead_code)]
    pub default_preset: String,
}

/// /open-in-app/apps + /open-in-app/icon/<id> 缓存项。
#[derive(Debug, Clone)]
pub struct OpenInAppInfo {
    pub id: String,
    pub icon_png: Option<Vec<u8>>,
}

/// session/workspacePathApplications 返回项（针对文件/目录的具体关联应用）。
#[derive(Debug, Clone)]
pub struct WorkspacePathApp {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    #[allow(dead_code)]
    pub icon_data_url: Option<String>,
}

/// sessionReferenceResolver/candidates 候选。
#[derive(Debug, Clone)]
pub struct SessionRefCandidate {
    #[allow(dead_code)]
    pub mention: String,
    pub session_id: String,
    pub label: String,
    pub display_title: Option<String>,
    #[allow(dead_code)]
    pub cwd: Option<String>,
    pub same_workspace: bool,
}

#[derive(Debug, Clone)]
pub enum GoalActionKind {
    Get,
    Edit { id: String, revision: u64, objective: String },
    Pause { id: String, revision: u64 },
    Resume { id: String, revision: u64 },
    Clear { id: String, revision: u64 },
}

/// UI → net 命令。
#[derive(Debug)]
pub enum Cmd {
    /// 选择会话模型：provider/model 两半（catalog 的 group.id / model.id）。
    SelectModel { session_id: String, provider: String, model: String, effort: Option<String> },
    /// 归档会话（host 的"删除"语义是归档——durable 日志不销毁）。
    ArchiveSession { session_id: String, stop_activity: bool },
    UnarchiveSession { session_id: String },
    PinSession { session_id: String },
    UnpinSession { session_id: String },
    RenameSession { session_id: String, title: String },
    RenameWorkspace { workspace_id: String, title: String },
    CreateWorkspace { path: String },
    DeleteWorkspace { workspace_id: String },
    /// 官方 workspace 行尾新会话：session/create 直传 workspaceId（而非仅靠 cwd 归组）。
    CreateSessionInWorkspace { workspace_id: String },
    /// messageFeedback/put：评价 assistant 消息。rating: "positive"|"negative"；
    /// version 是乐观并发键——首评 None（wire ifVersion=null），改评带现版本。
    FeedbackPut {
        session_id: String,
        message_id: String,
        rating: String,
        version: Option<String>,
        category: Option<String>,
        note: Option<String>,
    },
    /// messageFeedback/delete：撤销评价（同评分再点=toggle off 的官方语义）。
    FeedbackDelete { session_id: String, message_id: String, version: String },
    /// messageFeedback/list：会话打开时拉既有评价（刷新归属态）。
    FeedbackList { session_id: String },
    /// 中断会话当前生成（session/cancel——idle 也返回 accepted，host 幂等）。
    CancelSession { session_id: String },
    /// 分支会话（session/fork）——官方「Branch into a new conversation」等价面：
    /// atSeq 分支点（assistant 行 seq——在该消息处切开）；None=fork 最新末端。
    ForkSession { session_id: String, at_seq: Option<u64> },
    /// 移除排队输入（session/updateQueue remove）——确认经 splice 回声被动到达。
    RemoveQueued { session_id: String, item_id: String },
    /// 编辑排队输入（session/updateQueue edit）——text 替换项全文；确认同经 splice 回声。
    EditQueued { session_id: String, item_id: String, text: String },
    /// 执行斜杠命令（commands/execute）——line 含前导斜杠；NoMatch 时 UI 回退 prompt。
    RunCommand { session_id: String, line: String },
    /// 拉取会话命令目录（commands/list）——自动补全数据源，UI 懒触发去重。
    FetchCommands { session_id: String },
    /// skills/list：会话可用 skill 目录（斜杠菜单候选源——上游 skill 触发符是 "/"）。
    FetchSkills { session_id: String },
    /// agentPresets/list：全局 agent 预设目录（Standard mode 菜单数据源）——非 scope 参。
    FetchAgentPresets,
    /// agentPresets/select：会话级预设切换（agentId scope）——mid-session 可能被 locked（上游约束）。
    SelectAgentPreset { session_id: String, preset: String },
    RefreshSessions,
    /// 全文搜索会话内容：session/search {query} → {items:[{sessionId,snippet}],hasMore}。
    SearchSessions { query: String },
    /// 建新会话：cwd 空串 = host 默认（spawn 目录）——wire schema 全 optional。
    CreateSession { cwd: String },
    /// follow 会话时间线。parent_id 非空 = subagent 子会话——address 换
    /// kind:"subagent" 寻址（实证：kind:"session" 直 follow 子会话报错）。
    Follow { id: String, parent_id: Option<String> },
    /// images/files 都是 base64（UI 侧编码好——net 只做拼形）；
    /// file_receipts 是 eager upload 已取得的 receiptId；mode ∈ "queue" | "steer"。
    Prompt {
        session_id: String,
        text: String,
        images: Vec<(String, String, String)>,
        files: Vec<(String, String)>,
        file_receipts: Vec<String>,
        mode: String,
    },
    InitializeDefaultWorkspace,
    FetchOpenInApps,
    OpenInApp { app_id: String, path: String },
    FetchPathApps { path: String },
    OpenWorkspacePath { path: String, application: Option<String>, reveal: bool },
    UploadFileBinary { session_id: String, local_id: u64, name: String, bytes: Vec<u8> },
    SessionRefCandidates { session_id: String, query: String },
    SteerQueued { session_id: String, item_id: String },
    GoalAction { session_id: String, kind: GoalActionKind },
    SessionFeedback { session_id: String, category: Option<String>, text: Option<String> },
    ExportSession { session_id: String, dest_path: String },
    FetchChangesSummary { session_id: String, seq: u64 },
    FetchChangesDiff { session_id: String, seq: u64, index: usize },
    OpenChangedFile { session_id: String, seq: u64, index: usize },
    WorkspaceFilesList { session_id: String, path: String },
    WorkspaceFilesRead { session_id: String, path: String, offset: Option<u64>, limit: Option<u64>, append: bool },
    WorkspaceFilesReadBytes { session_id: String, path: String },
    OfficeRender { session_id: String, path: String },
    FetchRemoteImage { url: String },
    WorkspaceFilesStat { session_id: String, path: String },
    WorkspaceFilesWatch { session_id: String, path: String },
    WorkspaceFilesUnwatch { session_id: String, path: String },
    TerminalLoadEnv { session_id: String },
    TerminalCreate { session_id: String, id: String, cols: u16, rows: u16, shell_path: Option<String> },
    TerminalAttach { session_id: String, id: String },
    #[allow(dead_code)]
    TerminalDetach { id: String },
    TerminalWrite { session_id: String, id: String, data: String },
    TerminalResize { #[allow(dead_code)] session_id: String, id: String, cols: u16, rows: u16 },
    TerminalRename { session_id: String, id: String, title: String },
    TerminalClose { session_id: String, id: String },
    FetchSubagentSnapshot { session_id: String, parent_id: String },
    CloseSubagentStream { subagent_id: String },
    SubagentPrompt { parent_session_id: String, child_session_id: String, text: String, delivery: String },
    SubagentInterrupt { parent_session_id: String, child_session_id: String },
    /// 人本取消后台任务（job.kill RPC）——终局由 roster 流回推。
    KillJob { session_id: String, job_id: String },
    /// @ 文件提及候选查询——响应回显 query 供 UI 丢弃过期帧。
    FileRefs { session_id: String, query: String },
    /// 展开观察一个任务的输出（job/follow 流）——v1 单任务展开语义：跟随新的即弃旧的。
    FollowJob { session_id: String, job_id: String },
    /// 收起任务输出观察。
    UnfollowJob,

    /// 回答 waterfall：value 是 outcome 的返回值——审批用词汇表字符串
    ///（"allowed-once"/"rejected"），user-questions 用 `{"answers":[…]}` 对象。
    AnswerWaterfall { event_id: String, value: Value },
    RejectWaterfall { event_id: String, name: String, code: String, message: String },
    /// 翻更老一页历史：through_seq = follow opening 的固定 cursor（cut），
    /// before_seq = 已加载最老 seq（排他——页覆盖严格更老的事件）。
    LoadOlder { session_id: String, through_seq: i64, before_seq: i64 },
    // ── Wave 5: 设置 / 凭据 / 账号 / 模型 / 插件 / 自动化 / 目录浏览器 ──
    FetchSettings,
    MutateSettings { ns: String, ops: Value, expected_revision: Option<u64> },
    UpdateSettings { ns: String, patch: Value, expected_revision: Option<u64> },
    OpenSettingsDocument,
    DescribeCredentials { refs: Vec<String> },
    SetCredential { cred_ref: String, value: String },
    UnsetCredential { cred_ref: String },
    ListConfigurableProviders,
    DiscoverModels {
        settings_ns: String,
        provider: Option<String>,
        base_url: Option<String>,
        api: Option<String>,
        api_key: Option<String>,
    },
    FetchAccountState,
    AccountStartSignIn { callback_origin: String },
    AccountCancelSignIn { attempt_id: String },
    AccountSignOut,
    FetchPluginsAll,
    FetchPluginTabsData,
    FetchMeterQuota { provider: String, model: String, force: bool },
    MeterSaveSetup { family: String, cookie: String },
    MeterStartLogin { family: String },
    MeterCancelLogin { family: String },
    MeterSyncEdge { family: String },
    MeterGatewayAction { payload: Value },
    RemoteSaveConfig { payload: Value },
    RemoteRestart,
    SetBundleEnabled { name: String, enabled: bool },
    SetPluginEnabled { id: String, enabled: bool },
    InspectPluginSpec { spec: String, registry: Option<String> },
    InstallPluginBundle {
        spec: String,
        registry: Option<String>,
        request_id: String,
        approved_builds: Option<Vec<String>>,
    },
    CancelPluginInstall { request_id: String },
    RemovePluginBundle { name: String },
    FetchBundleDetail { name: String, language: String },
    CheckBundleVersions { name: String },
    UpdatePluginBundle { name: String, version: String, registry: Option<String> },
    FetchPluginMarketIndexes,
    SearchPluginMarket { url: String, text: String, category: Option<String> },
    SetPluginMarketIndexes { urls: Vec<String> },
    FetchSchedules,
    FetchScheduleHistory { session_id: String, id: String, limit: u32, before: Option<String>, append: bool },
    UpdateSchedule {
        id: String,
        expected_updated_at: Option<String>,
        title: Option<String>,
        prompt: Option<String>,
        timing: Option<Value>,
        active: Option<bool>,
    },
    DeleteSchedule {
        id: String,
        expected_updated_at: Option<String>,
    },
    RunScheduleNow { id: String },
    ClearInactiveSchedules,
    DirPickerList { path: Option<String> },
    DirPickerPreview { path: String },
    DirPickerCreate { path: String, name: String },
    RestartHost,
    ReadAgentPreset { preset_id: String },
    FetchLlmProviders,
    ReadSessionAttachment { session_id: String, attachment_id: String },
    CheckRunningAccountTasks,
    RefreshCatalog,
    SetLocale(String),
    /// UI 提交一条已解析的直连或 FRP 链接。网络线程持有套接字，把 cookie 写回事件。
    Connect(dsh_wire::Link),
    Shutdown,
}

/// 壳持有的远程会话。Ready 里的 origin 是 `scheme://host:port`，cookie 是握手拿到的那一张。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    Idle,
    Opening,
    Ready { origin: String, cookie: String },
    Failed { message: String },
}

/// net → UI 事件。
/// workspace 投影条目（workspace/follow baseline.items/upsert 同形——
/// wire 实证：path 是 canonical 目录，sessionIds 为手工序（新会话 prepend，
/// insertSessionBefore 重排），membership 由 cwd 精确匹配裁决）。
#[derive(Debug, Clone)]
pub struct WorkspaceInfo {
    pub id: String,
    pub path: String,
    pub title: String,
    pub session_ids: Vec<String>,
}

fn parse_workspace(v: &Value) -> Option<WorkspaceInfo> {
    let id = v.get("workspaceId").and_then(Value::as_str)?.to_string();
    let path = v.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    let title = v.get("title").and_then(Value::as_str).unwrap_or("").to_string();
    let session_ids = v
        .get("sessionIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    Some(WorkspaceInfo { id, path, title, session_ids })
}

pub enum NetEvent {
    /// 远程会话相位。网络线程在握手结束后写入 cookie。
    Session(Session),
    /// job/list roster 整集替换（空 vec = 无任务——条带隐藏信号）。
    JobsRoster { jobs: Vec<JobInfo> },
    /// fileReferences/list 响应：query 回显防过期（快速键入时乱序帧丢弃）。
    FileRefs { query: String, results: Vec<(String, bool)> },
    /// job/follow output 帧：文本追加（chunks 已拼合）+ lossy 标记（retention 丢头）。
    JobOutput { append: String, lossy: bool },
    /// job/follow opened 锚：重置累积输出（重连/重开语义——from 之前的一概不知）。
    JobOutputReset,
    /// 认证完成；host 进程在共享槽里（UI close 时经 `kill_shared_host` 同步杀）。
    Booted { port: u16, host: SharedHost, web_url: String },
    BootFailed(String),
    MuxReady,
    /// modelCatalog 查询结果（每次 mux 连通后重查——host 重启后配置可能变）。
    ModelCatalog(CatalogInfo),
    /// selectModel RPC 结果。
    ModelSelected { session_id: String, result: Result<(), String> },
    /// 归档会话全集更新：workspace/follow baseline、增量 archived 帧与
    /// archiveSession RPC 响应同形（全量集合语义，直接替换）。
    ArchivedSessions(Vec<String>),
    /// pin 全集更新：workspace/follow baseline/pinned 增量与 pin/unpin echo
    /// 同形携带全集（most-recently-pinned-first——排序键即数组序）。
    PinnedSessions(Vec<String>),
    /// workspace 全集更新（durable order 语义——baseline.items 数组序 +
    /// order 帧 workspaceIds 重排；upsert/remove 增量维护后全集上行）。
    Workspaces(Vec<WorkspaceInfo>),
    /// workspace/delete RPC 终局——Dialog 的 pending/error 语义依赖显式结果；
    /// 成功后的 remove 全集仍经 workspace/follow 被动确认。
    WorkspaceDeleteResult { workspace_id: String, result: Result<(), String> },
    /// archiveSession RPC 失败（成功时集合经 ArchivedSessions 到达）。
    ArchiveError { session_id: String, error: String },
    /// 账号投影（account/getProfile+getBalance 双查合一）——侧栏底部用户卡片数据源。
    /// 两次 RPC 任一失败则整体静默（账号卡本就是锦上添花，不扰主流程）。
    AccountProfile { name: String, contact: String, balance: String, avatar_url: String },
    /// session/fork 终局：成功给新会话 id（UI 随即选中——分支即上下文）。
    ForkResult { result: Result<String, String> },
    /// session/cancel RPC 结果。accepted=true 只代表 host 受理中断意图——
    /// 真正的终局确认是 follow 流的 turn/end reason（aborted 家族，wire-facts 实证）。
    CancelResult { session_id: String, result: Result<(), String> },
    /// session/updateQueue RPC 结果——仅错误需要 surfacing（成功经 splice 回声确认）。
    QueueUpdated { session_id: String, result: Result<(), String> },
    /// commands/execute 终局：line 回显供 NoMatch 回退（UI 重发为普通 prompt）。
    CommandResult { session_id: String, line: String, result: Result<CommandOutcome, String> },
    /// commands/list 目录：自动补全数据源（(name, description) 对）。
    CommandCatalog { session_id: String, result: Result<Vec<(String, String)>, String> },
    SkillCatalog { session_id: String, result: Result<Vec<(String, String, bool)>, String> },
    /// agentPresets/list 终局。
    AgentPresetRoster { result: Result<Vec<AgentPresetInfo>, String> },
    /// agentPresets/select 终局——错误（locked/invalid）落行。
    AgentPresetSelected { session_id: String, result: Result<(), String> },
    /// messageFeedback/list 终局：(messageId, rating, version) 三元组——评价归属态恢复。
    FeedbackRatings { session_id: String, ratings: Vec<(String, String, String)> },
    /// put/delete 终局：Some((rating,version))=put 成功版本回写；None=delete 成功。
    FeedbackDone { session_id: String, message_id: String, result: Result<Option<(String, String)>, String> },
    /// `api-session/added` emit：会话创建（本端或他端）——summary 全量上行。
    /// 形状实证：args[0] = {sessionId,updatedAt,agentAvailable,running,blank,cwd,
    /// projections{values{title|null,…}}}。标题初始常为 null（LLM 后补）。
    SessionUpsert { info: SessionInfo },
    /// session/rename RPC 终局：权威 title 回写（emit 再广播只是确认副本）。
    SessionRenamed { session_id: String, result: Result<String, String> },
    /// `api-session/status` emit：args=[sessionId, running]——生成启停脉冲。
    SessionRunning { session_id: String, running: bool },
    /// `api-session/removed` emit：args[0]=sessionId——dispose 即移除（归档不触发）。
    SessionRemoved { session_id: String },
    /// `api-session/activity` emit：args=[sessionId, epochMillis]——活跃脉冲，排序键。
    SessionActivity { session_id: String, at: u64 },
    /// session/search 结果：query 回显供过期守卫（旧查询后到则丢弃）。
    SearchResults { query: String, result: Result<(Vec<(String, String)>, bool), String> },
    Sessions(Vec<SessionInfo>),
    SessionCreated(String),
    CreateSessionFailed(String),
    FollowItem { session_id: String, value: Value },
    /// session_id 保留 wire 对称性（handler 抑制流噪声后不读——语义锚留档）。
    #[allow(dead_code)]
    FollowEnd { session_id: String },
    FollowError { session_id: String, error: String },
    Global(Value),
    /// waterfall 下行帧原文（`{type:"waterfall",event,eventId,agentId,request}`）。
    Waterfall(Value),
    /// host 取消了一个进行中的 waterfall（`{type:"cancel",eventId}`）。
    WaterfallCancel { event_id: String },
    /// 我们的 $events/result 应答的 RPC 结果。
    WaterfallAnswered { event_id: String, result: Result<(), String> },
    PromptResult { session_id: String, result: Result<Value, String> },
    DefaultWorkspaceInitialized { workspace: Option<WorkspaceInfo>, error: Option<String> },
    PermissionCatalog(PermissionCatalog),
    OpenInApps(Vec<OpenInAppInfo>),
    OpenInAppResult { app_id: String, result: Result<(), String> },
    PathAppsLoaded { path: String, apps: Vec<WorkspacePathApp> },
    OpenWorkspacePathResult { result: Result<(), String> },
    FileUploadDone { session_id: String, local_id: u64, result: Result<String, String> },
    SessionRefCandidates { query: String, candidates: Vec<SessionRefCandidate> },
    GoalActivation { session_id: String, active: bool },
    GoalActionResult { session_id: String, result: Result<(), String> },
    SessionFeedbackResult { result: Result<(), String> },
    SessionExportResult { result: Result<String, String> },
    ChangesSummaryLoaded { session_id: String, seq: u64, result: Result<ChangesSummary, String> },
    ChangesDiffLoaded { session_id: String, seq: u64, index: usize, result: Result<ChangesDiff, String> },
    WorkspaceFilesListed { session_id: String, path: String, result: Result<WorkspaceDirListing, String> },
    WorkspaceFilesRead { session_id: String, path: String, append: bool, result: Result<WorkspaceFileText, String> },
    WorkspaceFilesBytesRead { session_id: String, path: String, result: Result<WorkspaceFileBytes, String> },
    OfficeRendered { session_id: String, path: String, result: Result<WorkspaceFileBytes, String> },
    RemoteImageLoaded { url: String, result: Result<Vec<u8>, String> },
    WorkspaceFilesStated { session_id: String, path: String, result: Result<WorkspaceFileStat, String> },
    WorkspaceFileChanged { session_id: String, path: String, absolute_path: String, version: Option<String>, absent: bool },
    TerminalEnvLoaded { session_id: String, env: Result<TerminalEnv, String>, shells: Vec<TerminalShell>, terminals: Vec<TerminalInfo> },
    TerminalCreated { session_id: String, id: String, result: Result<TerminalInfo, String> },
    TerminalFrame { id: String, frame: TerminalFrameKind },
    TerminalWriteError { id: String, error: String },
    TerminalClosed { id: String, result: Result<(), String> },
    SubagentFollowItem { subagent_id: String, value: Value },
    SubagentFollowError { subagent_id: String, error: String },
    SubagentActionResult { child_id: String, result: Result<(), String> },
    /// session/page 成功：records 与增量帧同形（`{type:"event",event}`）。
    /// through_seq 回显请求时的 cut——重同步会重设 cut，UI 借此丢弃过期页。
    PageLoaded { session_id: String, records: Vec<Value>, has_more: bool, through_seq: i64 },
    PageError { session_id: String, error: String },
    // ── Wave 5 ──
    SettingsLoaded(Result<SettingsSnapshot, String>),
    SettingsMutated { ns: String, result: Result<SettingsNamespaceView, String> },
    SettingsDocOpened(Result<(), String>),
    CredentialsLoaded(Result<std::collections::HashMap<String, CredentialStatus>, String>),
    CredentialUpdated { cred_ref: String, result: Result<(), String> },
    ConfigurableProviders(Result<Vec<ConfigurableProvider>, String>),
    #[allow(dead_code)]
    ModelsDiscovered { settings_ns: String, result: Result<Vec<DiscoveredModel>, String> },
    AccountStateUpdated(Result<AccountStateDto, String>),
    PluginsLoaded {
        bundles: Result<Vec<BundleInfoDto>, String>,
        plugins: Result<Vec<PluginEntryDto>, String>,
        inventory: Result<PluginInventorySnapshotDto, String>,
        registries: Result<PluginRegistriesDto, String>,
        desktop_extra: Vec<DesktopProfilePluginDto>,
    },
    MeterQuota(Option<MeterQuotaDto>),
    PluginTabsLoaded {
        meter_providers: Option<Value>,
        meter_balances: Vec<(String, MeterQuotaDto)>,
        remote_config: Option<Value>,
        remote_status: Option<Value>,
    },
    MeterOpResult {
        ok: bool,
        message: String,
    },
    MeterLoginPhase {
        family: String,
        phase: String,
        message: String,
    },
    RemoteOpResult {
        ok: bool,
        message: String,
    },
    SettingsDocumentChanged,
    PluginOpDone { message: Result<String, String> },
    PluginToggleDone { is_bundle: bool, target: String, message: Result<String, String> },
    PluginBundleUpdated { name: String, message: Result<String, String> },
    PluginInspected(Result<Value, String>),
    PluginInstallFinished { request_id: String, result: Result<Value, String> },
    PluginManagerChanged,
    BundleDetailLoaded { name: String, result: Result<Option<String>, String> },
    BundleVersionsLoaded { name: String, result: Result<BundleVersionsDto, String> },
    PluginMarketIndexesLoaded(Result<Vec<MarketIndexSummaryDto>, String>),
    PluginMarketSearchLoaded { url: String, result: Result<MarketSearchResultDto, String> },
    PluginMarketIndexesSaved(Result<Vec<String>, String>),
    SchedulesLoaded(Result<Vec<ScheduleEntryDto>, String>),
    ScheduleHistoryLoaded { id: String, append: bool, result: Result<ScheduleHistoryPageDto, String> },
    ScheduleMutated { id: String, result: Result<String, String> },
    SchedulesCleared(Result<u64, String>),
    ScheduleChanged,
    DirPickerListed(Result<DirPickerListing, String>),
    DirPickerPreviewLoaded { path: String, result: Result<Vec<DirPickerEntry>, String> },
    DirPickerCreated(Result<String, String>),
    AgentPresetDetail { preset_id: String, result: Result<String, String> },
    LlmProvidersLoaded(Result<Vec<(String, String)>, String>),
    SessionAttachmentLoaded { session_id: String, attachment_id: String, result: Result<(String, Vec<u8>), String> },
    RunningAccountTasks(Option<bool>),
    ModelCatalogError(String),
    Error(String),
    /// mux 死亡（终止事件或 channel 断开），net 进入自动重连——UI 转降级态，
    /// 待决 waterfall 句柄随连接作废应清除。reason 是诊断串（close code/io error）。
    MuxDied { reason: String },
    /// host 进程死亡被检出，net 正在重生它（之后自动重认证+重连）。
    HostRestarting,
    /// host 重生且重认证成功（新 port/token）。mux 重连随后发生，MuxReady 才真正恢复。
    HostRestarted { port: u16, web_url: String },
}

/// mux 连接状态机：Live 持全部按连接有效的句柄（流 id 随连接作废），
/// Dead 只记重试节拍。follow_session 是跨连接存活的**期望状态**——重连成功后
/// 按期望重新 open follow 流，opening snapshot 驱动 UI 侧权威重同步。
struct Live {
    mux: Mux,
    events_sid: String,
    /// workspace/follow 流：baseline 给 archivedSessionIds/pinnedSessionIds 全集
    ///（wire-facts 实证形状），归档状态的唯一权威来源。
    workspace_sid: String,
    follow_sid: Option<String>,
    /// job/list 流：与 follow 同生命周期（会话切换即换开）——roster 是整集替换帧，
    /// 重连后首帧即真相（上游 service.d.ts 注释实证），无需增量合并。
    jobs_sid: Option<String>,
    /// job/follow 输出观察流：v1 单任务——随展开开关，与 roster 流独立生命周期。
    job_follow_sid: Option<String>,
    /// workspaceFiles/changes 监听流（stream_id -> (session_id, path)）。
    file_watch_sids: std::collections::HashMap<String, (String, String)>,
    /// terminal/attach 双向流（stream_id -> terminal_id）。
    terminal_attach_streams: std::collections::HashMap<String, String>,
    /// 每终端上行序列号（从 1 严格递增，见 dsh-api-terminal-controller 协议）。
    terminal_attach_seq: std::collections::HashMap<String, u64>,
    /// terminal/environment 返回的每帧最大输入字节数（按会话缓存）。
    terminal_max_input_bytes: std::collections::HashMap<String, usize>,
    /// terminal/retain 保活流（terminal_id -> stream_id）。
    terminal_retain_sids: std::collections::HashMap<String, String>,
    /// 右侧栏 subagent 预览 session/follow 流（stream_id -> child_id）。
    subagent_follow_sids: std::collections::HashMap<String, String>,
}

enum MuxConn {
    Live(Live),
    Dead { attempt: u32, next_attempt: Instant },
}

/// 重连退避：200ms 起步 ×2，封顶 3.2s（attempt≥4 后恒定）。loopback 连接失败
/// 是即时的（connection refused），退避只为不在 host 重启窗口内空转刷日志。
fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(200u64 << attempt.min(4))
}

/// 在 live 连接上按期望状态开 follow 流（先 cancel 旧流）。期望本身由调用方维护。
fn open_follow(live: &mut Live, session_id: &str, parent_id: Option<&str>) {
    if let Some(old) = live.follow_sid.take() {
        live.mux.cancel_stream(&old);
    }
    for (sid, _) in live.file_watch_sids.drain() {
        live.mux.cancel_stream(&sid);
    }
    for (sid, _) in live.terminal_attach_streams.drain() {
        live.mux.cancel_stream(&sid);
    }
    live.terminal_attach_seq.clear();
    for (sid, _) in live.subagent_follow_sids.drain() {
        live.mux.cancel_stream(&sid);
    }
    live.follow_sid = Some(live.mux.open_stream("session/follow", follow_request_payload(session_id, parent_id)));
    if let Some(old) = live.jobs_sid.take() {
        live.mux.cancel_stream(&old);
    }
    // job/list roster 流：后台任务（bash job/subagent）的会话级花名册。
    // payload 形状与 session/follow 同构（typert args.request 包装，实证 schema 只有 sessionId）。
    live.jobs_sid = Some(
        live.mux.open_stream("job/list", json!({"args": {"request": {"sessionId": session_id}}})),
    );
}

/// 后台任务花名册行（job/list 帧的 JobView 子集——output 坐标系 v2 follow 才用）。
/// schema 实证：dsh-jobs/view.d.ts——status 五态、progress 进度行、detail 终局原因。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct JobInfo {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub status: String,
    pub progress: Option<String>,
    pub detail: Option<String>,
}

impl JobInfo {
    /// job.list rows 帧整集解析——schema 外字段缺席容忍（上游随时加键）。
    pub fn parse_roster(frame: &Value) -> Vec<JobInfo> {
        frame
            .get("jobs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|j| {
                        Some(JobInfo {
                            id: j.get("id").and_then(Value::as_str)?.to_string(),
                            kind: j.get("kind").and_then(Value::as_str).unwrap_or("").to_string(),
                            label: j.get("label").and_then(Value::as_str).unwrap_or("").to_string(),
                            status: j.get("status").and_then(Value::as_str).unwrap_or("running").to_string(),
                            progress: j.get("progress").and_then(Value::as_str).map(str::to_string),
                            detail: j.get("detail").and_then(Value::as_str).map(str::to_string),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    /// 生成中标记：session/list 的 running 键与 api-session/status emit 双源。
    pub running: bool,
    /// 未启动标记（blank=true = 零 turn——agent preset 可切换窗口期；
    /// 启动后 host 锁死 agent-preset/locked 实证）。
    pub blank: bool,
    /// 会话工作目录：summary 的 cwd 键（可能缺席——空串语义=未知/host 默认）。
    pub cwd: String,
    /// 最近活跃时间戳（epoch millis）：sidebar 排序键——api-session/added 的
    /// updatedAt 实证是数字（1795958638010）；session/list 防御容忍 ISO 字符串。
    pub updated_at: u64,
    /// 父会话 id：subagent 子会话与 fork 分支会话均可能携带（api-session/added 的
    /// parentSessionId——capture 帧级证据）；空串 = 独立顶层会话。
    pub parent_id: String,
    /// 会话来源标记：`""`（普通/fork 会话）或 `"subagent"`（子智能体）。
    /// 上游仅 `origin == "subagent"` 在侧栏隐藏且 follow 走 subagent 寻址，
    /// fork 会话与父会话同为顶层 `kind: "session"`。
    pub origin: String,
}

impl SessionInfo {
    pub fn is_subagent(&self) -> bool {
        self.origin == "subagent"
    }
}

/// mux item 帧 payload 解包，容忍两种 wire 形状：
/// 现行 wire 的 MuxEvent.value 是整帧 `{type:"item",streamId,value:{…}}`（取内层 value），
/// wire 重构后可能直接给内层 payload（原样返回）。判别：同时有 streamId 与 value 键
/// 且 type 是 item/end/error 的，视为外层帧。内层 payload（snapshot/event/emit/
/// waterfall/ready/cancel）不同时具备这三个特征，不会误判。
pub fn payload(frame: &Value) -> Value {
    let looks_outer = frame.get("streamId").is_some()
        && frame.get("value").is_some()
        && matches!(frame.get("type").and_then(Value::as_str), Some("item" | "end" | "error"));
    if looks_outer { frame.get("value").cloned().unwrap_or(Value::Null) } else { frame.clone() }
}

/// 从 session/list 的返回里防御式抠出会话数组。
/// 真实形状未 documentation-driven 确认过：可能是数组本身，也可能包在
/// `sessions`/`items`/`list`/`value` 之类的键下。
/// updatedAt 解析：session/list 与 api-session/added 双路实证都是 epoch millis
/// 数字（1795958284035）——ISO 字符串形状只在 workspace baseline items 见过，
/// 不属此类型域。防御缺席归 0（排最后，不错误）。
/// messageFeedback/list 条目扫描：(messageId, rating, version) 三元组——
/// 三键缺一即跳过（容错：list 结果外壳形状未逐帧实证，数组定位靠多键试探）。
fn scan_feedback_entries(arr: &[Value], out: &mut Vec<(String, String, String)>) {
    for it in arr {
        let mid = it.get("messageId").and_then(Value::as_str).unwrap_or("");
        let rating = it.get("rating").and_then(Value::as_str).unwrap_or("");
        let ver = it.get("version").and_then(Value::as_str).unwrap_or("");
        if !mid.is_empty() && !rating.is_empty() {
            out.push((mid.to_string(), rating.to_string(), ver.to_string()));
        }
    }
}

fn parse_updated_at(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

pub fn parse_session_list(value: &Value) -> Vec<SessionInfo> {
    eprintln!("[dsh-shell] session/list raw value: {}", preview(value, 600));
    let array = if let Some(a) = value.as_array() {
        Some(a.clone())
    } else {
        ["sessions", "items", "list", "value", "result"]
            .iter()
            .find_map(|k| value.get(*k).and_then(Value::as_array).cloned())
    };
    let Some(items) = array else { return Vec::new() };
    items
        .iter()
        .filter_map(|it| {
            let id = it
                .get("sessionId")
                .or_else(|| it.get("id"))
                .or_else(|| it.get("session_id"))
                .and_then(Value::as_str)?
                .to_string();
            // 实证：标题在 projections.values.title（session/list items）。
            let title = it
                .get("projections")
                .and_then(|p| p.get("values"))
                .and_then(|v| v.get("title"))
                .and_then(Value::as_str)
                .or_else(|| it.get("title").and_then(Value::as_str))
                .or_else(|| it.get("name").and_then(Value::as_str))
                .or_else(|| it.get("summary").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let running = it.get("running").and_then(Value::as_bool) == Some(true);
            let cwd = it.get("cwd").and_then(Value::as_str).unwrap_or("").to_string();
            let updated_at = it.get("updatedAt").map(parse_updated_at).unwrap_or(0);
            let parent_id = it.get("parentSessionId").and_then(Value::as_str).unwrap_or("").to_string();
            let origin = it.get("origin").and_then(Value::as_str).unwrap_or("").to_string();
            Some(SessionInfo { id, title, running,
                    blank: it.get("blank").and_then(Value::as_bool) == Some(true), cwd, updated_at, parent_id, origin })
        })
        .collect()
}

pub fn preview(v: &Value, max: usize) -> String {
    let s = v.to_string();
    if s.len() <= max { s } else { format!("{}…(+{} bytes)", dsh_session::reduce::floor_char_boundary(&s, max), s.len() - max) }
}

fn send(ui: &mpsc::Sender<NetEvent>, waker: &rune::Waker, ev: NetEvent) {
    if ui.send(ev).is_ok() {
        (waker)();
    }
}

fn list_sessions(port: u16, cookie: &str) -> Result<Vec<SessionInfo>, String> {
    let v = rpc(port, cookie, "session/list", json!({"args":{"_request":{}}}))
        .map_err(|e| format!("session/list: {e}"))?;
    Ok(parse_session_list(&v))
}

fn create_session_in_workspace(port: u16, cookie: &str, workspace_id: &str) -> Result<String, String> {
    let payload = json!({"args":{"request":{"workspaceId": workspace_id}}});
    let v = rpc(port, cookie, "session/create", payload).map_err(|e| format!("session/create: {e}"))?;
    v.get("sessionId")
        .or_else(|| v.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("session/create: no sessionId in {}", preview(&v, 300)))
}

fn create_session(port: u16, cookie: &str, cwd: Option<&str>) -> Result<String, String> {
    // cwd 缺席=host 默认（spawn 目录）——wire schema 全 optional（typert 实证）。
    let request = match cwd {
        Some(c) if !c.trim().is_empty() => json!({"cwd": c.trim()}),
        _ => json!({}),
    };
    let v = rpc(port, cookie, "session/create", json!({"args":{"request": request}}))
        .map_err(|e| format!("session/create: {e}"))?;
    v.get("sessionId")
        .or_else(|| v.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("session/create: no sessionId in {}", preview(&v, 300)))
}

fn send_prompt(
    port: u16,
    cookie: &str,
    session_id: &str,
    text: &str,
    images: &[(String, String, String)],
    files: &[(String, String)],
    file_receipts: &[String],
    mode: &str,
) -> Result<Value, String> {
    // content 块数组（typert schema 实证）：image 块 `{type,mediaType,data,name?}`，
    // file 块走 receipt 制（含 eager upload 预取与兜底按需上传），text 块殿后。
    let mut content: Vec<Value> = Vec::new();
    for receipt in file_receipts {
        content.push(json!({"type":"file","receiptId": receipt}));
    }
    for (name, b64) in files {
        let receipt = upload_file(port, cookie, session_id, name, b64)?;
        content.push(json!({"type":"file","receiptId": receipt}));
    }
    content.extend(images.iter().map(|(media_type, name, b64)| {
        json!({"type":"image","mediaType": media_type,"data": b64,"name": name})
    }));
    if !text.is_empty() {
        content.push(json!({"type":"text","text": text}));
    }
    let send_mode = if mode == "steer" { "steer" } else { "queue" };
    let payload = json!({"args":{"request":{
        "requestId": uuid::Uuid::new_v4().to_string(),
        "sessionId": session_id,
        "mode": send_mode,
        "content": content,
    }}});
    rpc(port, cookie, "session/prompt", payload).map_err(|e| format!("session/prompt: {e}"))
}

/// `$events/result`：回答 waterfall。outcome 一律 `{kind:"result",value}`——
/// 审批的 value 是词汇表字符串（之外归一化 "unavailable"=fail closed，见模块文档）；
/// user-questions 的 value 是 `{"answers":[{id,selected,custom?}]}`（host
/// dsh-user-questions answerSchema 形状）。
/// job.kill RPC——人本取消后台任务。schema 实证（types.d.ts）：
/// `{sessionId, jobId}` → `{outcome: "requested"|"already-finished"}`。fire-and-log：
/// 终局由 roster 流回推（整集替换帧），无需等响应同步 UI。
fn kill_job(port: u16, cookie: &str, session_id: &str, job_id: &str) -> Result<Value, String> {
    rpc(
        port,
        cookie,
        "job/kill",
        json!({"args": {"request": {"sessionId": session_id, "jobId": job_id}}}),
    )
    .map_err(|e| format!("job/kill: {e}"))
}

/// fileUploads/upload RPC——文件附件的 staged 上传（receipt 制）。
/// wire 实证（typert.remote-client.d.ts）：(agentId, request{data,name?}) → {receiptId, file}；
/// receiptId 是 agent scope 内的一次性授权——上传与 prompt 必须同会话。
fn upload_file(port: u16, cookie: &str, session_id: &str, name: &str, data_b64: &str) -> Result<String, String> {
    let v = rpc(
        port,
        cookie,
        "fileUploads/upload",
        json!({"args": {"agentId": session_id, "request": {"data": data_b64, "name": name}}}),
    )
    .map_err(|e| format!("fileUploads/upload: {e}"))?;
    v.get("receiptId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("fileUploads/upload: no receiptId in {}", preview(&v, 200)))
}

/// fileReferences/list RPC——@ 文件提及的候选发现（host 侧索引/排序/排除全包）。
/// envelope 实证待定：参数 wire 名 agentId+query（typert.host.js 元数据）——
/// agentId 在单 agent 会话模型下即 sessionId（实证校准点）。
fn list_file_references(port: u16, cookie: &str, session_id: &str, query: &str) -> Result<Value, String> {
    rpc(
        port,
        cookie,
        "fileReferences/list",
        json!({"args": {"agentId": session_id, "query": query}}),
    )
    .map_err(|e| format!("fileReferences/list: {e}"))
}

fn answer_waterfall(port: u16, cookie: &str, client_id: &str, event_id: &str, value: &Value) -> Result<(), String> {
    let payload = json!({"args":{
        "clientId": client_id,
        "eventId": event_id,
        "outcome": {"kind": "result", "value": value},
    }});
    eprintln!("[dsh-shell] waterfall: answering eventId={event_id} value={}", preview(value, 120));
    rpc(port, cookie, "$events/result", payload)
        .map(|v| eprintln!("[dsh-shell] waterfall: answer accepted, response {}", preview(&v, 160)))
        .map_err(|e| format!("$events/result: {e}"))
}

fn reject_waterfall(
    port: u16,
    cookie: &str,
    client_id: &str,
    event_id: &str,
    name: &str,
    code: &str,
    message: &str,
) -> Result<(), String> {
    let payload = json!({"args":{
        "clientId": client_id,
        "eventId": event_id,
        "outcome": {
            "kind": "rejected",
            "error": {
                "name": name,
                "message": message,
                "code": code,
            }
        },
    }});
    eprintln!("[dsh-shell] waterfall: rejecting eventId={event_id} code={code}");
    rpc(port, cookie, "$events/result", payload)
        .map(|v| eprintln!("[dsh-shell] waterfall: rejection accepted, response {}", preview(&v, 160)))
        .map_err(|e| format!("$events/result: {e}"))
}

/// 官方 `HISTORY_PAGE_OPTIONS`：最多 500 条 message，凑满 50 条且见到 2 个
/// turn/start 后才在回合边界收页。只有一个长回合时不会中途截断。
fn history_page_window() -> Value {
    let mut min_messages = 50u64;
    let mut min_turns = 2u64;
    // `DSH_SHELL_HISTORY_WINDOW=<minMessages>,<minTurns>` 覆盖两个下限（maxMessages 保持 500）。
    // 实测 20,1：开场快照 2.14MB→0.54MB、host 冷开 47ms→21ms；代价是开场只留最后一个回合，
    // 更早历史靠 session/page 翻页取。默认保持官方 50,2。
    if let Ok(raw) = std::env::var("DSH_SHELL_HISTORY_WINDOW") {
        let mut parts = raw.split(',').map(|s| s.trim().parse::<u64>().ok());
        if let (Some(Some(mm)), Some(Some(mt))) = (parts.next(), parts.next())
            && mm > 0
            && mm <= 500
            && mt > 0
        {
            min_messages = mm;
            min_turns = mt;
        }
    }
    json!({
        "maxMessages": 500,
        "turnWindow": {"minMessages": min_messages, "minTurns": min_turns},
    })
}

/// session/page：翻更老一页。through_seq 固定（follow opening 的 cursor），
/// before_seq 排他（页 = seq < before_seq）。页窗口与 opening 快照相同。
fn load_page(port: u16, cookie: &str, session_id: &str, through_seq: i64, before_seq: i64) -> Result<(Vec<Value>, bool), String> {
    let window = history_page_window();
    let payload = json!({"args":{"request":{
        "address": {"kind": "session", "sessionId": session_id},
        "throughSeq": through_seq,
        "beforeSeq": before_seq,
        "maxMessages": window["maxMessages"],
        "turnWindow": window["turnWindow"],
    }}});
    let v = rpc(port, cookie, "session/page", payload).map_err(|e| format!("session/page: {e}"))?;
    let records = v.get("records").and_then(Value::as_array).cloned().unwrap_or_default();
    let has_more = v.get("hasMore").and_then(Value::as_bool) == Some(true);
    Ok((records, has_more))
}

/// session/follow 开流 payload。默认带官方整轮窗口。`DSH_SHELL_PAGE_MM=<n>`
/// 测试钩子改成 maxMessages=n、minTurns=1，用来在小会话上验证翻页。
fn follow_request_payload(session_id: &str, parent_id: Option<&str>) -> Value {
    // subagent 子会话寻址（schema 实证）：kind:"subagent" + 父子双 id + mode。
    // mode 用 "unknown"——客户端不知子会话续命性，host 侧按实际模式解析；
    // 直 follow 子会话的实现定义就是观察已发生的流，one-shot/continuable 差异
    // 只在 subagents/prompt 追加时才关键。
    let address = match parent_id {
        Some(pid) if !pid.is_empty() => json!({
            "kind": "subagent", "parentSessionId": pid, "childSessionId": session_id, "mode": "unknown",
        }),
        _ => json!({"kind": "session", "sessionId": session_id}),
    };
    let window = history_page_window();
    let mut request = json!({"address": address, "assistantStream": true});
    request["maxMessages"] = window["maxMessages"].clone();
    request["turnWindow"] = window["turnWindow"].clone();
    if let Ok(mm) = std::env::var("DSH_SHELL_PAGE_MM")
        && let Ok(n) = mm.parse::<u64>()
        && n > 0
    {
        request["maxMessages"] = json!(n);
        request["turnWindow"] = json!({"minMessages": n, "minTurns": 1});
    }
    json!({"args": {"request": request}})
}

/// session/cancel `{request:{sessionId}}` → `{accepted:true}`——idle 会话同样
/// 受理（wire-facts 实证），UI 无需预判 running。accepted 是中断意图的受理回执，
/// 不是终局：turn/end 的 aborted reason 才是。
fn cancel_session(port: u16, cookie: &str, session_id: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"sessionId": session_id}}});
    rpc(port, cookie, "session/cancel", payload)
        .map(|v| eprintln!("[dsh-shell] cancel: response {}", preview(&v, 120)))
        .map_err(|e| format!("session/cancel: {e}"))
}

/// session/updateQueue `{sessionId,itemId,action:{kind:"remove"}}` → `{accepted:true}`
///（typert schema 实证；edit 动作同端点但 UI 暂不支持排队项编辑）。
/// 确认路径与 model/select 同构：splice 回声经 follow 流折回即生效证据。
fn remove_queued(port: u16, cookie: &str, session_id: &str, item_id: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"sessionId": session_id, "itemId": item_id, "action": {"kind": "remove"}}}});
    rpc(port, cookie, "session/updateQueue", payload)
        .map(|v| eprintln!("[dsh-shell] queue: remove response {}", preview(&v, 120)))
        .map_err(|e| format!("session/updateQueue: {e}"))
}

/// edit 动作：`{kind:"edit", content:[{type:"text",text}]}`——全文替换（schema 实证）。
fn edit_queued(port: u16, cookie: &str, session_id: &str, item_id: &str, text: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"sessionId": session_id, "itemId": item_id,
        "action": {"kind": "edit", "content": [{"type": "text", "text": text}]}}}});
    rpc(port, cookie, "session/updateQueue", payload)
        .map(|v| eprintln!("[dsh-shell] queue: edit response {}", preview(&v, 120)))
        .map_err(|e| format!("session/updateQueue: {e}"))
}

/// workspace/archiveSession `{request:{sessionId}}` → `{archivedSessionIds[]}`
///（typert 描述符形状；host 的"删除"语义是归档——durable 日志不销毁）。
/// 活跃会话会被 `workspace/session-active` 拒绝，stopActivity 可强制——shell 不强制，
/// 归档失败原样报给 UI（用户先停止生成再归档，语义更清晰）。
fn archive_session(
    port: u16,
    cookie: &str,
    session_id: &str,
    stop_activity: bool,
) -> Result<Vec<String>, String> {
    let mut req = json!({"sessionId": session_id});
    if stop_activity {
        req["stopActivity"] = json!(true);
    }
    let payload = json!({"args":{"request": req}});
    let v = rpc(port, cookie, "workspace/archiveSession", payload)
        .map_err(|e| format!("workspace/archiveSession: {e}"))?;
    Ok(v.get("archivedSessionIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default())
}

/// pin/unpin 同形：echo 全量 pinnedSessionIds（最新 pin 在前——数组序即排序键）。
/// session/fork：分支新会话（wire schema 实证 {sessionId, atSeq?} → {sessionId}）。
fn fork_session(port: u16, cookie: &str, session_id: &str, at_seq: Option<u64>) -> Result<String, String> {
    let mut req = json!({"sessionId": session_id});
    if let Some(s) = at_seq {
        req["atSeq"] = json!(s);
    }
    let payload = json!({"args":{"request": req}});
    let v = rpc(port, cookie, "session/fork", payload).map_err(|e| format!("session/fork: {e}"))?;
    v.get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "session/fork: missing sessionId in result".to_string())
}

fn pin_session(port: u16, cookie: &str, session_id: &str) -> Result<Vec<String>, String> {
    let payload = json!({"args":{"request":{"sessionId": session_id}}});
    let v = rpc(port, cookie, "workspace/pinSession", payload).map_err(|e| format!("workspace/pinSession: {e}"))?;
    Ok(v.get("pinnedSessionIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default())
}

fn unpin_session(port: u16, cookie: &str, session_id: &str) -> Result<Vec<String>, String> {
    let payload = json!({"args":{"request":{"sessionId": session_id}}});
    let v = rpc(port, cookie, "workspace/unpinSession", payload).map_err(|e| format!("workspace/unpinSession: {e}"))?;
    Ok(v.get("pinnedSessionIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default())
}

/// unarchive 与 archive 同形（echo 全量 archivedSessionIds——单 RPC 即权威，
/// 无需 workspace/follow 流）。
fn unarchive_session(port: u16, cookie: &str, session_id: &str) -> Result<Vec<String>, String> {
    let payload = json!({"args":{"request":{"sessionId": session_id}}});
    let v = rpc(port, cookie, "workspace/unarchiveSession", payload).map_err(|e| format!("workspace/unarchiveSession: {e}"))?;
    Ok(v.get("archivedSessionIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default())
}

/// session/search：`{query}` → `{items:[{sessionId,snippet}],hasMore}`（typert schema 实证）。
/// 返回 (sessionId, snippet) 对；hasMore 分页暂不支持（v1 一页足够定位）。
fn search_sessions(port: u16, cookie: &str, query: &str) -> Result<(Vec<(String, String)>, bool), String> {
    let payload = json!({"args":{"request":{"query": query}}});
    let v = rpc(port, cookie, "session/search", payload).map_err(|e| format!("session/search: {e}"))?;
    let has_more = v.get("hasMore").and_then(Value::as_bool).unwrap_or(false);
    let items = v
        .get("items")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|it| {
            let id = it.get("sessionId").and_then(Value::as_str)?.to_string();
            let snip = it.get("snippet").and_then(Value::as_str).unwrap_or("").to_string();
            Some((id, snip))
        }).collect())
        .unwrap_or_default();
    Ok((items, has_more))
}

/// commands/list：`{agentId}` → `[{name, description, input?}]`——会话可用命令目录
///（typert schema 实证；注册随 profile/插件配置变化，是斜杠路由的权威判定源）。
fn list_commands(port: u16, cookie: &str, session_id: &str) -> Result<Vec<(String, String)>, String> {
    let payload = json!({"args":{"agentId": session_id}});
    let v = rpc(port, cookie, "commands/list", payload).map_err(|e| format!("commands/list: {e}"))?;
    Ok(v.as_array()
        .map(|a| a.iter().filter_map(|it| {
            let name = it.get("name").and_then(Value::as_str)?.to_string();
            let desc = it.get("description").and_then(Value::as_str).unwrap_or("").to_string();
            Some((name, desc))
        }).collect())
        .unwrap_or_default())
}

/// skills/list：`{"args":{"request":{"sessionId"}}}` → `{skills:[{name,description,modelInvocable}]}`
///（typert：parameters wire name 是 request——与 feedback 同 envelope 族，区别于 commands 的
/// agentId 位置参）。modelInvocable=false 的 skill 仅用户可引——上游菜单标注 "user only"，
/// 此处只取 (name, description) 二元组，标注留给 UI 文案。
#[derive(Debug, Clone)]
pub struct AgentPresetInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_default: bool,
    pub broken: Option<String>,
}

/// agentPresets/list：无参全局 RPC。响应 domain union 钻孔 + presets 数组解析。
fn list_agent_presets(port: u16, cookie: &str) -> Result<Vec<AgentPresetInfo>, String> {
    let v = rpc(port, cookie, "agentPresets/list", json!({"args": {}})).map_err(|e| format!("agentPresets/list: {e}"))?;
    let inner = v.get("value").filter(|x| x.is_object()).cloned().unwrap_or_else(|| v.clone());
    let mut out = Vec::new();
    if let Some(arr) = inner.get("presets").and_then(Value::as_array) {
        for p in arr {
            let id = p.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            if id.is_empty() {
                continue;
            }
            let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let desc = p.get("description").and_then(Value::as_str).unwrap_or("").to_string();
            let is_default = p.get("isDefault").and_then(Value::as_bool).unwrap_or(false);
            let broken = p
                .get("broken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            out.push(AgentPresetInfo {
                id,
                name,
                description: desc,
                is_default,
                broken,
            });
        }
    }
    Ok(out)
}

fn read_agent_preset(port: u16, cookie: &str, preset_id: &str) -> Result<String, String> {
    let v = rpc(port, cookie, "agentPresets/read", json!({"args": {"agentPreset": preset_id}}))
        .map_err(|e| format!("agentPresets/read: {e}"))?;
    if let Some(err) = v.get("error").filter(|x| !x.is_null()) {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("读取预设失败");
        return Err(msg.to_string());
    }
    let inner = v.get("value").filter(|x| x.is_object()).unwrap_or(&v);
    let content = inner
        .get("content")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| serde_json::to_string_pretty(inner).ok())
        .unwrap_or_default();
    Ok(content)
}

fn list_llm_providers(port: u16, cookie: &str) -> Result<Vec<(String, String)>, String> {
    let v = rpc(port, cookie, "llm/listProviders", json!({"args": {}}))
        .map_err(|e| format!("llm/listProviders: {e}"))?;
    if let Some(err) = v.get("error").filter(|x| !x.is_null()) {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("读取提供商列表失败");
        return Err(msg.to_string());
    }
    let arr = v
        .as_array()
        .or_else(|| v.get("value").and_then(Value::as_array))
        .or_else(|| v.get("providers").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for it in arr {
        let Some(id) = it.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let name = it.get("name").and_then(Value::as_str).unwrap_or(id).to_string();
        out.push((id.to_string(), name));
    }
    Ok(out)
}

fn read_session_attachment(port: u16, cookie: &str, session_id: &str, attachment_id: &str) -> Result<(String, Vec<u8>), String> {
    use base64::Engine as _;
    let payload = json!({"args": {"request": {"sessionId": session_id, "attachmentId": attachment_id}}});
    let v = rpc(port, cookie, "session/attachment", payload)
        .map_err(|e| format!("session/attachment: {e}"))?;
    if let Some(err) = v.get("error").filter(|x| !x.is_null()) {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("读取附件失败");
        return Err(msg.to_string());
    }
    let inner = v.get("value").filter(|x| x.is_object()).unwrap_or(&v);
    let media_type = inner
        .get("attachment")
        .and_then(|a| a.get("mediaType").or_else(|| a.get("mimeType")))
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream")
        .to_string();
    let raw = inner
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "session/attachment: missing data field".to_string())?;
    let b64 = raw.split_once(";base64,").map(|(_, d)| d).unwrap_or(raw).trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("session/attachment decode: {e}"))?;
    Ok((media_type, bytes))
}

fn list_skills(port: u16, cookie: &str, session_id: &str) -> Result<Vec<(String, String, bool)>, String> {
    let payload = json!({"args":{"request":{"sessionId": session_id}}});
    let v = rpc(port, cookie, "skills/list", payload).map_err(|e| format!("skills/list: {e}"))?;
    let arr = v.get("skills").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(arr.iter().filter_map(|it| {
        let name = it.get("name").and_then(Value::as_str)?.to_string();
        let desc = it.get("description").and_then(Value::as_str).unwrap_or("").to_string();
        let invocable = it.get("modelInvocable").and_then(Value::as_bool).unwrap_or(true);
        Some((name, desc, invocable))
    }).collect())
}

/// commands/execute 终局：斜杠命令的执行裁决（host 实证形状——
/// result = undefined | {commandId, result:{kind:success|error, text?}}）。
#[derive(Debug)]
pub enum CommandOutcome {
    /// 命令匹配并已执行——text 是反馈（如 `/permission` 无参返回当前值+可用集）。
    Matched { text: Option<String>, error: bool },
    /// 未匹配：语法非命令或名称未注册——调用方应回退为普通 prompt。
    NoMatch,
}

/// commands/execute：`{agentId, line, submittedAttachments}` 三独立参数
///（typert 描述符实证——scope context:agent wire:agentId；session 即 agent）。
/// 斜杠命令是 host 侧执行系统（command/run+done 会话事件对），prompt 路径不拦截。
fn execute_command(port: u16, cookie: &str, session_id: &str, line: &str) -> Result<CommandOutcome, String> {
    let payload = json!({"args":{"agentId": session_id, "line": line, "submittedAttachments": []}});
    let v = rpc(port, cookie, "commands/execute", payload).map_err(|e| format!("commands/execute: {e}"))?;
    if v.is_null() {
        return Ok(CommandOutcome::NoMatch);
    }
    let result = v.get("result").cloned().unwrap_or(Value::Null);
    let kind = result.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind.is_empty() {
        return Ok(CommandOutcome::NoMatch);
    }
    let text = result.get("text").and_then(Value::as_str).map(str::to_string);
    Ok(CommandOutcome::Matched { text, error: kind == "error" })
}

/// session/rename：`{sessionId,title}` → `{title,seq}`（wire-facts 已确认）。
/// 返回权威 title——host 可能规范化（trim 等），UI 以回值为准。
fn rename_session(port: u16, cookie: &str, session_id: &str, title: &str) -> Result<String, String> {
    let payload = json!({"args":{"request":{"sessionId": session_id, "title": title}}});
    let v = rpc(port, cookie, "session/rename", payload).map_err(|e| format!("session/rename: {e}"))?;
    v.get("title").and_then(Value::as_str).map(str::to_string)
        .ok_or_else(|| format!("session/rename: 结果缺 title 字段: {v}"))
}

/// workspace/rename：`{args:{request:{workspaceId,title}}}`——形状经
/// ws-rename-probe 对运行中 host 实证（upsert 增量经 follow 回流即确认）。
/// 错误族：workspace/not-found、workspace/name-conflict（types.d.ts 词汇）。
fn rename_workspace(port: u16, cookie: &str, workspace_id: &str, title: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"workspaceId": workspace_id, "title": title}}});
    rpc(port, cookie, "workspace/rename", payload).map_err(|e| format!("workspace/rename: {e}"))?;
    Ok(())
}

/// workspace/create：`{args:{request:{path}}}`——create-or-resolve 幂等语义
/// （commands.d.ts 实证：既存路径返回既有注册）。返回 workspaceId 供日志。
fn create_workspace(port: u16, cookie: &str, path: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"path": path}}});
    rpc(port, cookie, "workspace/create", payload).map_err(|e| format!("workspace/create: {e}"))?;
    Ok(())
}

/// workspace/delete：`{workspaceId}` → `{deleted:true}`；workspace/follow remove 是权威回声。
fn delete_workspace(port: u16, cookie: &str, workspace_id: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"workspaceId": workspace_id}}});
    rpc(port, cookie, "workspace/delete", payload).map_err(|e| format!("workspace/delete: {e}"))?;
    Ok(())
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn b64_encode_bytes(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn parse_perm_options(arr: Option<&Value>) -> Vec<PermissionOption> {
    arr.and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|o| {
                    Some(PermissionOption {
                        value: o.get("value").and_then(Value::as_str)?.to_string(),
                        name: o.get("name").and_then(Value::as_str)?.to_string(),
                        description: o.get("description").and_then(Value::as_str).map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn fetch_permission_catalog(port: u16, cookie: &str) -> Result<PermissionCatalog, String> {
    let v = rpc(port, cookie, "permissionPresets/catalog", json!({"args":{}}))
        .map_err(|e| format!("permissionPresets/catalog: {e}"))?;
    Ok(PermissionCatalog {
        options: parse_perm_options(v.get("options")),
        default_options: parse_perm_options(v.get("defaultOptions")),
        default_preset: v.get("defaultPreset").and_then(Value::as_str).unwrap_or("").to_string(),
    })
}

fn initialize_default_workspace(port: u16, cookie: &str) -> Result<Option<WorkspaceInfo>, String> {
    let v = rpc(port, cookie, "workspace/initializeDefault", json!({"args":{}}))
        .map_err(|e| format!("workspace/initializeDefault: {e}"))?;
    if v.is_null() {
        return Ok(None);
    }
    Ok(v.get("workspace").and_then(parse_workspace).or_else(|| parse_workspace(&v)))
}

fn fetch_open_in_apps(port: u16, cookie: &str) -> Vec<OpenInAppInfo> {
    let Ok(resp) = wire_http::get(port, "/open-in-app/apps", Some(cookie)) else {
        return Vec::new();
    };
    if resp.status != 200 {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_slice::<Value>(&resp.body) else {
        return Vec::new();
    };
    let ids: Vec<String> = v
        .get("apps")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    ids.into_iter()
        .map(|id| {
            let icon_png = wire_http::get(port, &format!("/open-in-app/icon/{}", url_encode(&id)), Some(cookie))
                .ok()
                .filter(|r| r.status == 200 && !r.body.is_empty())
                .map(|r| r.body);
            OpenInAppInfo { id, icon_png }
        })
        .collect()
}

fn open_in_app(port: u16, cookie: &str, app_id: &str, path: &str) -> Result<(), String> {
    let body = serde_json::to_vec(&json!({"app": app_id, "path": path})).map_err(|e| e.to_string())?;
    let resp = wire_http::post_json(port, "/open-in-app/open", cookie, &body)
        .map_err(|e| format!("open-in-app: {e}"))?;
    if resp.status == 200 || resp.status == 204 {
        Ok(())
    } else {
        Err(format!("open failed HTTP {}: {}", resp.status, resp.text_lossy()))
    }
}

fn fetch_workspace_path_apps(port: u16, cookie: &str, path: &str) -> Vec<WorkspacePathApp> {
    let Ok(v) = rpc(
        port,
        cookie,
        "session/workspacePathApplications",
        json!({"args": {"request": {"path": path}}}),
    ) else {
        return Vec::new();
    };
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let id = a.get("id").and_then(Value::as_str)?.to_string();
                    let name = a.get("name").and_then(Value::as_str).unwrap_or(&id).to_string();
                    let is_default = a.get("default").and_then(Value::as_bool).unwrap_or(false);
                    let icon_data_url = a.get("icon").and_then(Value::as_str).map(str::to_string);
                    Some(WorkspacePathApp { id, name, is_default, icon_data_url })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn open_workspace_path(
    port: u16,
    cookie: &str,
    path: &str,
    application: Option<&str>,
    reveal: bool,
) -> Result<(), String> {
    let mut req = json!({"path": path});
    if reveal {
        req["action"] = json!("reveal");
    }
    if let Some(app) = application.filter(|s| !s.is_empty()) {
        req["application"] = json!(app);
    }
    rpc(port, cookie, "session/openWorkspacePath", json!({"args": {"request": req}}))
        .map(|_| ())
        .map_err(|e| format!("session/openWorkspacePath: {e}"))
}

fn upload_file_binary(port: u16, cookie: &str, session_id: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    let path = format!(
        "/api/session/uploadFileBinary?sessionId={}&name={}",
        url_encode(session_id),
        url_encode(name),
    );
    let resp = wire_http::post_bytes(port, &path, cookie, "application/octet-stream", bytes)
        .map_err(|e| format!("uploadFileBinary: {e}"))?;
    if resp.status == 404 {
        return upload_file(port, cookie, session_id, name, &b64_encode_bytes(bytes));
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("upload parse: {e}"))?;
    if v.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("upload failed");
        return Err(msg.to_string());
    }
    v.get("value")
        .and_then(|val| val.get("receiptId"))
        .or_else(|| v.get("receiptId"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("uploadFileBinary: missing receiptId in {}", preview(&v, 180)))
}

fn list_session_refs(port: u16, cookie: &str, session_id: &str, query: &str) -> Vec<SessionRefCandidate> {
    let Ok(v) = rpc(port, cookie, "sessionReferenceResolver/candidates", json!({"args":{"agentId": session_id, "query": query}})) else {
        return Vec::new();
    };
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    Some(SessionRefCandidate {
                        mention: c.get("mention").and_then(Value::as_str)?.to_string(),
                        session_id: c.get("sessionId").and_then(Value::as_str)?.to_string(),
                        label: c.get("label").and_then(Value::as_str)?.to_string(),
                        display_title: c.get("displayTitle").and_then(Value::as_str).map(str::to_string),
                        cwd: c.get("cwd").and_then(Value::as_str).map(str::to_string),
                        same_workspace: c.get("sameWorkspace").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn steer_queued(port: u16, cookie: &str, session_id: &str, item_id: &str) -> Result<(), String> {
    let payload = json!({"args":{"request":{"sessionId": session_id, "itemId": item_id, "action": {"kind": "steer"}}}});
    rpc(port, cookie, "session/updateQueue", payload)
        .map(|_| ())
        .map_err(|e| format!("session/updateQueue steer: {e}"))
}

fn run_goal_action(port: u16, cookie: &str, session_id: &str, kind: &GoalActionKind) -> Result<Option<bool>, String> {
    match kind {
        GoalActionKind::Get => {
            let v = rpc(port, cookie, "goals/get", json!({"args":{"agentId": session_id}}))
                .map_err(|e| format!("goals/get: {e}"))?;
            if v.is_null() {
                return Ok(None);
            }
            let armed = v.get("activation").and_then(Value::as_str) == Some("armed");
            Ok(Some(armed))
        }
        GoalActionKind::Edit { id, revision, objective } => {
            rpc(
                port,
                cookie,
                "goals/edit",
                json!({"args":{"agentId": session_id, "ref":{"id": id, "revision": revision}, "request":{"objective": objective}}}),
            )
            .map_err(|e| format!("goals/edit: {e}"))?;
            Ok(None)
        }
        GoalActionKind::Pause { id, revision } => {
            rpc(
                port,
                cookie,
                "goals/pause",
                json!({"args":{"agentId": session_id, "ref":{"id": id, "revision": revision}}}),
            )
            .map_err(|e| format!("goals/pause: {e}"))?;
            Ok(Some(false))
        }
        GoalActionKind::Resume { id, revision } => {
            rpc(
                port,
                cookie,
                "goals/resume",
                json!({"args":{"agentId": session_id, "ref":{"id": id, "revision": revision}}}),
            )
            .map_err(|e| format!("goals/resume: {e}"))?;
            Ok(Some(true))
        }
        GoalActionKind::Clear { id, revision } => {
            rpc(
                port,
                cookie,
                "goals/clear",
                json!({"args":{"agentId": session_id, "ref":{"id": id, "revision": revision}}}),
            )
            .map_err(|e| format!("goals/clear: {e}"))?;
            Ok(None)
        }
    }
}

fn dispatch_bg(job: impl FnOnce() + Send + 'static) {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    type Task = Box<dyn FnOnce() + Send>;
    static POOL_TX: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
    let tx = POOL_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Task>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..6 {
            let rx = Arc::clone(&rx);
            let _ = std::thread::Builder::new()
                .name(format!("dsh-rpc-{i}"))
                .spawn(move || {
                    loop {
                        let next = {
                            let Ok(guard) = rx.lock() else { break };
                            guard.recv()
                        };
                        let Ok(task) = next else { break };
                        task();
                    }
                });
        }
        tx
    });
    let _ = tx.send(Box::new(job));
}

/// 单线程 FIFO 后台队列：保证设置读写、凭据更新与列表查询在后台线程严格按发起顺序执行，
/// 既不阻塞网络主循环，又不破坏同命名空间写入/读取的先后顺序。
/// 点击触发的 unary HTTP。单线程是为了保住原来在网络线程上的先后顺序
/// （置顶再取消、先建会话再发消息）。网络线程只负责把任务放进来。
fn dispatch_ui(job: impl FnOnce() + Send + 'static) {
    use std::sync::{OnceLock, mpsc};
    type Task = Box<dyn FnOnce() + Send>;
    static UI_TX: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
    let tx = UI_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Task>();
        let _ = std::thread::Builder::new().name("dsh-ui-rpc".to_string()).spawn(move || {
            while let Ok(task) = rx.recv() {
                task();
            }
        });
        tx
    });
    let _ = tx.send(Box::new(job));
}

fn dispatch_settings(job: impl FnOnce() + Send + 'static) {
    use std::sync::{OnceLock, mpsc};
    type Task = Box<dyn FnOnce() + Send>;
    static SETTINGS_TX: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
    let tx = SETTINGS_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Task>();
        let _ = std::thread::Builder::new()
            .name("dsh-settings-rpc".to_string())
            .spawn(move || {
                while let Ok(task) = rx.recv() {
                    task();
                }
            });
        tx
    });
    let _ = tx.send(Box::new(job));
}

fn classify_goal_error(session_id: &str, is_passive_get: bool, err: String) -> Option<NetEvent> {
    if is_passive_get {
        if err.contains("writer-held") || err.contains("not-found") {
            return Some(NetEvent::GoalActivation {
                session_id: session_id.to_string(),
                active: false,
            });
        }
        eprintln!("[dsh-shell] goals/get skipped (non-fatal): {err}");
        return None;
    }
    Some(NetEvent::GoalActionResult {
        session_id: session_id.to_string(),
        result: Err(err),
    })
}

fn record_session_feedback(port: u16, cookie: &str, session_id: &str, category: Option<&str>, text: Option<&str>) -> Result<(), String> {
    let mut req = json!({"sessionId": session_id});
    if let Some(c) = category.filter(|s| !s.is_empty()) {
        req["category"] = json!(c);
    }
    if let Some(t) = text.filter(|s| !s.trim().is_empty()) {
        req["text"] = json!(t.trim());
    }
    let v = rpc(port, cookie, "sessionFeedback/record", json!({"args":{"request": req}}))
        .map_err(|e| format!("sessionFeedback/record: {e}"))?;
    if v.get("ok").and_then(Value::as_bool) == Some(false) {
        let code = v.get("error").and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or("unknown");
        return Err(code.to_string());
    }
    Ok(())
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ChangedFileEntry {
    pub path: String,
    pub display: String,
    pub added: u64,
    pub deleted: u64,
    pub binary: bool,
    pub oversized: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ChangesSummary {
    pub seq: u64,
    pub turn: u64,
    pub files: Vec<ChangedFileEntry>,
    pub total: u64,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone)]
pub struct ChangesDiffHunk {
    pub old_start: u64,
    pub old_lines: u64,
    pub new_start: u64,
    pub new_lines: u64,
    pub lines: Vec<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ChangesDiff {
    pub seq: u64,
    pub index: usize,
    pub kind: String,
    pub path: String,
    pub display: String,
    pub before: bool,
    pub after: bool,
    pub coarse: bool,
    pub hunks: Vec<ChangesDiffHunk>,
}

fn fetch_changes_summary(port: u16, cookie: &str, session_id: &str, seq: u64) -> Result<ChangesSummary, String> {
    let path = format!("/api/changes.summary?sessionId={}&seq={seq}", url_encode(session_id));
    let resp = wire_http::get(port, &path, Some(cookie)).map_err(|e| format!("changes.summary: {e}"))?;
    if resp.status != 200 {
        return Err(format!("changes.summary HTTP {}: {}", resp.status, resp.text_lossy()));
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("changes.summary json: {e}"))?;
    let turn = v.get("turn").and_then(Value::as_u64).unwrap_or(0);
    let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
    let added = v.get("added").and_then(Value::as_u64).unwrap_or(0);
    let deleted = v.get("deleted").and_then(Value::as_u64).unwrap_or(0);
    let files = v
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|f| {
                    let path = f.get("path").and_then(Value::as_str)?.to_string();
                    let display = f.get("display").and_then(Value::as_str).unwrap_or(&path).to_string();
                    Some(ChangedFileEntry {
                        path,
                        display,
                        added: f.get("added").and_then(Value::as_u64).unwrap_or(0),
                        deleted: f.get("deleted").and_then(Value::as_u64).unwrap_or(0),
                        binary: f.get("binary").and_then(Value::as_bool) == Some(true),
                        oversized: f.get("oversized").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChangesSummary { seq, turn, files, total, added, deleted })
}

fn fetch_changes_diff(port: u16, cookie: &str, session_id: &str, seq: u64, index: usize) -> Result<ChangesDiff, String> {
    let path = format!("/api/changes.diff?sessionId={}&seq={seq}&index={index}", url_encode(session_id));
    let resp = wire_http::get(port, &path, Some(cookie)).map_err(|e| format!("changes.diff: {e}"))?;
    if resp.status != 200 {
        return Err(format!("changes.diff HTTP {}: {}", resp.status, resp.text_lossy()));
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("changes.diff json: {e}"))?;
    let kind = v.get("kind").and_then(Value::as_str).unwrap_or("text").to_string();
    let path = v.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    let display = v.get("display").and_then(Value::as_str).unwrap_or(&path).to_string();
    let before = v.get("before").and_then(Value::as_bool) == Some(true);
    let after = v.get("after").and_then(Value::as_bool) == Some(true);
    let coarse = v.get("coarse").and_then(Value::as_bool) == Some(true);
    let hunks = v
        .get("hunks")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|h| ChangesDiffHunk {
                    old_start: h.get("oldStart").and_then(Value::as_u64).unwrap_or(0),
                    old_lines: h.get("oldLines").and_then(Value::as_u64).unwrap_or(0),
                    new_start: h.get("newStart").and_then(Value::as_u64).unwrap_or(0),
                    new_lines: h.get("newLines").and_then(Value::as_u64).unwrap_or(0),
                    lines: h
                        .get("lines")
                        .and_then(Value::as_array)
                        .map(|ls| ls.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChangesDiff { seq, index, kind, path, display, before, after, coarse, hunks })
}

fn open_changed_file(port: u16, cookie: &str, session_id: &str, seq: u64, index: usize) -> Result<(), String> {
    let path = format!("/api/changes.open?sessionId={}&seq={seq}&index={index}", url_encode(session_id));
    let resp = wire_http::post_json(port, &path, cookie, b"{}").map_err(|e| format!("changes.open: {e}"))?;
    if resp.status >= 400 {
        return Err(format!("changes.open HTTP {}: {}", resp.status, resp.text_lossy()));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct WorkspaceDirEntry {
    pub name: String,
    pub kind: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceDirListing {
    pub path: String,
    pub entries: Vec<WorkspaceDirEntry>,
    pub truncated: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkspaceFileText {
    pub offset: u64,
    pub text: String,
    pub lines: u64,
    pub eof: bool,
    pub absolute_path: String,
    pub version: String,
    pub bytes: Option<u64>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkspaceFileBytes {
    pub offset: u64,
    pub data: Vec<u8>,
    pub eof: bool,
    pub absolute_path: String,
    pub version: String,
    pub bytes: Option<u64>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkspaceFileStat {
    pub absolute_path: String,
    pub version: String,
    pub bytes: Option<u64>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TerminalShell {
    pub path: String,
    pub args: Vec<String>,
    pub name: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TerminalEnv {
    pub cwd: String,
    pub max_input_bytes: usize,
    pub max_buffered_bytes: usize,
    pub max_cols: u16,
    pub max_rows: u16,
    pub scrollback: usize,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TerminalInfo {
    pub id: String,
    pub title: String,
    pub shell: TerminalShell,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub state: String,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub origin: Option<String>,
    pub control: Option<String>,
    pub sandbox_mode: Option<String>,
}

#[derive(Debug, Clone)]
pub enum TerminalFrameKind {
    Snapshot {
        #[allow(dead_code)]
        sequence: u64,
        screen: String,
        info: TerminalInfo,
        writable: bool,
    },
    Output {
        #[allow(dead_code)]
        sequence: u64,
        data: String,
    },
    State {
        info: TerminalInfo,
        writable: bool,
    },
    Ack {
        #[allow(dead_code)]
        sequence: u64,
        refusal: Option<String>,
    },
    Closed(Option<String>),
}

fn workspace_files_list(port: u16, cookie: &str, session_id: &str, path: &str) -> Result<WorkspaceDirListing, String> {
    let payload = json!({"args": {"workspaceFileScopeId": session_id, "path": path}});
    let v = rpc(port, cookie, "workspaceFiles/list", payload).map_err(|e| format!("workspaceFiles/list: {e}"))?;
    let resolved = v.get("path").and_then(Value::as_str).unwrap_or(path).to_string();
    let truncated = v.get("truncated").and_then(Value::as_bool) == Some(true);
    let entries = v
        .get("entries")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|e| {
                    let name = e.get("name").and_then(Value::as_str)?.to_string();
                    let kind = e.get("type").and_then(Value::as_str).unwrap_or("other").to_string();
                    let size = e.get("size").and_then(Value::as_u64);
                    Some(WorkspaceDirEntry { name, kind, size })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(WorkspaceDirListing { path: resolved, entries, truncated })
}

fn workspace_files_read_payload(
    session_id: &str,
    path: &str,
    offset: Option<u64>,
    limit: Option<u64>,
) -> Value {
    let mut range = serde_json::Map::new();
    if let Some(o) = offset {
        range.insert("offset".into(), json!(o.max(1)));
    }
    if let Some(l) = limit {
        range.insert("limit".into(), json!(l.max(1)));
    }
    json!({
        "args": {
            "workspaceFileScopeId": session_id,
            "path": path,
            "range": Value::Object(range),
        }
    })
}

fn workspace_files_read(
    port: u16,
    cookie: &str,
    session_id: &str,
    path: &str,
    offset: Option<u64>,
    limit: Option<u64>,
) -> Result<WorkspaceFileText, String> {
    let payload = workspace_files_read_payload(session_id, path, offset, limit);
    let v = rpc(port, cookie, "workspaceFiles/read", payload).map_err(|e| format!("workspaceFiles/read: {e}"))?;
    Ok(WorkspaceFileText {
        offset: v.get("offset").and_then(Value::as_u64).unwrap_or(1),
        text: v.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
        lines: v.get("lines").and_then(Value::as_u64).unwrap_or(0),
        eof: v.get("eof").and_then(Value::as_bool).unwrap_or(true),
        absolute_path: v.get("absolutePath").and_then(Value::as_str).unwrap_or("").to_string(),
        version: v.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
        bytes: v.get("bytes").and_then(Value::as_u64),
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < start + needle.len() {
        return None;
    }
    haystack[start..].windows(needle.len()).position(|w| w == needle).map(|i| start + i)
}

fn extract_boundary(content_type: &str) -> Option<String> {
    for seg in content_type.split(';') {
        let s = seg.trim();
        if s.len() >= 9 && s[..9].eq_ignore_ascii_case("boundary=") {
            let val = s[9..].trim().trim_matches('"');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn extract_part_name(headers: &str) -> Option<String> {
    for line in headers.lines() {
        for seg in line.split(';') {
            let trimmed = seg.trim();
            let low = trimmed.to_ascii_lowercase();
            if let Some(rest_len) = low.strip_prefix("name=").map(|s| s.len()) {
                let val = &trimmed[trimmed.len() - rest_len..];
                if let Some(stripped) = val.strip_prefix('"') {
                    if let Some(end) = stripped.find('"') {
                        return Some(stripped[..end].to_string());
                    }
                } else {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

pub fn parse_multipart_binary_rpc(content_type: &str, body: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let boundary = extract_boundary(content_type)
        .ok_or_else(|| format!("missing multipart boundary in {content_type:?}"))?;
    let delim = format!("--{boundary}").into_bytes();
    let mut parts: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    let mut pos = find_bytes(body, &delim, 0).ok_or_else(|| "multipart boundary not found".to_string())?;
    while pos + delim.len() <= body.len() {
        let after = pos + delim.len();
        if body[after..].starts_with(b"--") {
            break;
        }
        let body_start = if body[after..].starts_with(b"\r\n") {
            after + 2
        } else if body[after..].starts_with(b"\n") {
            after + 1
        } else {
            after
        };
        let Some(next) = find_bytes(body, &delim, body_start) else {
            break;
        };
        let mut part_end = next;
        if part_end >= 2 && &body[part_end - 2..part_end] == b"\r\n" {
            part_end -= 2;
        } else if part_end >= 1 && body[part_end - 1] == b'\n' {
            part_end -= 1;
        }
        let part_slice = &body[body_start..part_end];
        let (hdr_end, sep_len) = if let Some(p) = find_bytes(part_slice, b"\r\n\r\n", 0) {
            (p, 4)
        } else if let Some(p) = find_bytes(part_slice, b"\n\n", 0) {
            (p, 2)
        } else {
            pos = next;
            continue;
        };
        let hdr_str = String::from_utf8_lossy(&part_slice[..hdr_end]);
        let content = &part_slice[hdr_end + sep_len..];
        if let Some(name) = extract_part_name(&hdr_str) {
            parts.insert(name, content.to_vec());
        }
        pos = next;
    }
    let meta_bytes = parts.get("metadata").ok_or_else(|| "multipart missing metadata part".to_string())?;
    let meta: Value = serde_json::from_slice(meta_bytes).map_err(|e| format!("metadata json: {e}"))?;
    let result = meta.get("result").unwrap_or(&meta);
    if result.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = result.get("error").and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or("rpc");
        let msg = result.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("error");
        return Err(format!("{code}: {msg}"));
    }
    let part_name = meta
        .get("attachments")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|a| a.get("part"))
        .and_then(Value::as_str)
        .unwrap_or("bytes-0");
    let data = parts.remove(part_name).unwrap_or_default();
    let val = result.get("value").cloned().unwrap_or(Value::Null);
    Ok((val, data))
}

fn post_multipart_binary_rpc(
    port: u16,
    cookie: &str,
    method: &str,
    api_path: &str,
    args: Value,
) -> Result<WorkspaceFileBytes, String> {
    let envelope = json!({
        "type": "client-request",
        "rpcId": uuid::Uuid::new_v4().to_string(),
        "method": method,
        "payload": {
            "args": args,
        }
    });
    let body = serde_json::to_vec(&envelope).map_err(|e| format!("{method} encode: {e}"))?;
    let resp = wire_http::post_json(port, api_path, cookie, &body)
        .map_err(|e| format!("{method}: {e}"))?;
    if resp.status != 200 {
        return Err(format!("{method} HTTP {}: {}", resp.status, resp.text_lossy()));
    }
    let ct = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    if ct.to_ascii_lowercase().contains("multipart/form-data") {
        let (v, data) = parse_multipart_binary_rpc(ct, &resp.body)?;
        return Ok(WorkspaceFileBytes {
            offset: v.get("offset").and_then(Value::as_u64).unwrap_or(0),
            data,
            eof: v.get("eof").and_then(Value::as_bool).unwrap_or(true),
            absolute_path: v.get("absolutePath").and_then(Value::as_str).unwrap_or("").to_string(),
            version: v.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
            bytes: v.get("bytes").and_then(Value::as_u64),
        });
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("{method} json: {e}"))?;
    let res = v.get("result").unwrap_or(&v);
    if res.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = res.get("error").and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or("rpc");
        let msg = res.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("failed");
        return Err(format!("{code}: {msg}"));
    }
    Err(format!("{method}: expected multipart binary response"))
}

fn workspace_files_read_bytes(port: u16, cookie: &str, session_id: &str, path: &str) -> Result<WorkspaceFileBytes, String> {
    post_multipart_binary_rpc(
        port,
        cookie,
        "workspaceFiles/readBytes",
        "/api/workspaceFiles/readBytes",
        json!({
            "workspaceFileScopeId": session_id,
            "path": path,
            "options": {},
        }),
    )
}

fn office_kit_render(port: u16, cookie: &str, session_id: &str, path: &str) -> Result<WorkspaceFileBytes, String> {
    post_multipart_binary_rpc(
        port,
        cookie,
        "officeKit/render",
        "/api/officeKit/render",
        json!({
            "workspaceFileScopeId": session_id,
            "path": path,
            "priority": "foreground",
        }),
    )
}

fn fetch_remote_image(url: &str) -> Result<Vec<u8>, String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("unsupported image URL scheme".to_string());
    }
    let mut cmd = std::process::Command::new("curl.exe");
    cmd.args([
        "-fsSL",
        "--ssl-no-revoke",
        "--max-time",
        "5",
        "--max-filesize",
        "5242880",
        "--",
        trimmed,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().map_err(|e| format!("curl spawn: {e}"))?;
    if !output.status.success() {
        return Err(format!("curl exited with {}", output.status));
    }
    if output.stdout.is_empty() || output.stdout.len() > 5 * 1024 * 1024 {
        return Err("remote image empty or exceeds 5MB".to_string());
    }
    Ok(output.stdout)
}

fn workspace_files_stat(port: u16, cookie: &str, session_id: &str, path: &str) -> Result<WorkspaceFileStat, String> {
    let payload = json!({"args": {"workspaceFileScopeId": session_id, "path": path}});
    let v = rpc(port, cookie, "workspaceFiles/stat", payload).map_err(|e| format!("workspaceFiles/stat: {e}"))?;
    Ok(WorkspaceFileStat {
        absolute_path: v.get("absolutePath").and_then(Value::as_str).unwrap_or("").to_string(),
        version: v.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
        bytes: v.get("bytes").and_then(Value::as_u64),
    })
}

fn parse_terminal_shell(v: &Value) -> TerminalShell {
    TerminalShell {
        path: v.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
        args: v
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
        name: v.get("name").and_then(Value::as_str).unwrap_or("Shell").to_string(),
    }
}

fn parse_terminal_info(v: &Value) -> Option<TerminalInfo> {
    let id = v.get("id").and_then(Value::as_str)?.to_string();
    let raw_title = v.get("title").and_then(Value::as_str).unwrap_or("").trim();
    let title = if raw_title.ends_with(".exe") && (raw_title.contains('\\') || raw_title.contains('/')) {
        raw_title.rsplit(['\\', '/']).next().unwrap_or(raw_title).to_string()
    } else {
        raw_title.to_string()
    };
    Some(TerminalInfo {
        id,
        title,
        shell: v.get("shell").map(parse_terminal_shell).unwrap_or(TerminalShell {
            path: String::new(),
            args: Vec::new(),
            name: "Shell".to_string(),
        }),
        cwd: v.get("cwd").and_then(Value::as_str).unwrap_or("").to_string(),
        cols: v.get("cols").and_then(Value::as_u64).unwrap_or(80) as u16,
        rows: v.get("rows").and_then(Value::as_u64).unwrap_or(24) as u16,
        state: v.get("state").and_then(Value::as_str).unwrap_or("running").to_string(),
        exit_code: v.get("exitCode").and_then(Value::as_i64).map(|x| x as i32),
        error: v.get("error").and_then(Value::as_str).map(str::to_string),
        origin: v.get("origin").and_then(Value::as_str).map(str::to_string),
        control: v.get("control").and_then(Value::as_str).map(str::to_string),
        sandbox_mode: v.get("sandboxMode").and_then(Value::as_str).map(str::to_string),
    })
}

pub(crate) fn terminal_attach_payload(session_id: &str, id: &str) -> Value {
    json!({"args": {"agentId": session_id, "id": id}})
}

pub(crate) fn terminal_write_item(sequence: u64, data: &str) -> Value {
    json!({"type": "write", "sequence": sequence, "data": data, "typed": true})
}

pub(crate) fn terminal_resize_item(sequence: u64, cols: u16, rows: u16) -> Value {
    json!({"type": "resize", "sequence": sequence, "cols": cols, "rows": rows})
}

pub(crate) fn terminal_write_chunks(data: &str, max_bytes: usize) -> Vec<&str> {
    if data.is_empty() {
        return Vec::new();
    }
    let limit = max_bytes.max(64);
    if data.len() <= limit {
        return vec![data];
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start < data.len() {
        let mut end = (start + limit).min(data.len());
        while end > start && !data.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = data[start..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| start + i)
                .unwrap_or(data.len());
        }
        out.push(&data[start..end]);
        start = end;
    }
    out
}

fn terminal_load_env(
    port: u16,
    cookie: &str,
    session_id: &str,
) -> (Result<TerminalEnv, String>, Vec<TerminalShell>, Vec<TerminalInfo>) {
    let env = rpc(port, cookie, "terminal/environment", json!({"args": {"agentId": session_id}}))
        .map_err(|e| format!("terminal/environment: {e}"))
        .map(|v| TerminalEnv {
            cwd: v.get("cwd").and_then(Value::as_str).unwrap_or("").to_string(),
            max_input_bytes: v.get("maxInputBytes").and_then(Value::as_u64).unwrap_or(4096) as usize,
            max_buffered_bytes: v.get("maxBufferedBytes").and_then(Value::as_u64).unwrap_or(65536) as usize,
            max_cols: v.get("maxCols").and_then(Value::as_u64).unwrap_or(240) as u16,
            max_rows: v.get("maxRows").and_then(Value::as_u64).unwrap_or(120) as u16,
            scrollback: v.get("scrollback").and_then(Value::as_u64).unwrap_or(2000) as usize,
        });
    let shells = rpc(port, cookie, "terminal/shells", json!({"args": {"agentId": session_id}}))
        .ok()
        .and_then(|v| v.as_array().map(|arr| arr.iter().map(parse_terminal_shell).collect()))
        .unwrap_or_default();
    let terminals = rpc(port, cookie, "terminal/list", json!({"args": {"sessionId": session_id}}))
        .ok()
        .and_then(|v| v.as_array().map(|arr| arr.iter().filter_map(parse_terminal_info).collect()))
        .unwrap_or_default();
    (env, shells, terminals)
}

fn terminal_create(
    port: u16,
    cookie: &str,
    session_id: &str,
    id: &str,
    cols: u16,
    rows: u16,
    shell_path: Option<&str>,
) -> Result<TerminalInfo, String> {
    let mut req = json!({"id": id, "cols": cols, "rows": rows});
    if let Some(sp) = shell_path.filter(|s| !s.is_empty()) {
        req["shellPath"] = json!(sp);
    }
    let v = rpc(port, cookie, "terminal/create", json!({"args": {"agentId": session_id, "request": req}}))
        .map_err(|e| format!("terminal/create: {e}"))?;
    parse_terminal_info(&v).ok_or_else(|| "terminal/create: invalid WebTerminalInfo".to_string())
}

pub(crate) fn parse_terminal_frame_item(inner: &Value) -> Option<TerminalFrameKind> {
    match inner.get("type").and_then(Value::as_str) {
        Some("snapshot") => {
            let info = inner.get("info").and_then(parse_terminal_info)?;
            let writable = inner
                .get("writable")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| info.control.as_deref() != Some("agent"));
            Some(TerminalFrameKind::Snapshot {
                sequence: inner.get("sequence").and_then(Value::as_u64).unwrap_or(0),
                screen: inner.get("screen").and_then(Value::as_str).unwrap_or("").to_string(),
                info,
                writable,
            })
        }
        Some("output") => Some(TerminalFrameKind::Output {
            sequence: inner.get("sequence").and_then(Value::as_u64).unwrap_or(0),
            data: inner.get("data").and_then(Value::as_str).unwrap_or("").to_string(),
        }),
        Some("state") => {
            let info = inner.get("info").and_then(parse_terminal_info)?;
            let writable = inner
                .get("writable")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| info.control.as_deref() != Some("agent"));
            Some(TerminalFrameKind::State { info, writable })
        }
        Some("ack") => Some(TerminalFrameKind::Ack {
            sequence: inner.get("sequence").and_then(Value::as_u64).unwrap_or(0),
            refusal: inner.get("refusal").and_then(Value::as_str).map(str::to_string),
        }),
        _ => None,
    }
}

fn export_session_zip(port: u16, cookie: &str, session_id: &str, dest_path: &str) -> Result<String, String> {
    let path = format!("/api/session.export?sessionId={}&includeDescendants=true", url_encode(session_id));
    let resp = wire_http::get_timeout(port, &path, Some(cookie), Duration::from_secs(90))
        .map_err(|e| format!("session.export: {e}"))?;
    if resp.status != 200 {
        return Err(format!("export HTTP {}: {}", resp.status, resp.text_lossy()));
    }
    std::fs::write(dest_path, &resp.body).map_err(|e| format!("write {dest_path}: {e}"))?;
    Ok(dest_path.to_string())
}

/// session/modelCatalog：零参数端点（payload `{args:{}}`，wire-facts 实证）。
/// 防御解析：default/groups 缺席容忍，models 畸形项跳过。
/// 账号投影双查：profile（名字/联系）+balance（充值余额）——wire 实证
// ═════════════════════════════════════════════════════════════════════════════
// Wave 5 DTO 与 RPC：Settings / Credentials / Models / Account / Plugins / Schedule / DirPicker
// ═════════════════════════════════════════════════════════════════════════════

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SettingsNamespaceView {
    pub ns: String,
    pub auto_generate: bool,
    pub schema: Value,
    pub value: Value,
    pub base: Option<Value>,
    pub user: Option<Value>,
    pub secrets: Vec<(Vec<String>, bool)>,
    pub revision: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct SettingsSnapshot {
    pub writable: bool,
    pub has_document: bool,
    pub namespaces: std::collections::HashMap<String, SettingsNamespaceView>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct CredentialStatus {
    pub configured: bool,
    pub source: Option<String>,
    pub writable: bool,
}

#[allow(dead_code)]
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ConfigurableProvider {
    pub provider: String,
    pub display_name: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    pub declared: bool,
    pub error: Option<String>,
    pub default_base_url: Option<String>,
    pub base_url_env: Vec<String>,
    pub native_auth: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DiscoveredModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    pub max_tokens: Option<u64>,
    pub input_modalities: Vec<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountWalletDto {
    pub currency: String,
    pub balance: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct AccountStateDto {
    pub status: String,
    pub usage_url: String,
    pub top_up_url: String,
    pub attempt_id: Option<String>,
    pub attempt_phase: Option<String>,
    pub authorize_url: Option<String>,
    pub error_code: Option<String>,
    pub bonus_balance: String,
    pub wallets: Vec<AccountWalletDto>,
    pub bonus_wallets: Vec<AccountWalletDto>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct BundleRowDto {
    pub row_id: String,
    pub module_name: String,
    pub title: String,
    pub description: String,
    pub error: Option<String>,
    pub entry_id: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct BundleInfoDto {
    pub name: String,
    pub version: Option<String>,
    pub title: String,
    pub description: String,
    pub meta_error: Option<String>,
    pub enabled: bool,
    pub installed: bool,
    pub optional: bool,
    pub removable: bool,
    pub update: Option<String>,
    pub availability: Option<String>,
    pub install_target: Option<String>,
    pub read_only_reason: Option<String>,
    pub error_code: Option<String>,
    pub error_diagnostic: Option<String>,
    pub rows: Vec<BundleRowDto>,
    pub overrides: Vec<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PluginEntryDto {
    pub entry_id: String,
    pub module_name: String,
    pub title: String,
    pub description: String,
    pub error: Option<String>,
    pub enabled: bool,
    pub fiber_phase: Option<String>,
    pub patch_id: Option<String>,
    pub read_only_reason: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct InventoryPresetRowDto {
    pub entry_id: Option<String>,
    pub module_name: String,
    pub title: String,
    pub description: String,
    pub error: Option<String>,
    pub enabled: String,
    pub condition: Option<String>,
    pub fiber_phase: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct InventoryPresetDto {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub broken: Option<String>,
    pub rows: Vec<InventoryPresetRowDto>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct PluginInventorySnapshotDto {
    pub management_available: bool,
    pub entries: Vec<PluginEntryDto>,
    pub agent_presets: Vec<InventoryPresetDto>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct PluginRegistriesDto {
    pub registry: Option<String>,
    pub fallback_registries: Vec<String>,
    pub resolved: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PluginVersionDto {
    pub version: String,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
    pub deprecated: Option<String>,
    pub bundle: bool,
    pub incompatible: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct BundleVersionsDto {
    pub status: String,
    pub installed: String,
    pub registry: Option<String>,
    pub versions: Vec<PluginVersionDto>,
    pub omitted: usize,
    pub reason: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MarketIndexSummaryDto {
    pub url: String,
    pub title: String,
    pub description: String,
    pub error: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MarketPluginEntryDto {
    pub name: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub default_version: Option<String>,
    pub latest_published: Option<String>,
    pub install_status: String,
    pub category: String,
    pub labels: Vec<String>,
    pub install_spec: Option<String>,
    pub install_registry: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MarketSearchResultDto {
    pub url: String,
    pub entries: Vec<MarketPluginEntryDto>,
    pub categories: Vec<(String, String)>,
    pub total: usize,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DesktopProfilePluginDto {
    pub name: String,
    pub spec: String,
    pub title: String,
    pub description: String,
    pub has_client_ui: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MeterQuotaWindowDto {
    pub key: String,
    pub percent: Option<f64>,
    pub resets_at: Option<String>,
    pub text: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct MeterQuotaDto {
    pub status: String,
    pub setup_family: Option<String>,
    pub login_window: Option<String>,
    pub message: Option<String>,
    pub fetched_at: Option<u64>,
    pub family: String,
    pub provider_label: String,
    pub provider: String,
    pub windows: Vec<MeterQuotaWindowDto>,
}

fn resolve_dsh_home_dir() -> Option<std::path::PathBuf> {
    std::env::var("DSH_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| std::path::PathBuf::from(h).join(".dsh"))
        })
}

/// 只读扫描 `~/.dsh/profiles/desktop/package.json` 中的扩展插件（绝不修改 desktop profile），
/// 供 web profile 下的插件页提示与一键同步安装。
pub(crate) fn scan_desktop_profile_extra_bundles() -> Vec<DesktopProfilePluginDto> {
    let Some(home) = resolve_dsh_home_dir() else {
        return Vec::new();
    };
    let desktop_dir = home.join("profiles").join("desktop");
    let Ok(raw) = std::fs::read_to_string(desktop_dir.join("package.json")) else {
        return Vec::new();
    };
    let Ok(pkg) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };

    const BUILTIN: &[&str] = &[
        "@deepseek-ai/dsh-base",
        "@deepseek-ai/dsh-web-app",
        "@deepseek-ai/dsh-desktop-app",
    ];
    let mut specs: Vec<(String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    if let Some(deps) = pkg.get("dependencies").and_then(Value::as_object) {
        for (name, val) in deps {
            if BUILTIN.contains(&name.as_str()) {
                continue;
            }
            let raw_spec = val.as_str().unwrap_or("").trim();
            let spec = if raw_spec.starts_with("github:")
                || raw_spec.starts_with("gitlab:")
                || raw_spec.starts_with("bitbucket:")
                || raw_spec.starts_with("gist:")
                || raw_spec.starts_with("git+")
                || raw_spec.starts_with("http://")
                || raw_spec.starts_with("https://")
                || raw_spec.starts_with("file:")
                || raw_spec.starts_with("link:")
            {
                raw_spec.to_string()
            } else {
                name.clone()
            };
            if seen.insert(name.clone()) {
                specs.push((name.clone(), spec));
            }
        }
    }
    let listed_bundles: std::collections::HashSet<String> = pkg
        .get("dsh")
        .and_then(|d| d.get("profile"))
        .and_then(|p| p.get("bundles"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for name in &listed_bundles {
        if !BUILTIN.contains(&name.as_str()) && seen.insert(name.clone()) {
            specs.push((name.clone(), name.clone()));
        }
    }

    specs
        .into_iter()
        .filter_map(|(name, spec)| {
            let mut title = name
                .strip_prefix("@deepseek-ai/")
                .unwrap_or(&name)
                .strip_prefix("dsh-")
                .unwrap_or(name.strip_prefix("@deepseek-ai/").unwrap_or(&name))
                .to_string();
            let mut description = String::new();
            let mut has_client_ui = false;
            let mut has_dsh_meta = listed_bundles.contains(&name);
            let mod_pkg = desktop_dir.join("node_modules").join(&name).join("package.json");
            if let Ok(m_raw) = std::fs::read_to_string(mod_pkg)
                && let Ok(m_json) = serde_json::from_str::<Value>(&m_raw)
            {
                if let Some(d) = m_json.get("description").and_then(Value::as_str) {
                    description = d.trim().to_string();
                }
                if let Some(dsh_meta) = m_json.get("dsh") {
                    has_dsh_meta = true;
                    has_client_ui = dsh_meta.get("client").is_some();
                    if let Some(t) = dsh_meta.get("title").and_then(Value::as_str)
                        && !t.trim().is_empty()
                    {
                        title = t.trim().to_string();
                    }
                }
                if let Some(dn) = m_json.get("displayName").and_then(Value::as_str)
                    && !dn.trim().is_empty()
                {
                    title = dn.trim().to_string();
                }
            }
            if !has_dsh_meta {
                return None;
            }
            Some(DesktopProfilePluginDto { name, spec, title, description, has_client_ui })
        })
        .collect()
}

fn percent_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub(crate) fn parse_meter_quota_value(v: &Value) -> Option<MeterQuotaDto> {
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("ok")
        .to_string();
    if status == "unsupported" {
        return None;
    }
    let windows: Vec<MeterQuotaWindowDto> = v
        .get("windows")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|w| {
                    let obj = w.as_object()?;
                    let key = obj.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                    let percent = obj.get("percent").and_then(Value::as_f64);
                    let resets_at = obj.get("resetsAt").and_then(Value::as_str).map(str::to_string);
                    let text = obj.get("text").and_then(Value::as_str).map(str::to_string);
                    if percent.is_none() && text.as_deref().is_none_or(str::is_empty) {
                        return None;
                    }
                    Some(MeterQuotaWindowDto { key, percent, resets_at, text })
                })
                .collect()
        })
        .unwrap_or_default();
    if status == "ok" && windows.is_empty() && v.get("status").is_none() {
        return None;
    }
    Some(MeterQuotaDto {
        status,
        setup_family: v.get("setupFamily").and_then(Value::as_str).map(str::to_string),
        login_window: v.get("loginWindow").and_then(Value::as_str).map(str::to_string),
        message: v.get("message").and_then(Value::as_str).map(str::to_string),
        fetched_at: v.get("fetchedAt").and_then(Value::as_u64),
        family: v.get("family").and_then(Value::as_str).unwrap_or("").to_string(),
        provider_label: v.get("providerLabel").and_then(Value::as_str).unwrap_or("").to_string(),
        provider: v.get("provider").and_then(Value::as_str).unwrap_or("").to_string(),
        windows,
    })
}

fn fetch_meter_quota(port: u16, cookie: &str, provider: &str, model: &str, force: bool) -> Option<MeterQuotaDto> {
    if cookie.trim().is_empty() {
        return None;
    }
    let path = format!(
        "/plugins/dsh-meter/quota?provider={}&model={}{}",
        percent_encode_component(provider),
        percent_encode_component(model),
        if force { "&force=1" } else { "" },
    );
    let resp = wire_http::get(port, &path, Some(cookie)).ok()?;
    if resp.status != 200 {
        return None;
    }
    let v: Value = serde_json::from_slice(&resp.body).ok()?;
    parse_meter_quota_value(&v)
}

fn fetch_json_http(port: u16, cookie: &str, path: &str) -> Option<Value> {
    let resp = wire_http::get(port, path, Some(cookie)).ok()?;
    if resp.status < 200 || resp.status >= 300 {
        return None;
    }
    serde_json::from_slice(&resp.body).ok()
}

fn post_json_http(port: u16, cookie: &str, path: &str, body: &Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(body).map_err(|e| format!("json: {e}"))?;
    let resp = wire_http::post_json(port, path, cookie, &bytes).map_err(|e| format!("{path}: {e}"))?;
    if resp.status < 200 || resp.status >= 300 {
        return Err(format!("http {}: {}", resp.status, resp.text_lossy()));
    }
    serde_json::from_slice(&resp.body).map_err(|e| format!("{path} parse: {e}"))
}

fn fetch_plugin_tabs_snapshot(
    port: u16,
    cookie: &str,
) -> (Option<Value>, Vec<(String, MeterQuotaDto)>, Option<Value>, Option<Value>) {
    let meter_providers = fetch_json_http(port, cookie, "/plugins/dsh-meter/providers?probe=1");
    let mut meter_balances = Vec::new();
    if meter_providers.is_some() {
        for fam in ["deepseek-account", "deepseek-official"] {
            let p = format!("/plugins/dsh-meter/quota?family={}", percent_encode_component(fam));
            if let Some(v) = fetch_json_http(port, cookie, &p)
                && let Some(dto) = parse_meter_quota_value(&v)
            {
                meter_balances.push((fam.to_string(), dto));
            }
        }
    }
    let remote_config = fetch_json_http(port, cookie, "/dsh-remote/config");
    let remote_status = if remote_config.is_some() {
        fetch_json_http(port, cookie, "/dsh-remote/status")
    } else {
        None
    };
    (meter_providers, meter_balances, remote_config, remote_status)
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ScheduleDeliveryDto {
    pub scheduled_at: String,
    pub delivered_at: String,
    pub message_id: String,
    pub prompt: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ScheduleEntryDto {
    pub id: String,
    pub session_id: String,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub scheduled_at: String,
    pub status: String,
    pub after_seconds: Option<u64>,
    pub every_seconds: Option<u64>,
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<u8>,
    pub expression: String,
    pub rrule: String,
    pub target_kind: String,
    pub updated_at: Option<String>,
    pub last_delivery: Option<ScheduleDeliveryDto>,
    pub raw_record: Value,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct ScheduleHistoryPageDto {
    pub id: String,
    pub records: Vec<ScheduleDeliveryDto>,
    pub earlier_unavailable: bool,
    pub earlier_pruned: bool,
    pub retention_days: u64,
    pub retention_records: u64,
    pub next_before: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DirPickerCrumb {
    pub name: String,
    pub path: String,
    pub hidden: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DirPickerEntry {
    pub name: String,
    pub path: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DirPickerListing {
    pub path: String,
    pub home: String,
    pub crumbs: Vec<DirPickerCrumb>,
    pub entries: Vec<DirPickerEntry>,
    pub truncated: bool,
}

pub fn resolve_localized_text_for(v: Option<&Value>, locale: &str) -> String {
    let Some(val) = v else { return String::new() };
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(obj) = val.as_object() {
        let is_en = crate::i18n::is_en(locale);
        let keys: &[&str] = if is_en {
            &["en-US", "en", "en_US", "zh-CN", "zh", "zh_CN"]
        } else {
            &["zh-CN", "zh", "zh_CN", "en", "en-US"]
        };
        for key in keys {
            if let Some(s) = obj.get(*key).and_then(Value::as_str)
                && !s.is_empty()
            {
                return s.to_string();
            }
        }
        for v in obj.values() {
            if let Some(s) = v.as_str()
                && !s.is_empty()
            {
                return s.to_string();
            }
        }
    }
    String::new()
}

#[cfg(test)]
pub fn resolve_localized_text(v: Option<&Value>) -> String {
    resolve_localized_text_for(v, "zh-CN")
}

fn parse_settings_ns(v: &Value) -> Option<SettingsNamespaceView> {
    let ns = v.get("ns").and_then(Value::as_str)?.to_string();
    let auto_generate = v.get("autoGenerate").and_then(Value::as_bool).unwrap_or(false);
    let schema = v.get("schema").cloned().unwrap_or(Value::Null);
    let value = v.get("value").cloned().unwrap_or(Value::Null);
    let base = v.get("base").cloned();
    let user = v.get("user").cloned();
    let secrets = v
        .get("secrets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let path = s
                        .get("path")
                        .and_then(Value::as_array)
                        .map(|p| p.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    let set = s.get("set").and_then(Value::as_bool).unwrap_or(false);
                    Some((path, set))
                })
                .collect()
        })
        .unwrap_or_default();
    let revision = v.get("revision").and_then(Value::as_u64).unwrap_or(0);
    Some(SettingsNamespaceView { ns, auto_generate, schema, value, base, user, secrets, revision })
}

fn fetch_settings_snapshot(port: u16, cookie: &str) -> Result<SettingsSnapshot, String> {
    let v = rpc(port, cookie, "settings/describe", json!({"args":{}}))
        .map_err(|e| format!("settings/describe: {e}"))?;
    let writable = v.get("writable").and_then(Value::as_bool).unwrap_or(false);
    let has_document = v.get("hasDocument").and_then(Value::as_bool).unwrap_or(false);
    let mut namespaces = std::collections::HashMap::new();
    if let Some(arr) = v.get("namespaces").and_then(Value::as_array) {
        for item in arr {
            if let Some(ns_view) = parse_settings_ns(item) {
                namespaces.insert(ns_view.ns.clone(), ns_view);
            }
        }
    }
    Ok(SettingsSnapshot { writable, has_document, namespaces })
}

fn mutate_settings(port: u16, cookie: &str, ns: &str, ops: &Value, expected_revision: Option<u64>) -> Result<SettingsNamespaceView, String> {
    let mut args = json!({"ns": ns, "ops": ops});
    if let Some(rev) = expected_revision {
        args["expectedRevision"] = json!(rev);
    }
    let v = rpc(port, cookie, "settings/mutate", json!({"args": args}))
        .map_err(|e| format!("settings/mutate({ns}): {e}"))?;
    parse_settings_ns(&v).ok_or_else(|| format!("settings/mutate({ns}): unexpected response {}", preview(&v, 180)))
}

fn update_settings(port: u16, cookie: &str, ns: &str, patch: &Value, expected_revision: Option<u64>) -> Result<SettingsNamespaceView, String> {
    let mut args = json!({"ns": ns, "patch": patch});
    if let Some(rev) = expected_revision {
        args["expectedRevision"] = json!(rev);
    }
    let v = rpc(port, cookie, "settings/update", json!({"args": args}))
        .map_err(|e| format!("settings/update({ns}): {e}"))?;
    parse_settings_ns(&v).ok_or_else(|| format!("settings/update({ns}): unexpected response {}", preview(&v, 180)))
}

pub(crate) fn is_valid_credential_ref(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(crate) fn derive_key_ref(provider: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = true;
    for ch in provider.to_ascii_uppercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_underscore = false;
        } else if !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_matches('_');
    let base = if trimmed.is_empty() {
        "PROVIDER".to_string()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    };
    format!("{base}_API_KEY")
}

#[cfg(test)]
pub(crate) fn strip_schedule_expected_fields(expected: &Value) -> Value {
    let Some(obj) = expected.as_object() else {
        return expected.clone();
    };
    let mut clean = obj.clone();
    clean.remove("sessionId");
    clean.remove("status");
    clean.remove("lastDelivery");
    Value::Object(clean)
}

fn describe_credentials(port: u16, cookie: &str, refs: &[String]) -> Result<std::collections::HashMap<String, CredentialStatus>, String> {
    let mut valid = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in refs {
        if is_valid_credential_ref(r) && seen.insert(r.clone()) {
            valid.push(r.clone());
        }
    }
    if valid.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut out = std::collections::HashMap::new();
    for chunk in valid.chunks(64) {
        let v = rpc(port, cookie, "credentials/describe", json!({"args": {"refs": chunk}}))
            .map_err(|e| format!("credentials/describe: {e}"))?;
        if let Some(obj) = v.as_object() {
            for (k, val) in obj {
                out.insert(
                    k.clone(),
                    CredentialStatus {
                        configured: val.get("configured").and_then(Value::as_bool).unwrap_or(false),
                        source: val.get("source").and_then(Value::as_str).map(str::to_string),
                        writable: val.get("writable").and_then(Value::as_bool).unwrap_or(false),
                    },
                );
            }
        }
    }
    Ok(out)
}

fn list_configurable_providers(port: u16, cookie: &str) -> Result<Vec<ConfigurableProvider>, String> {
    let v = rpc(port, cookie, "llm/listConfigurableProviders", json!({"args":{}}))
        .map_err(|e| format!("llm/listConfigurableProviders: {e}"))?;
    Ok(v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let provider = p.get("provider").and_then(Value::as_str)?.to_string();
                    let display_name = p.get("displayName").and_then(Value::as_str).unwrap_or(&provider).to_string();
                    let settings_ns = p.get("settingsNs").and_then(Value::as_str).unwrap_or("").to_string();
                    let settings_path = p
                        .get("settingsPath")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    let declared = p.get("declared").and_then(Value::as_bool).unwrap_or(false);
                    let error = p.get("error").and_then(Value::as_str).map(str::to_string);
                    let default_base_url = p.get("defaultBaseURL").and_then(Value::as_str).map(str::to_string);
                    let base_url_env = p
                        .get("baseURLEnv")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    let native_auth = p.get("nativeAuth").and_then(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .or_else(|| v.get("kind").and_then(Value::as_str).map(str::to_string))
                            .or_else(|| v.is_object().then(|| "native".to_string()))
                    });
                    Some(ConfigurableProvider {
                        provider,
                        display_name,
                        settings_ns,
                        settings_path,
                        declared,
                        error,
                        default_base_url,
                        base_url_env,
                        native_auth,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn discover_models(
    port: u16,
    cookie: &str,
    settings_ns: &str,
    provider: Option<&str>,
    base_url: Option<&str>,
    api: Option<&str>,
    api_key: Option<&str>,
) -> Result<Vec<DiscoveredModel>, String> {
    let mut req = serde_json::Map::new();
    if let Some(p) = provider.filter(|s| !s.is_empty()) {
        req.insert("provider".into(), json!(p));
    }
    if let Some(u) = base_url.filter(|s| !s.is_empty()) {
        req.insert("baseURL".into(), json!(u));
    }
    if let Some(a) = api.filter(|s| !s.is_empty()) {
        req.insert("api".into(), json!(a));
    }
    if let Some(k) = api_key.filter(|s| !s.is_empty()) {
        req.insert("apiKey".into(), json!(k));
    }
    let v = rpc(port, cookie, "llm/discoverModels", json!({"args": {"settingsNs": settings_ns, "request": Value::Object(req)}}))
        .map_err(|e| format!("llm/discoverModels: {e}"))?;
    Ok(v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(Value::as_str)?.to_string();
                    let name = m.get("name").and_then(Value::as_str).map(str::to_string);
                    let context_window = m.get("contextWindow").and_then(Value::as_u64);
                    let max_tokens = m.get("maxTokens").and_then(Value::as_u64);
                    let input_modalities = m
                        .get("inputModalities")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    Some(DiscoveredModel { id, name, context_window, max_tokens, input_modalities })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn parse_account_wallets(arr: Option<&Vec<Value>>) -> Vec<AccountWalletDto> {
    arr.map(|items| {
        items
            .iter()
            .filter_map(|w| {
                let bal = w.get("balance").and_then(Value::as_str)?;
                let currency = w
                    .get("currency")
                    .and_then(Value::as_str)
                    .unwrap_or("CNY")
                    .to_string();
                Some(AccountWalletDto {
                    currency,
                    balance: short_decimal(bal),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

fn parse_account_view(
    v: &Value,
    wallets: Vec<AccountWalletDto>,
    bonus_wallets: Vec<AccountWalletDto>,
) -> AccountStateDto {
    let links = v.get("links");
    let attempt = v.get("attempt").filter(|a| !a.is_null());
    let bonus_balance = bonus_wallets
        .first()
        .map(|w| w.balance.clone())
        .unwrap_or_default();
    AccountStateDto {
        status: v.get("status").and_then(Value::as_str).unwrap_or("signed-out").to_string(),
        usage_url: links.and_then(|l| l.get("usageUrl")).and_then(Value::as_str).unwrap_or("").to_string(),
        top_up_url: links.and_then(|l| l.get("topUpUrl")).and_then(Value::as_str).unwrap_or("").to_string(),
        attempt_id: attempt.and_then(|a| a.get("id")).and_then(Value::as_str).map(str::to_string),
        attempt_phase: attempt.and_then(|a| a.get("phase")).and_then(Value::as_str).map(str::to_string),
        authorize_url: attempt.and_then(|a| a.get("authorizeUrl")).and_then(Value::as_str).map(str::to_string),
        error_code: attempt.and_then(|a| a.get("errorCode")).and_then(Value::as_str).map(str::to_string),
        bonus_balance,
        wallets,
        bonus_wallets,
    }
}

fn short_decimal(bal: &str) -> String {
    bal.find('.')
        .map(|i| bal[..(i + 3).min(bal.len())].to_string())
        .unwrap_or_else(|| bal.to_string())
}

fn query_account_wallets(
    port: u16,
    cookie: &str,
    locale: &str,
) -> (Vec<AccountWalletDto>, Vec<AccountWalletDto>) {
    let client = json!({"version": env!("CARGO_PKG_VERSION"), "locale": locale, "timezoneOffsetSeconds": 28800});
    let Ok(bv) = rpc(port, cookie, "account/getBalance", json!({"args": {"client": client}})) else {
        return (Vec::new(), Vec::new());
    };
    let wallets = parse_account_wallets(bv.get("value").and_then(Value::as_array));
    let bonus = parse_account_wallets(bv.get("bonusWallets").and_then(Value::as_array));
    (wallets, bonus)
}

fn fetch_account_state(port: u16, cookie: &str, locale: &str) -> Result<AccountStateDto, String> {
    let v = rpc(port, cookie, "account/getState", json!({"args":{}}))
        .map_err(|e| format!("account/getState: {e}"))?;
    let (wallets, bonus_wallets) = query_account_wallets(port, cookie, locale);
    Ok(parse_account_view(&v, wallets, bonus_wallets))
}

fn parse_plugin_entry(v: &Value, locale: &str) -> Option<PluginEntryDto> {
    let entry_id = v.get("entryId").and_then(Value::as_str)?.to_string();
    let module_name = v.get("moduleName").and_then(Value::as_str).unwrap_or("").to_string();
    let meta = v.get("meta");
    let title = resolve_localized_text_for(meta.and_then(|m| m.get("title")), locale);
    let description = resolve_localized_text_for(meta.and_then(|m| m.get("description")), locale);
    let error = meta.and_then(|m| m.get("error")).and_then(Value::as_str).map(str::to_string);
    Some(PluginEntryDto {
        entry_id,
        module_name,
        title,
        description,
        error,
        enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(false),
        fiber_phase: v.get("fiberPhase").and_then(Value::as_str).map(str::to_string),
        patch_id: v.get("patchId").and_then(Value::as_str).map(str::to_string),
        read_only_reason: v.get("readOnlyReason").and_then(Value::as_str).map(str::to_string),
    })
}

fn fetch_plugin_bundles(port: u16, cookie: &str, locale: &str) -> Result<Vec<BundleInfoDto>, String> {
    let v = rpc(port, cookie, "pluginManager/listBundles", json!({"args":{}}))
        .map_err(|e| format!("pluginManager/listBundles: {e}"))?;
    let Some(arr) = v.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|b| {
            let name = b.get("name").and_then(Value::as_str)?.to_string();
            let meta = b.get("meta");
            let meta_title = resolve_localized_text_for(meta.and_then(|m| m.get("title")), locale);
            let title = if meta_title.is_empty() { name.clone() } else { meta_title };
            let meta_desc = resolve_localized_text_for(meta.and_then(|m| m.get("description")), locale);
            let description = if meta_desc.is_empty() {
                b.get("description").and_then(Value::as_str).unwrap_or("").to_string()
            } else {
                meta_desc
            };
            let rows = b
                .get("rows")
                .and_then(Value::as_array)
                .map(|rs| {
                    rs.iter()
                        .filter_map(|r| {
                            let row_id = r.get("rowId").and_then(Value::as_str).unwrap_or("").to_string();
                            let module_name = r.get("moduleName").and_then(Value::as_str)?.to_string();
                            let rmeta = r.get("meta");
                            Some(BundleRowDto {
                                row_id,
                                module_name,
                                title: resolve_localized_text_for(rmeta.and_then(|m| m.get("title")), locale),
                                description: resolve_localized_text_for(rmeta.and_then(|m| m.get("description")), locale),
                                error: rmeta.and_then(|m| m.get("error")).and_then(Value::as_str).map(str::to_string),
                                entry_id: r.get("entryId").and_then(Value::as_str).map(str::to_string),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let overrides = b
                .get("overrides")
                .and_then(Value::as_array)
                .map(|o| o.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let err_obj = b.get("error");
            Some(BundleInfoDto {
                name,
                version: b.get("version").and_then(Value::as_str).map(str::to_string),
                title,
                description,
                meta_error: meta.and_then(|m| m.get("error")).and_then(Value::as_str).map(str::to_string),
                enabled: b.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                installed: b.get("installed").and_then(Value::as_bool).unwrap_or(false),
                optional: b.get("optional").and_then(Value::as_bool).unwrap_or(false),
                removable: b.get("removable").and_then(Value::as_bool).unwrap_or(false),
                update: b.get("update").and_then(Value::as_str).map(str::to_string),
                availability: b.get("availability").and_then(Value::as_str).map(str::to_string),
                install_target: b
                    .get("installTarget")
                    .and_then(|t| t.get("spec"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                read_only_reason: b.get("readOnlyReason").and_then(Value::as_str).map(str::to_string),
                error_code: err_obj.and_then(|e| e.get("code")).and_then(Value::as_str).map(str::to_string),
                error_diagnostic: err_obj.and_then(|e| e.get("diagnostic")).and_then(Value::as_str).map(str::to_string),
                rows,
                overrides,
            })
        })
        .collect())
}

fn fetch_plugin_list(port: u16, cookie: &str, locale: &str) -> Result<Vec<PluginEntryDto>, String> {
    let v = rpc(port, cookie, "pluginManager/listPlugins", json!({"args":{}}))
        .map_err(|e| format!("pluginManager/listPlugins: {e}"))?;
    Ok(v.as_array()
        .map(|a| a.iter().filter_map(|p| parse_plugin_entry(p, locale)).collect())
        .unwrap_or_default())
}

fn fetch_plugin_inventory(port: u16, cookie: &str, locale: &str) -> Result<PluginInventorySnapshotDto, String> {
    let v = rpc(port, cookie, "pluginInventory/list", json!({"args":{}}))
        .map_err(|e| format!("pluginInventory/list: {e}"))?;
    let management_available = v.get("managementAvailable").and_then(Value::as_bool).unwrap_or(false);
    let entries = v
        .get("entries")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|p| parse_plugin_entry(p, locale)).collect())
        .unwrap_or_default();
    let agent_presets = v
        .get("agentPresets")
        .and_then(Value::as_array)
        .map(|ps| {
            ps.iter()
                .filter_map(|p| {
                    let id = p.get("id").and_then(Value::as_str)?.to_string();
                    let name = p.get("name").and_then(Value::as_str).unwrap_or(&id).to_string();
                    let is_default = p.get("isDefault").and_then(Value::as_bool).unwrap_or(false);
                    let broken = p.get("broken").and_then(Value::as_str).map(str::to_string);
                    let rows = p
                        .get("rows")
                        .and_then(Value::as_array)
                        .map(|rs| {
                            rs.iter()
                                .filter_map(|r| {
                                    let module_name = r.get("moduleName").and_then(Value::as_str)?.to_string();
                                    let rmeta = r.get("meta");
                                    let enabled = match r.get("enabled") {
                                        Some(Value::Bool(true)) => "true".to_string(),
                                        Some(Value::String(s)) => s.clone(),
                                        _ => "false".to_string(),
                                    };
                                    Some(InventoryPresetRowDto {
                                        entry_id: r.get("entryId").and_then(Value::as_str).map(str::to_string),
                                        module_name,
                                        title: resolve_localized_text_for(rmeta.and_then(|m| m.get("title")), locale),
                                        description: resolve_localized_text_for(rmeta.and_then(|m| m.get("description")), locale),
                                        error: rmeta.and_then(|m| m.get("error")).and_then(Value::as_str).map(str::to_string),
                                        enabled,
                                        condition: r.get("condition").and_then(Value::as_str).map(str::to_string),
                                        fiber_phase: r.get("fiberPhase").and_then(Value::as_str).map(str::to_string),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(InventoryPresetDto { id, name, is_default, broken, rows })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(PluginInventorySnapshotDto { management_available, entries, agent_presets })
}

fn fetch_plugin_registries(port: u16, cookie: &str) -> Result<PluginRegistriesDto, String> {
    let v = rpc(port, cookie, "pluginManager/registries", json!({"args":{}}))
        .map_err(|e| format!("pluginManager/registries: {e}"))?;
    Ok(PluginRegistriesDto {
        registry: v.get("registry").and_then(Value::as_str).map(str::to_string),
        fallback_registries: v
            .get("fallbackRegistries")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
        resolved: v.get("resolved").and_then(Value::as_str).map(str::to_string),
    })
}

fn fetch_bundle_detail(port: u16, cookie: &str, name: &str, language: &str) -> Result<Option<String>, String> {
    let v = rpc(
        port,
        cookie,
        "pluginManager/readBundleDetail",
        json!({"args": {"name": name, "language": language, "options": {"npmFileSources": []}}}),
    )
    .map_err(|e| format!("pluginManager/readBundleDetail: {e}"))?;
    if v.get("status").and_then(Value::as_str) == Some("found") {
        Ok(v.get("markdown").and_then(Value::as_str).map(str::to_string))
    } else {
        Ok(None)
    }
}

fn check_bundle_versions(port: u16, cookie: &str, name: &str) -> Result<BundleVersionsDto, String> {
    let v = rpc(
        port,
        cookie,
        "pluginManager/listVersions",
        json!({"args": {"name": name, "options": {}}}),
    )
    .map_err(|e| format!("pluginManager/listVersions: {e}"))?;
    let status = v.get("status").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let installed = v.get("installed").and_then(Value::as_str).unwrap_or("").to_string();
    let registry = v.get("registry").and_then(Value::as_str).map(str::to_string);
    let reason = v.get("reason").and_then(Value::as_str).map(str::to_string);
    let omitted = v.get("omitted").and_then(Value::as_u64).unwrap_or(0) as usize;
    let versions = v
        .get("versions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|it| {
                    let version = it.get("version").and_then(Value::as_str)?.to_string();
                    let tags = it
                        .get("tags")
                        .and_then(Value::as_array)
                        .map(|ts| ts.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    let incomp = it.get("incompatible").and_then(|inc| {
                        inc.get("runtimeVersion")
                            .and_then(Value::as_str)
                            .map(|rv| format!("DSH {rv}"))
                    });
                    Some(PluginVersionDto {
                        version,
                        published_at: it.get("publishedAt").and_then(Value::as_str).map(str::to_string),
                        tags,
                        prerelease: it.get("prerelease").and_then(Value::as_bool).unwrap_or(false),
                        deprecated: it.get("deprecated").and_then(Value::as_str).map(str::to_string),
                        bundle: it.get("bundle").and_then(Value::as_bool).unwrap_or(true),
                        incompatible: incomp,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(BundleVersionsDto { status, installed, registry, versions, omitted, reason })
}

fn fetch_market_indexes(port: u16, cookie: &str, locale: &str) -> Result<Vec<MarketIndexSummaryDto>, String> {
    let v = match rpc(port, cookie, "pluginMarket/listIndexes", json!({"args": {}})) {
        Ok(v) => v,
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("not found") || msg.contains("Unknown method") || msg.contains("unavailable") {
                return Ok(Vec::new());
            }
            return Err(format!("pluginMarket/listIndexes: {msg}"));
        }
    };
    let Some(arr) = v.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|it| {
            let url = it.get("url").and_then(Value::as_str)?.to_string();
            let title_loc = resolve_localized_text_for(it.get("title"), locale);
            let title = if title_loc.is_empty() { url.clone() } else { title_loc };
            let description = resolve_localized_text_for(it.get("description"), locale);
            Some(MarketIndexSummaryDto {
                url,
                title,
                description,
                error: it.get("error").and_then(Value::as_str).map(str::to_string),
            })
        })
        .collect())
}

fn search_plugin_market(
    port: u16,
    cookie: &str,
    url: &str,
    text_q: &str,
    category: Option<&str>,
    locale: &str,
) -> Result<MarketSearchResultDto, String> {
    let mut query = json!({
        "sort": if text_q.trim().is_empty() { json!({"kind": "index"}) } else { json!({"kind": "relevance"}) },
        "offset": 0,
        "limit": 50
    });
    if !text_q.trim().is_empty() {
        query["text"] = json!(text_q.trim());
    }
    if let Some(cat) = category.filter(|c| !c.is_empty()) {
        query["category"] = json!(cat);
    }
    let v = rpc(
        port,
        cookie,
        "pluginMarket/search",
        json!({"args": {"url": url, "query": query}}),
    )
    .map_err(|e| format!("pluginMarket/search: {e}"))?;
    let categories = v
        .get("metadata")
        .and_then(|m| m.get("categories"))
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .map(|(id, decl)| {
                    let t = resolve_localized_text_for(decl.get("title"), locale);
                    (id.clone(), if t.is_empty() { id.clone() } else { t })
                })
                .collect()
        })
        .unwrap_or_default();
    let entries: Vec<MarketPluginEntryDto> = v
        .get("entries")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|it| {
                    let name = it.get("name").and_then(Value::as_str)?.to_string();
                    let t = resolve_localized_text_for(it.get("title"), locale);
                    let title = if t.is_empty() { name.clone() } else { t };
                    let description = resolve_localized_text_for(it.get("description"), locale);
                    let author = it.get("author").and_then(Value::as_str).unwrap_or("").to_string();
                    let default_version = it.get("defaultVersion").and_then(Value::as_str).map(str::to_string);
                    let install_status = it
                        .get("installation")
                        .and_then(|ins| ins.get("status"))
                        .and_then(Value::as_str)
                        .unwrap_or("not-installed")
                        .to_string();
                    let meta = it.get("metadata");
                    let category = meta
                        .and_then(|m| m.get("category"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let labels = meta
                        .and_then(|m| m.get("labels"))
                        .and_then(Value::as_array)
                        .map(|ls| ls.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    let versions = it.get("versions").and_then(Value::as_array);
                    let picked_ver = versions.and_then(|vs| {
                        default_version
                            .as_deref()
                            .and_then(|dv| vs.iter().find(|v| v.get("version").and_then(Value::as_str) == Some(dv)))
                            .or_else(|| vs.first())
                    });
                    let latest_published = picked_ver
                        .and_then(|pv| pv.get("publishedAt"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let install_obj = picked_ver.and_then(|pv| pv.get("install"));
                    let install_spec = install_obj.and_then(|io| match io.get("kind").and_then(Value::as_str) {
                        Some("registry") => {
                            let pkg = io.get("package").and_then(Value::as_str).unwrap_or(name.as_str());
                            let ver = io.get("version").and_then(Value::as_str);
                            Some(ver.map(|vv| format!("{pkg}@{vv}")).unwrap_or_else(|| pkg.to_string()))
                        }
                        Some("git") => io.get("url").and_then(Value::as_str).map(str::to_string),
                        _ => None,
                    });
                    let install_registry = install_obj
                        .and_then(|io| io.get("registry"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    Some(MarketPluginEntryDto {
                        name,
                        title,
                        description,
                        author,
                        default_version,
                        latest_published,
                        install_status,
                        category,
                        labels,
                        install_spec,
                        install_registry,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let total = v.get("total").and_then(Value::as_u64).unwrap_or(entries.len() as u64) as usize;
    Ok(MarketSearchResultDto {
        url: url.to_string(),
        entries,
        categories,
        total,
    })
}

fn format_plugin_change_result(v: &Value, default_ok: &str) -> Result<String, String> {
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        let code = err.get("code").and_then(Value::as_str).unwrap_or("error");
        let diag = err.get("diagnostic").and_then(Value::as_str).unwrap_or("");
        return Err(if diag.is_empty() { code.to_string() } else { format!("{code}: {diag}") });
    }
    match v.get("application").and_then(Value::as_str) {
        Some("restart-required") => Ok("更改已保存，将在下次启动时生效".to_string()),
        Some("overridden") => Ok("已保存，但当前被更高优先级配置覆盖".to_string()),
        Some("failed") => Err("操作未能应用".to_string()),
        Some("cancelled") => Err("操作已取消".to_string()),
        _ => Ok(default_ok.to_string()),
    }
}

fn parse_delivery(v: &Value) -> Option<ScheduleDeliveryDto> {
    Some(ScheduleDeliveryDto {
        scheduled_at: v.get("scheduledAt").and_then(Value::as_str).unwrap_or("").to_string(),
        delivered_at: v.get("deliveredAt").and_then(Value::as_str)?.to_string(),
        message_id: v.get("messageId").and_then(Value::as_str).unwrap_or("").to_string(),
        prompt: v.get("prompt").and_then(Value::as_str).map(str::to_string),
    })
}

pub fn parse_schedule_catalog(v: &Value) -> Vec<ScheduleEntryDto> {
    let Some(arr) = v.as_array() else { return Vec::new() };
    arr.iter()
        .filter_map(|it| {
            let id = it.get("id").and_then(Value::as_str)?.to_string();
            let target_kind = it
                .get("target")
                .and_then(|t| t.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("session")
                .to_string();
            let session_id = it
                .get("sessionId")
                .and_then(Value::as_str)
                .or_else(|| it.get("target").and_then(|t| t.get("sessionId")).and_then(Value::as_str))
                .or_else(|| it.get("lastDelivery").and_then(|d| d.get("targetSessionId")).and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let kind = it.get("kind").and_then(Value::as_str).unwrap_or("after").to_string();
            let title = it.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            let prompt = it.get("prompt").and_then(Value::as_str).unwrap_or("").to_string();
            let scheduled_at = it.get("scheduledAt").and_then(Value::as_str).unwrap_or("").to_string();
            let status = it.get("status").and_then(Value::as_str).unwrap_or("active").to_string();
            let weekdays = it
                .get("weekdays")
                .and_then(Value::as_array)
                .map(|ws| ws.iter().filter_map(Value::as_u64).map(|n| n as u8).collect())
                .unwrap_or_default();
            Some(ScheduleEntryDto {
                id,
                session_id,
                kind,
                title,
                prompt,
                scheduled_at,
                status,
                after_seconds: it.get("afterSeconds").and_then(Value::as_u64),
                every_seconds: it.get("everySeconds").and_then(Value::as_u64),
                time: it.get("time").and_then(Value::as_str).unwrap_or("").to_string(),
                time_zone: it.get("timeZone").and_then(Value::as_str).unwrap_or("").to_string(),
                weekdays,
                expression: it.get("expression").and_then(Value::as_str).unwrap_or("").to_string(),
                rrule: it.get("rrule").and_then(Value::as_str).unwrap_or("").to_string(),
                target_kind,
                updated_at: it.get("updatedAt").and_then(Value::as_str).map(str::to_string),
                last_delivery: it.get("lastDelivery").and_then(parse_delivery),
                raw_record: it.clone(),
            })
        })
        .collect()
}

fn fetch_schedule_catalog(port: u16, cookie: &str) -> Result<Vec<ScheduleEntryDto>, String> {
    let v = rpc(port, cookie, "schedule/catalog", json!({"args":{}}))
        .map_err(|e| format!("schedule/catalog: {e}"))?;
    Ok(parse_schedule_catalog(&v))
}

fn fetch_schedule_history(
    port: u16,
    cookie: &str,
    session_id: &str,
    id: &str,
    limit: u32,
    before: Option<&str>,
) -> Result<ScheduleHistoryPageDto, String> {
    let mut req = json!({"sessionId": session_id, "id": id, "limit": limit});
    if let Some(b) = before.filter(|s| !s.is_empty()) {
        req["before"] = json!(b);
    }
    let v = rpc(port, cookie, "schedule/history", json!({"args": {"request": req}}))
        .map_err(|e| format!("schedule/history: {e}"))?;
    if let Some(code) = v.get("code").and_then(Value::as_str) {
        return Err(code.to_string());
    }
    let records = v
        .get("records")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(parse_delivery).collect())
        .unwrap_or_default();
    let ret = v.get("retention");
    Ok(ScheduleHistoryPageDto {
        id: v.get("id").and_then(Value::as_str).unwrap_or(id).to_string(),
        records,
        earlier_unavailable: v.get("earlierRecordsUnavailable").and_then(Value::as_bool).unwrap_or(false),
        earlier_pruned: v.get("earlierRecordsPruned").and_then(Value::as_bool).unwrap_or(false),
        retention_days: ret.and_then(|r| r.get("days")).and_then(Value::as_u64).unwrap_or(0),
        retention_records: ret.and_then(|r| r.get("records")).and_then(Value::as_u64).unwrap_or(0),
        next_before: v.get("nextBefore").and_then(Value::as_str).map(str::to_string),
    })
}

fn build_local_crumbs(target: &std::path::Path) -> Vec<DirPickerCrumb> {
    let mut crumbs = Vec::new();
    let mut cur = Some(target);
    while let Some(p) = cur {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| p.to_str().unwrap_or("/"))
            .to_string();
        crumbs.push(DirPickerCrumb {
            name,
            path: p.to_string_lossy().to_string(),
            hidden: false,
        });
        let parent = p.parent();
        if parent == Some(p) {
            break;
        }
        cur = parent;
    }
    crumbs.reverse();
    crumbs
}

pub fn dir_picker_list_local(path: Option<&str>) -> Result<DirPickerListing, String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    let target = path
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(&home));
    let rd = std::fs::read_dir(&target).map_err(|e| format!("无法读取目录 {}: {e}", target.display()))?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in rd {
        let Ok(ent) = item else { continue };
        let Ok(ft) = ent.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        if entries.len() >= 1000 {
            truncated = true;
            break;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        let hidden = name.starts_with('.');
        entries.push(DirPickerEntry {
            path: ent.path().to_string_lossy().to_string(),
            name,
            hidden,
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let path_str = target.to_string_lossy().to_string();
    Ok(DirPickerListing {
        crumbs: build_local_crumbs(&target),
        path: path_str,
        home,
        entries,
        truncated,
    })
}

fn dir_picker_list_rpc_or_local(port: u16, cookie: &str, path: Option<&str>) -> Result<DirPickerListing, String> {
    let args = match path.filter(|s| !s.trim().is_empty()) {
        Some(p) => json!({"args": {"path": p}}),
        None => json!({"args": {}}),
    };
    if let Ok(v) = rpc(port, cookie, "directoryPicker/list", args)
        && let Some(resolved) = v.get("path").and_then(Value::as_str)
    {
        let home = v.get("home").and_then(Value::as_str).unwrap_or(resolved).to_string();
        let parse_items = |key: &str| -> Vec<(String, String, bool)> {
            v.get(key)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|e| {
                            Some((
                                e.get("name").and_then(Value::as_str)?.to_string(),
                                e.get("path").and_then(Value::as_str)?.to_string(),
                                e.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        return Ok(DirPickerListing {
            path: resolved.to_string(),
            home,
            crumbs: parse_items("crumbs")
                .into_iter()
                .map(|(name, path, hidden)| DirPickerCrumb { name, path, hidden })
                .collect(),
            entries: parse_items("entries")
                .into_iter()
                .map(|(name, path, hidden)| DirPickerEntry { name, path, hidden })
                .collect(),
            truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    dir_picker_list_local(path)
}

fn dir_picker_create_rpc_or_local(port: u16, cookie: &str, path: &str, name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains(['/', '\\']) {
        return Err("请输入合法的文件夹名称".to_string());
    }
    if let Ok(v) = rpc(
        port,
        cookie,
        "directoryPicker/createDirectory",
        json!({"args": {"path": path, "name": trimmed}}),
    ) && let Some(created) = v.as_str()
    {
        return Ok(created.to_string());
    }
    let full = std::path::Path::new(path).join(trimmed);
    std::fs::create_dir(&full).map_err(|e| format!("创建文件夹失败：{e}"))?;
    Ok(full.to_string_lossy().to_string())
}

/// client metadata 形状 {version,locale,timezoneOffsetSeconds}；
/// 响应 {status:"ready",value:{…}} 二层解包。东八区硬编码的替代：时区偏移
/// 对 profile/balance 内容无影响（server 用它本地化文案，数值不变）。
fn query_account(port: u16, cookie: &str, locale: &str) -> Result<(String, String, String, String), String> {
    let client = serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "locale": locale, "timezoneOffsetSeconds": 28800});
    let pv = rpc(port, cookie, "account/getProfile", serde_json::json!({"args": {"client": client}}))
        .map_err(|e| format!("account/getProfile: {e}"))?;
    if pv.get("status").and_then(Value::as_str) != Some("ready") {
        return Err("account/getProfile not ready".to_string());
    }
    let inner = pv.get("value").cloned().unwrap_or(Value::Null);
    let name = inner.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let contact = inner.get("contact").and_then(Value::as_str).unwrap_or("").to_string();
    let avatar_url = inner
        .get("avatarUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // balance 是增强信息，失败不应吞掉 profile（上游 details 也是分离投影）。
    let bal = rpc(port, cookie, "account/getBalance", serde_json::json!({"args": {"client": client}}))
        .ok()
        .and_then(|bv| {
            bv.get("value")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|w| w.get("balance"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    // 余额串是多位小数十进制——截两位展示（¥57.74 官方形态）。
    let short = bal.find('.').map(|i| {
        let end = (i + 3).min(bal.len());
        bal[..end].to_string()
    }).unwrap_or(bal);
    if name.is_empty() && contact.is_empty() {
        return Err("account: empty profile identity".to_string());
    }
    Ok((name, contact, short, avatar_url))
}

fn query_catalog(port: u16, cookie: &str) -> Result<CatalogInfo, String> {
    let v = rpc(port, cookie, "session/modelCatalog", json!({"args":{}}))
        .map_err(|e| format!("session/modelCatalog: {e}"))?;
    let default_spec = v.get("default").and_then(|d| {
        let p = d.get("provider").and_then(Value::as_str)?;
        let m = d.get("model").and_then(Value::as_str)?;
        Some(format!("{p}/{m}"))
    });
    let groups = v
        .get("groups")
        .and_then(Value::as_array)
        .map(|gs| {
            gs.iter()
                .filter_map(|g| {
                    let id = g.get("id").and_then(Value::as_str)?.to_string();
                    let name = g.get("name").and_then(Value::as_str).unwrap_or(&id).to_string();
                    let models = g
                        .get("models")
                        .and_then(Value::as_array)
                        .map(|ms| {
                            ms.iter()
                                .filter_map(|m| {
                                    let mid = m.get("id").and_then(Value::as_str)?.to_string();
                                    let mname = m.get("name").and_then(Value::as_str).unwrap_or(&mid).to_string();
                                    let reasoning = m.get("reasoning");
                                    let efforts = reasoning
                                        .and_then(|r| r.get("efforts"))
                                        .and_then(Value::as_array)
                                        .map(|es| {
                                            es.iter()
                                                .filter_map(|e| {
                                                    let eid = e.get("id").and_then(Value::as_str)?.to_string();
                                                    let ename = e.get("name").and_then(Value::as_str).unwrap_or(&eid).to_string();
                                                    Some((eid, ename))
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let default_effort = reasoning.and_then(|r| r.get("defaultEffort")).and_then(Value::as_str).map(str::to_string);
                                    Some(CatalogModel { id: mid, name: mname, efforts, default_effort })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(CatalogGroup { id, name, models })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(CatalogInfo { default_spec, groups })
}

fn select_model(port: u16, cookie: &str, session_id: &str, provider: &str, model: &str, effort: Option<&str>) -> Result<(), String> {
    // reasoningEffort 是 ModelSelection 可选字段（schema 实证）——None 时键缺席（host 用默认档）。
    let mut request = json!({
        "sessionId": session_id,
        "provider": provider,
        "model": model,
    });
    if let Some(e) = effort {
        request["reasoningEffort"] = json!(e);
    }
    let payload = json!({"args":{"request": request}});
    rpc(port, cookie, "session/selectModel", payload)
        .map(|_| ())
        .map_err(|e| format!("session/selectModel: {e}"))
}

/// smoke 的进程级退出：flush capture → 杀 host 子进程 → `process::exit`。
/// 退出码约定：0 = turn completed；1 = turn error/abort/未知 reason；
/// 2 = 硬超时（DSH_SHELL_SMOKE_TIMEOUT）；3 = 引导链路失败（boot/auth/mux/建会话/发 prompt）。
/// host 在共享槽里，谁先取到谁杀——UI 若已先杀（用户关窗）这里空转，幂等。
fn smoke_exit(host: &SharedHost, capture: &mut Option<std::fs::File>, code: i32, why: &str) -> ! {
    eprintln!("[dsh-shell] smoke: exiting code={code} — {why}");
    if let Some(cap) = capture.as_mut() {
        use std::io::Write;
        let _ = cap.flush();
    }
    kill_shared_host(host);
    eprintln!("[dsh-shell] smoke: host reaped, process::exit({code})");
    std::process::exit(code);
}

/// smoke 自动退出扫描：在一帧 follow item 的内层 payload 里找 `turn/end`，返回 reason.kind。
/// 覆盖两种到达形态：增量 `event` 帧，以及 opening snapshot 的 records——快速 turn
/// 可能在快照生成时已完结（窗口小但存在）。smoke 每次建的是全新会话，
/// 会话内任何 turn/end 都是本 prompt 的，首见即结。
fn turn_end_kind(inner: &Value) -> Option<String> {
    fn kind_of(ev: &Value) -> Option<String> {
        if ev.get("type").and_then(Value::as_str) != Some("turn/end") {
            return None;
        }
        Some(
            ev.get("data")
                .and_then(|d| d.get("reason"))
                .and_then(|r| r.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        )
    }
    match inner.get("type").and_then(Value::as_str) {
        Some("event") => kind_of(&inner["event"]),
        Some("snapshot") => inner
            .get("records")
            .and_then(Value::as_array)
            .and_then(|recs| recs.iter().find_map(|r| kind_of(&r["event"]))),
        _ => None,
    }
}

static NET_THREAD: std::sync::Mutex<Option<std::thread::Thread>> = std::sync::Mutex::new(None);

fn bind_net_thread() {
    if let Ok(mut slot) = NET_THREAD.lock() {
        *slot = Some(std::thread::current());
    }
}

pub(crate) fn wake_net() {
    if let Ok(slot) = NET_THREAD.lock()
        && let Some(thread) = slot.as_ref()
    {
        thread.unpark();
    }
}

fn send_cmd(tx: &mpsc::Sender<Cmd>, cmd: Cmd) {
    let _ = tx.send(cmd);
    wake_net();
}

struct BootSession {
    port: u16,
    cookie: String,
    origin: dsh_wire::Origin,
    web_url: String,
    host_attached: bool,
}

fn prepare_session(
    ui: &mpsc::Sender<NetEvent>,
    waker: &rune::Waker,
    cmd: &mpsc::Receiver<Cmd>,
    host: &SharedHost,
    smoke: bool,
    capture: &mut Option<std::fs::File>,
    t_boot: Instant,
) -> Option<BootSession> {
    #[cfg(target_os = "android")]
    {
        let _ = (host, smoke, capture, t_boot);
        prepare_android(ui, waker, cmd)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = cmd;
        prepare_desktop(ui, waker, host, smoke, capture, t_boot)
    }
}

#[cfg(target_os = "android")]
fn adopt_connected_link(
    link: &dsh_wire::Link,
    port: &mut u16,
    cookie: &mut String,
    mux_conn: &mut MuxConn,
    follow_session: &mut Option<String>,
    follow_parent: &mut Option<String>,
    client_id: &mut String,
    ui: &mpsc::Sender<NetEvent>,
    waker: &rune::Waker,
    host: &SharedHost,
) {
    send(ui, waker, NetEvent::Session(Session::Opening));
    match open_link(link) {
        Ok(boot) => {
            *port = boot.port;
            *cookie = boot.cookie.clone();
            dsh_wire::install_dial(&boot.origin);
            *follow_session = None;
            *follow_parent = None;
            client_id.clear();
            *mux_conn = MuxConn::Dead { attempt: 0, next_attempt: Instant::now() };
            send(
                ui,
                waker,
                NetEvent::Session(Session::Ready {
                    origin: boot.origin.authority(),
                    cookie: boot.cookie,
                }),
            );
            send(
                ui,
                waker,
                NetEvent::Booted { port: *port, host: Arc::clone(host), web_url: boot.web_url },
            );
            let port_now = *port;
            let cookie_bg = cookie.clone();
            let ui_bg = ui.clone();
            let waker_bg = waker.clone();
            std::thread::spawn(move || match list_sessions(port_now, &cookie_bg) {
                Ok(list) => send(&ui_bg, &waker_bg, NetEvent::Sessions(list)),
                Err(e) => send(&ui_bg, &waker_bg, NetEvent::Error(e)),
            });
        }
        Err(message) => send(ui, waker, NetEvent::Session(Session::Failed { message })),
    }
}

#[cfg(target_os = "android")]
fn prepare_android(ui: &mpsc::Sender<NetEvent>, waker: &rune::Waker, cmd: &mpsc::Receiver<Cmd>) -> Option<BootSession> {
    loop {
        match cmd.recv_timeout(Duration::from_millis(200)) {
            Ok(Cmd::Shutdown) => return None,
            Ok(Cmd::Connect(link)) => {
                send(ui, waker, NetEvent::Session(Session::Opening));
                match open_link(&link) {
                    Ok(boot) => {
                        send(
                            ui,
                            waker,
                            NetEvent::Session(Session::Ready {
                                origin: boot.origin.authority(),
                                cookie: boot.cookie.clone(),
                            }),
                        );
                        return Some(boot);
                    }
                    Err(message) => send(ui, waker, NetEvent::Session(Session::Failed { message })),
                }
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(target_os = "android")]
fn open_link(link: &dsh_wire::Link) -> Result<BootSession, String> {
    match link {
        dsh_wire::Link::Direct { origin, token } => {
            let cookie = dsh_wire::authenticate_origin(origin, token).map_err(|e| e.to_string())?;
            let web_url = format!("{}/?token={token}", origin.authority());
            Ok(BootSession {
                port: origin.port,
                cookie,
                origin: origin.clone(),
                web_url,
                host_attached: true,
            })
        }
        dsh_wire::Link::Frp { secret, bind_port, fingerprint, .. } => {
            let toml = dsh_wire::render_visitor_toml(link)?;
            let _ = write_visitor_toml(&toml);
            let Some(bin) = dsh_wire::frpc_binary() else {
                return Err("隧道程序缺失（tunnel binary is missing），配置已保存".into());
            };
            let path = write_visitor_toml(&toml).ok_or_else(|| "无法写入 frpc 配置".to_string())?;
            let child = std::process::Command::new(bin)
                .arg("-c")
                .arg(&path)
                .spawn()
                .map_err(|e| format!("frpc: {e}"))?;
            keep_frpc(child);
            let pin = dsh_wire::optional_pin(fingerprint.as_deref())?;
            let origin = dsh_wire::Origin {
                host: "127.0.0.1".into(),
                port: *bind_port,
                tls: true,
                pin,
            };
            let mut last = "gateway login failed".to_string();
            for _ in 0..20 {
                match dsh_wire::gateway_login(&origin, secret, "android") {
                    Ok(cookie) => {
                        let web_url = origin.authority();
                        return Ok(BootSession {
                            port: origin.port,
                            cookie,
                            origin,
                            web_url,
                            host_attached: true,
                        });
                    }
                    Err(e) => last = e.to_string(),
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(last)
        }
    }
}

#[cfg(target_os = "android")]
fn write_visitor_toml(toml: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("dsh-android");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("frpc-visitor.toml");
    std::fs::write(&path, toml).ok()?;
    Some(path)
}

#[cfg(target_os = "android")]
fn keep_frpc(child: std::process::Child) {
    static SLOT: Mutex<Option<std::process::Child>> = Mutex::new(None);
    let mut slot = SLOT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut old) = slot.take() {
        let _ = old.kill();
        let _ = old.wait();
    }
    *slot = Some(child);
}

#[cfg(not(target_os = "android"))]
fn prepare_desktop(
    ui: &mpsc::Sender<NetEvent>,
    waker: &rune::Waker,
    host: &SharedHost,
    smoke: bool,
    capture: &mut Option<std::fs::File>,
    t_boot: Instant,
) -> Option<BootSession> {
    let attached_url = if !smoke {
        std::env::var("DSH_HOST_URL").ok().filter(|s| !s.trim().is_empty())
    } else {
        None
    };
    let (port, token, host_attached) = if let Some((ap, at)) = attached_url.as_deref().and_then(dsh_host::parse_banner) {
        eprintln!("[dsh-shell] lifecycle: host-attached port={ap} host_boot_ms=0");
        (ap, at, true)
    } else {
        eprintln!("[dsh-shell] net: spawning host (real home)…");
        let booted = match spawn_host() {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[dsh-shell] net: host boot FAILED: {e}");
                send(ui, waker, NetEvent::Session(Session::Failed { message: e.to_string() }));
                send(ui, waker, NetEvent::BootFailed(format!("{e}")));
                if smoke {
                    smoke_exit(host, capture, 3, "host boot failed");
                }
                return None;
            }
        };
        let port = booted.port;
        let token = booted.token.clone();
        let pid = booted.pid();
        if let Ok(mut g) = host.lock() {
            *g = Some(booted);
        }
        eprintln!(
            "[dsh-shell] lifecycle: host-ready port={port} pid={pid} host_boot_ms={}",
            t_boot.elapsed().as_millis()
        );
        (port, token, false)
    };

    let t_auth = Instant::now();
    let cookie = match authenticate(port, &token) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[dsh-shell] net: auth FAILED: {e}");
            send(ui, waker, NetEvent::Session(Session::Failed { message: e.to_string() }));
            send(ui, waker, NetEvent::BootFailed(format!("auth: {e}")));
            if smoke {
                smoke_exit(host, capture, 3, "auth failed");
            }
            return None;
        }
    };
    eprintln!(
        "[dsh-shell] lifecycle: auth-ok auth_ms={} total_ms={}",
        t_auth.elapsed().as_millis(),
        t_boot.elapsed().as_millis()
    );
    let origin = dsh_wire::Origin::loopback(port);
    send(
        ui,
        waker,
        NetEvent::Session(Session::Ready { origin: origin.authority(), cookie: cookie.clone() }),
    );
    let web_url = format!("http://127.0.0.1:{port}/?token={token}");
    Some(BootSession { port, cookie, origin, web_url, host_attached })
}

pub fn run(
    ui: mpsc::Sender<NetEvent>,
    cmd_tx: mpsc::Sender<Cmd>,
    cmd: mpsc::Receiver<Cmd>,
    waker: rune::Waker,
    smoke: bool,
) {
    bind_net_thread();
    dsh_wire::mux::set_frame_wake(wake_net);
    // smoke 硬性超时：DSH_SHELL_SMOKE_TIMEOUT 秒（默认 120），从 net 启动计时，
    // 覆盖 boot 卡死、turn 永不结束、follow 流静默等一切「不出结果」形态。
    let smoke_deadline = smoke.then(|| {
        let secs = std::env::var("DSH_SHELL_SMOKE_TIMEOUT")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        eprintln!("[dsh-shell] smoke: hard timeout {secs}s");
        Instant::now() + Duration::from_secs(secs)
    });

    // smoke/follow 模式：把所有 mux item 帧原文落到临时文件，供事件形状分析与回放验证。
    // 提到 boot 前创建：smoke_exit 的任何早期路径（boot/auth 失败）都能 flush。
    let capture_enabled = smoke || std::env::var("DSH_SHELL_FOLLOW").is_ok();
    let mut capture = if capture_enabled {
        let path = std::env::temp_dir().join("dsh-shell-capture.jsonl");
        match std::fs::File::create(&path) {
            Ok(f) => {
                eprintln!("[dsh-shell] smoke: capturing frames to {}", path.display());
                Some(f)
            }
            Err(e) => {
                eprintln!("[dsh-shell] smoke: capture file failed: {e}");
                None
            }
        }
    } else {
        None
    };

    let t_boot = Instant::now();
    let host: SharedHost = Arc::new(Mutex::new(None));
    let Some(boot) = prepare_session(&ui, &waker, &cmd, &host, smoke, &mut capture, t_boot) else {
        return;
    };
    let mut port = boot.port;
    let mut cookie = boot.cookie;
    let host_attached = boot.host_attached;
    dsh_wire::install_dial(&boot.origin);
    // web GUI 表面 URL。远程 origin 用握手得到的 authority，桌面仍是 127.0.0.1。
    let web_url = boot.web_url;
    send(&ui, &waker, NetEvent::Booted { port, host: Arc::clone(&host), web_url });

    // 启动元数据 6 路并发拉取：与 Mux::connect 重叠执行，消除串行 RPC 瀑布延迟。
    {
        let cookie_bg = cookie.clone();
        let ui_bg = ui.clone();
        let waker_bg = waker.clone();
        std::thread::spawn(move || {
            let t_meta = Instant::now();
            std::thread::scope(|sc| {
                sc.spawn(|| match list_sessions(port, &cookie_bg) {
                    Ok(list) => {
                        eprintln!(
                            "[dsh-shell] lifecycle: sessions-listed count={} ms={}",
                            list.len(),
                            t_meta.elapsed().as_millis()
                        );
                        send(&ui_bg, &waker_bg, NetEvent::Sessions(list));
                    }
                    Err(e) => {
                        eprintln!("[dsh-shell] net: initial session/list FAILED: {e}");
                        send(&ui_bg, &waker_bg, NetEvent::Error(e));
                    }
                });
                sc.spawn(|| match query_catalog(port, &cookie_bg) {
                    Ok(c) => {
                        eprintln!("[dsh-shell] catalog: {} groups, default {:?}", c.groups.len(), c.default_spec);
                        send(&ui_bg, &waker_bg, NetEvent::ModelCatalog(c));
                    }
                    Err(e) => {
                        eprintln!("[dsh-shell] catalog: query FAILED: {e}");
                        send(&ui_bg, &waker_bg, NetEvent::ModelCatalogError(e));
                    }
                });
                sc.spawn(|| match query_account(port, &cookie_bg, "zh-CN") {
                    Ok((name, contact, balance, avatar_url)) => {
                        eprintln!("[dsh-shell] account: {name} balance ¥{balance}");
                        send(&ui_bg, &waker_bg, NetEvent::AccountProfile { name, contact, balance, avatar_url });
                    }
                    Err(e) => eprintln!("[dsh-shell] account: query FAILED: {e}"),
                });
                sc.spawn(|| {
                    if let Ok(st) = fetch_account_state(port, &cookie_bg, "zh-CN") {
                        send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(Ok(st)));
                    }
                });
                sc.spawn(|| match fetch_permission_catalog(port, &cookie_bg) {
                    Ok(cat) => send(&ui_bg, &waker_bg, NetEvent::PermissionCatalog(cat)),
                    Err(e) => eprintln!("[dsh-shell] permissionPresets/catalog FAILED: {e}"),
                });
                sc.spawn(|| {
                    let apps = fetch_open_in_apps(port, &cookie_bg);
                    if !apps.is_empty() {
                        send(&ui_bg, &waker_bg, NetEvent::OpenInApps(apps));
                    }
                });
            });
            eprintln!("[dsh-shell] lifecycle: startup-metadata-done ms={}", t_meta.elapsed().as_millis());
        });
    }

    let t_mux = Instant::now();
    let mut mux_conn = match Mux::connect(port, &cookie) {
        Ok(mux) => {
            let events_sid = mux.open_stream("$events", dsh_wire::mux::events_payload());
            let workspace_sid = mux.open_stream("workspace/follow", json!({"args":{}}));
            eprintln!(
                "[dsh-shell] lifecycle: mux-ready $events={events_sid} workspace={workspace_sid} mux_ms={} total_ms={}",
                t_mux.elapsed().as_millis(),
                t_boot.elapsed().as_millis()
            );
            send(&ui, &waker, NetEvent::MuxReady);
            MuxConn::Live(Live {
                mux,
                events_sid,
                workspace_sid,
                follow_sid: None,
                jobs_sid: None,
                job_follow_sid: None,
                file_watch_sids: std::collections::HashMap::new(),
                terminal_attach_streams: std::collections::HashMap::new(),
                terminal_attach_seq: std::collections::HashMap::new(),
                terminal_max_input_bytes: std::collections::HashMap::new(),
                terminal_retain_sids: std::collections::HashMap::new(),
                subagent_follow_sids: std::collections::HashMap::new(),
            })
        }
        Err(e) => {
            eprintln!("[dsh-shell] net: mux connect FAILED: {e}");
            send(&ui, &waker, NetEvent::Error(format!("mux: {e}")));
            if smoke {
                smoke_exit(&host, &mut capture, 3, "mux connect failed");
            }
            if cfg!(target_os = "android") {
                // 认证已经成功，HTTP 仍可用。实时通道失败留在会话里，换主机从设置走。
                MuxConn::Dead { attempt: 1, next_attempt: Instant::now() + Duration::from_secs(30) }
            } else {
                return;
            }
        }
    };
    let _ = host_attached;

    // 期望状态：要 follow 的会话。跨连接存活——mux 死亡时流句柄作废，重连后按期望重开。
    let mut follow_session: Option<String> = None;
    let mut follow_parent: Option<String> = None;
    // $events ready 帧的 clientId——waterfall 应答的必填键。按连接有效：重连后清空等新 ready。
    let mut client_id = String::new();
    let mut rpc_loc = "zh-CN".to_string();
    let mut force_respawn = false;
    let mut last_meter_target: Option<(String, String, Instant)> = None;
    // smoke 的 turn/end 扫描只在「我们的 prompt 已被接受」后激活——follow-mode 与
    // smoke 同时设定时，历史会话快照里的旧 turn/end 不能误判成本次结果。
    let mut smoke_scan = false;
    // DSH_SHELL_SMOKE_CANCEL=<ms>：prompt accepted 后 ms 毫秒发 session/cancel——
    // 端到端验证中断链路。期望终局：turn/end reason kind=aborted（此时 exit 0
    // 语义反转：aborted 正是本测试的成功判据）；completed 反而说明 cancel 没赶上。
    let smoke_cancel_ms: Option<u64> = smoke.then(|| std::env::var("DSH_SHELL_SMOKE_CANCEL").ok().and_then(|v| v.parse().ok())).flatten();
    let mut smoke_cancel_at: Option<Instant> = None;
    let mut smoke_cancelled = false;
    // smoke 反馈探针的目标键：帧流里捕获的最近 assistant message id
    //（DSH_SHELL_SMOKE_FEEDBACK=1 时 turn/end 后对此 id 发 messageFeedback/put）。
    let mut smoke_msg_id: Option<String> = None;
    // DSH_SHELL_SMOKE_QUEUE=<ms>：prompt accepted 后 ms 毫秒再发第二条 prompt——
    // 生成中入队，端到端验证 agent/inbox/spliced 帧形状与队列折叠（capture 实证）。
    let smoke_queue_ms: Option<u64> = smoke.then(|| std::env::var("DSH_SHELL_SMOKE_QUEUE").ok().and_then(|v| v.parse().ok())).flatten();
    let mut smoke_queue_at: Option<Instant> = None;
    // DSH_SHELL_SMOKE_COMMAND=<line>：prompt accepted 后 6s（turn 中段、agent 已初始化）
    // 执行斜杠命令——command/run+done 帧在 turn 期内到达，capture 自然收录。
    // （建会话立即 execute 返回 undefined：view(agent) 初始化前为空——实证。）
    let smoke_command_line: Option<String> = smoke.then(|| std::env::var("DSH_SHELL_SMOKE_COMMAND").ok()).flatten().filter(|v| !v.is_empty() && v != "0");
    let mut smoke_command_at: Option<Instant> = None;
    // 测试钩子 DSH_SHELL_MUX_KILL_AFTER=<ms>：boot 后计时，到点强制走一次 mux 死亡
    // 转移（drop 连接→真实 socket 关闭，服务端看到真断连），验证重连+重同步链路。
    let mut mux_kill_at = std::env::var("DSH_SHELL_MUX_KILL_AFTER")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(|ms| {
            eprintln!("[dsh-shell] TEST-HOOK: mux kill scheduled in {ms}ms");
            Instant::now() + Duration::from_millis(ms)
        });

    // smoke 的可选覆盖：prompt 文本、模型选择（provider/model）。
    let smoke_prompt = std::env::var("DSH_SHELL_SMOKE_PROMPT").unwrap_or_else(|_| {
        "Read the file Cargo.toml in the current workspace root and reply with just the workspace member list, one line.".to_string()
    });
    // DSH_SHELL_SMOKE_MODEL 优先，回落 DSH_SHELL_MODEL（provider/model）。
    let smoke_model = std::env::var("DSH_SHELL_SMOKE_MODEL").ok().or_else(|| std::env::var("DSH_SHELL_MODEL").ok());

    // DSH_SHELL_FOLLOW=<session-id>：直接 follow 一个既有会话（不建不发），
    // 用真实历史验证 snapshot 折叠与渲染，无需可用模型。
    if let Ok(follow_id) = std::env::var("DSH_SHELL_FOLLOW") {
        if !follow_id.is_empty() {
            if let MuxConn::Live(live) = &mut mux_conn {
                open_follow(live, &follow_id, None);
            }
            follow_session = Some(follow_id.clone());
            eprintln!("[dsh-shell] follow-mode: following {follow_id}");
            send(&ui, &waker, NetEvent::SessionCreated(follow_id));
        }
    } else if smoke {
        // smoke：自动建会话 + 一条罐头 prompt，验证流式链路。
        // DSH_SHELL_SMOKE_CWD：传 cwd 建会话——验证 wire 形状后由 emit added
        // 回流的 summary.cwd 与标题栏显示闭环。
        let smoke_cwd = std::env::var("DSH_SHELL_SMOKE_CWD").ok().filter(|v| !v.is_empty() && v != "0");
        match create_session(port, &cookie, smoke_cwd.as_deref()) {
            Ok(id) => {
                eprintln!("[dsh-shell] smoke: session created {id} cwd={smoke_cwd:?}");
                if let MuxConn::Live(live) = &mut mux_conn {
                    open_follow(live, &id, None);
                }
                follow_session = Some(id.clone());
                eprintln!("[dsh-shell] smoke: following {id}");
                send(&ui, &waker, NetEvent::SessionCreated(id.clone()));
                // 可选：先切模型（实证模型 stepfun/step-5-preview）。
                if let Some(spec) = smoke_model.as_deref()
                    && let Some((provider, model)) = spec.split_once('/')
                {
                    match select_model(port, &cookie, &id, provider, model, None) {
                        Ok(()) => eprintln!("[dsh-shell] smoke: model selected {spec}"),
                        Err(e) => eprintln!("[dsh-shell] smoke: selectModel FAILED: {e}"),
                    }
                }
                // 命令目录诊断：commands/list 是斜杠路由权威判定源——注册随 profile 变。
                if std::env::var("DSH_SHELL_SMOKE_CMDLIST").is_ok_and(|v| v != "0") {
                    match list_commands(port, &cookie, &id) {
                        Ok(cmds) => {
                            let names = cmds.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(",");
                            eprintln!("[dsh-shell] smoke: commands catalog ({}): {names}", cmds.len());
                        }
                        Err(e) => eprintln!("[dsh-shell] smoke: commands/list FAILED: {e}"),
                    }
                }
                // DSH_SHELL_SMOKE_FILES=<query>：fileReferences/list envelope 探针——
                // 实证 agentId=sessionId 假设与候选形状，UI 动工前的 wire 校准。
                if let Ok(q) = std::env::var("DSH_SHELL_SMOKE_FILES") {
                    match list_file_references(port, &cookie, &id, &q) {
                        Ok(v) => eprintln!("[dsh-shell] smoke: fileReferences/list({q:?}) => {}", preview(&v, 400)),
                        Err(e) => eprintln!("[dsh-shell] smoke: fileReferences/list FAILED: {e}"),
                    }
                }
                // DSH_SHELL_SMOKE_COMMAND 已移至 turn 完结后执行（agent 就绪语义：
                // 建会话立即 execute 返回 undefined——view(agent) 在初始化前为空）。
                // DSH_SHELL_SMOKE_IMAGE=1：附带 1×1 PNG 验证 wire 图片块准入
                //（host attachment admission 真实校验 mediaType/尺寸——失败 prompt 直接被拒）。
                // DSH_SHELL_SMOKE_FILE=<path>：读文件走 receipt 上传链验证（wire 端到端）。
                let smoke_files: Vec<(String, String)> = std::env::var("DSH_SHELL_SMOKE_FILE")
                    .ok()
                    .and_then(|p| {
                        std::fs::read(&p).ok().map(|bytes| {
                            let name = std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file.bin".into());
                            // base64 编码——net 层与 UI 同用一个 encoder（main 侧函数不可达——就地实现）。
                            const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
                            let mut out = String::with_capacity(bytes.len() / 3 * 4 + 4);
                            for chunk in bytes.chunks(3) {
                                let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
                                let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
                                out.push(T[(n >> 18) as usize & 63] as char);
                                out.push(T[(n >> 12) as usize & 63] as char);
                                out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
                                out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
                            }
                            vec![(name, out)]
                        })
                    })
                    .unwrap_or_default();
                let smoke_images: Vec<(String, String, String)> = if std::env::var("DSH_SHELL_SMOKE_IMAGE").is_ok_and(|v| v != "0") {
                    // 公认有效的 1×1 透明 PNG。
                    vec![(
                        "image/png".to_string(),
                        "smoke.png".to_string(),
                        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==".to_string(),
                    )]
                } else {
                    Vec::new()
                };
                match send_prompt(port, &cookie, &id, &smoke_prompt, &smoke_images, &smoke_files, &[], "queue") {
                    Ok(v) => {
                        eprintln!("[dsh-shell] smoke: prompt accepted: {}", preview(&v, 200));
                        smoke_scan = true;
                        if let Some(ms) = smoke_cancel_ms {
                            smoke_cancel_at = Some(Instant::now() + Duration::from_millis(ms));
                            eprintln!("[dsh-shell] smoke: cancel scheduled in {ms}ms");
                        }
                        if let Some(ms) = smoke_queue_ms {
                            smoke_queue_at = Some(Instant::now() + Duration::from_millis(ms));
                            eprintln!("[dsh-shell] smoke: queue-inject scheduled in {ms}ms");
                        }
                        if smoke_command_line.is_some() {
                            smoke_command_at = Some(Instant::now() + Duration::from_secs(6));
                            eprintln!("[dsh-shell] smoke: command scheduled in 6s");
                        }
                    }
                    Err(e) => {
                        eprintln!("[dsh-shell] smoke: prompt FAILED: {e}");
                        smoke_exit(&host, &mut capture, 3, "prompt rejected");
                    }
                }
            }
            Err(e) => {
                eprintln!("[dsh-shell] smoke: create FAILED: {e}");
                smoke_exit(&host, &mut capture, 3, "session/create failed");
            }
        }
    }

    // workspace 注册表镜像（baseline 全集 + upsert/remove/order 增量维护）——
    // 必须跨主循环持久保留，任何变化即全集上行（Pinned/Archived 同范式：消费端零 diff 逻辑）。
    let mut ws_items: Vec<WorkspaceInfo> = Vec::new();
    let account_signin_gen = Arc::new(AtomicU64::new(0));
    let meter_login_gen = Arc::new(AtomicU64::new(0));

    loop {
        // smoke 硬超时：每圈检查（recv 100ms / dead 50ms 节拍保证粒度足够）。
        if let Some(deadline) = smoke_deadline
            && Instant::now() >= deadline
        {
            smoke_exit(&host, &mut capture, 2, "hard timeout — turn 未在时限内结束");
        }

        if let Some((ref mp, ref mm, ref mut last_at)) = last_meter_target
            && last_at.elapsed() >= Duration::from_secs(180)
        {
            *last_at = Instant::now();
            let mp_bg = mp.clone();
            let mm_bg = mm.clone();
            let cookie_bg = cookie.clone();
            let ui_bg = ui.clone();
            let waker_bg = waker.clone();
            dispatch_bg(move || {
                let q = fetch_meter_quota(port, &cookie_bg, &mp_bg, &mm_bg, false);
                send(&ui_bg, &waker_bg, NetEvent::MeterQuota(q));
            });
        }

        // smoke cancel 到期：发出中断（幂等——turn 若恰好先完结，idle cancel 也无害，
        // host 对 idle 同样 accepted，wire-facts 实证）。
        if let Some(at) = smoke_cancel_at
            && Instant::now() >= at
        {
            smoke_cancel_at = None;
            smoke_cancelled = true;
            let sess = follow_session.clone().unwrap_or_default();
            eprintln!("[dsh-shell] smoke: cancel firing for {sess}");
            match cancel_session(port, &cookie, &sess) {
                Ok(()) => eprintln!("[dsh-shell] smoke: cancel accepted"),
                Err(e) => smoke_exit(&host, &mut capture, 1, &format!("cancel RPC 失败: {e}")),
            }
        }

        // smoke queue-inject 到期：生成中发第二条 prompt（独特词便于 capture 检索）——
        // 它不会立即执行，而是入队等当前 turn 完结，splice 帧即证据。
        if let Some(at) = smoke_queue_at
            && Instant::now() >= at
        {
            smoke_queue_at = None;
            let sess = follow_session.clone().unwrap_or_default();
            eprintln!("[dsh-shell] smoke: queue-inject firing for {sess}");
            match send_prompt(port, &cookie, &sess, "quokkaqueued 排队验证：回复收到即可", &[], &[], &[], "queue") {
                Ok(_) => eprintln!("[dsh-shell] smoke: queue-inject accepted"),
                Err(e) => eprintln!("[dsh-shell] smoke: queue-inject FAILED: {e}"),
            }
        }

        // smoke command 到期：turn 中段执行斜杠命令。
        if let Some(at) = smoke_command_at
            && Instant::now() >= at
        {
            smoke_command_at = None;
            let sess = follow_session.clone().unwrap_or_default();
            if let Some(line) = smoke_command_line.clone() {
                eprintln!("[dsh-shell] smoke: command firing {line:?}");
                match execute_command(port, &cookie, &sess, &line) {
                    Ok(CommandOutcome::Matched { text, error }) => {
                        eprintln!("[dsh-shell] smoke: command matched error={error} text={}", text.as_deref().unwrap_or("(none)"));
                    }
                    Ok(CommandOutcome::NoMatch) => eprintln!("[dsh-shell] smoke: command NO MATCH"),
                    Err(e) => eprintln!("[dsh-shell] smoke: command RPC FAILED: {e}"),
                }
            }
        }

        // ── 重连尝试：到期才试。loopback 连接失败即时返回（connection refused），
        // 不会阻塞命令处理；成功后按期望状态重开流——$events 先开（clientId 等
        // 新 ready 帧），follow 重开的 opening snapshot 驱动 UI 权威重同步。
        if let MuxConn::Dead { attempt, next_attempt } = mux_conn
            && Instant::now() >= next_attempt
        {
            // host 死亡检测（每次重连尝试前）：host 死了重连 mux 无意义——先重生。
            // 重生链路：reap 尸体 → 重 spawn（新 port/token）→ 重认证 → 更新
            // port/cookie ——之后 mux 重连走同一条路径，会话数据由 host 落盘保住。
            let host_dead = host.lock().ok().map(|mut g| g.as_mut().is_some_and(|h| !h.is_alive())).unwrap_or(false);
            if (host_dead || force_respawn) && !cfg!(target_os = "android") {
                force_respawn = false;
                eprintln!("[dsh-shell] host: respawning (dead={host_dead})");
                if let Ok(mut g) = host.lock()
                    && let Some(h) = g.as_mut()
                {
                    let code = h.exit_status().ok().flatten().and_then(|s| s.code());
                    let tail = h.stderr_tail(30);
                    if tail.trim().is_empty() {
                        eprintln!("[dsh-shell] host: exited code={code:?} (stderr empty)");
                    } else {
                        eprintln!("[dsh-shell] host: exited code={code:?}\n{tail}");
                    }
                }
                send(&ui, &waker, NetEvent::HostRestarting);
                kill_shared_host(&host); // reap 尸体（幂等原语）
                match spawn_host() {
                    Ok(new_host) => {
                        let new_port = new_host.port;
                        let new_token = new_host.token.clone();
                        let pid = new_host.pid();
                        if let Ok(mut g) = host.lock() {
                            *g = Some(new_host);
                        }
                        eprintln!("[dsh-shell] host: respawned pid={pid} port={new_port}");
                        match authenticate(new_port, &new_token) {
                            Ok(c) => {
                                port = new_port;
                                cookie = c;
                                eprintln!("[dsh-shell] lifecycle: re-auth-ok port={port}");
                                let web_url = format!("http://127.0.0.1:{port}/?token={new_token}");
                                send(&ui, &waker, NetEvent::HostRestarted { port, web_url });
                            }
                            Err(e) => {
                                // 重认证失败：杀掉刚重生的 host——下圈重检会重新走完整
                                // 重生路径（而不是卡在「host 活着但没认证」的半态）。
                                eprintln!("[dsh-shell] host: re-auth FAILED: {e}");
                                kill_shared_host(&host);
                                let attempt = attempt + 1;
                                mux_conn = MuxConn::Dead { attempt, next_attempt: Instant::now() + backoff(attempt) };
                                continue;
                            }
                        }
                    }
                    Err(e) => {
                        // 重生失败按重连失败处理：退避后重试（spawn 自身有 boot_timeout
                        // 下限节拍，不会热转）。永久性失败（node/bin 缺失）会无限重试——
                        // UI 持续降级态 + 日志，比静默退出诚实。
                        eprintln!("[dsh-shell] host: respawn FAILED: {e}");
                        send(&ui, &waker, NetEvent::Error(format!("host 重启失败: {e}")));
                        let attempt = attempt + 1;
                        mux_conn = MuxConn::Dead { attempt, next_attempt: Instant::now() + backoff(attempt) };
                        continue;
                    }
                }
            }
            match Mux::connect(port, &cookie) {
                Ok(mux) => {
                    eprintln!("[dsh-shell] reconnect: mux reconnected (after {attempt} failed attempts)");
                    let events_sid = mux.open_stream("$events", dsh_wire::mux::events_payload());
                    let workspace_sid = mux.open_stream("workspace/follow", json!({"args":{}}));
                    let mut live = Live {
                        mux,
                        events_sid,
                        workspace_sid,
                        follow_sid: None,
                        jobs_sid: None,
                        job_follow_sid: None,
                        file_watch_sids: std::collections::HashMap::new(),
                        terminal_attach_streams: std::collections::HashMap::new(),
                        terminal_attach_seq: std::collections::HashMap::new(),
                        terminal_max_input_bytes: std::collections::HashMap::new(),
                        terminal_retain_sids: std::collections::HashMap::new(),
                        subagent_follow_sids: std::collections::HashMap::new(),
                    };
                    if let Some(sess) = follow_session.clone() {
                        open_follow(&mut live, &sess, follow_parent.as_deref());
                        eprintln!("[dsh-shell] reconnect: re-following {sess}（snapshot 权威重同步）");
                    }
                    mux_conn = MuxConn::Live(live);
                    client_id.clear();
                    send(&ui, &waker, NetEvent::MuxReady);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || match query_catalog(port, &cookie_bg) {
                        Ok(c) => send(&ui_bg, &waker_bg, NetEvent::ModelCatalog(c)),
                        Err(e) => {
                            eprintln!("[dsh-shell] catalog: requery FAILED: {e}");
                            send(&ui_bg, &waker_bg, NetEvent::ModelCatalogError(e));
                        }
                    });
                }
                Err(e) => {
                    let attempt = attempt + 1;
                    eprintln!("[dsh-shell] reconnect: attempt {attempt} failed: {e}");
                    mux_conn = MuxConn::Dead { attempt, next_attempt: Instant::now() + backoff(attempt) };
                }
            }
        }

        // 命令全部是非阻塞排空；RPC 走 HTTP 不走 mux——Dead 期间照常可用
        // （host 活着时 prompt/page 等 unary 调用不受 mux 死亡影响；
        // 重同步后快照自然包含断连期间的全部进展）。
        while let Ok(c) = cmd.try_recv() {
            match c {
                Cmd::RefreshSessions => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || match list_sessions(port, &cookie_bg) {
                        Ok(list) => {
                            eprintln!("[dsh-shell] lifecycle: sessions-listed count={}", list.len());
                            send(&ui_bg, &waker_bg, NetEvent::Sessions(list));
                        }
                        Err(e) => send(&ui_bg, &waker_bg, NetEvent::Error(e)),
                    });
                }
                Cmd::CreateSession { cwd } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let cmd_bg = cmd_tx.clone();
                    dispatch_ui(move || match create_session(port, &cookie_bg, if cwd.trim().is_empty() { None } else { Some(cwd.as_str()) }) {
                        Ok(id) => {
                            // DSH_SHELL_MODEL=provider/model：新会话创建后切模型（实证流程用
                            // stepfun/step-5-preview；不设则沿用 host/profile 默认）。
                            if let Ok(spec) = std::env::var("DSH_SHELL_MODEL")
                                && let Some((provider, model)) = spec.split_once('/')
                                && !provider.is_empty() && !model.is_empty()
                            {
                                match select_model(port, &cookie_bg, &id, provider, model, None) {
                                    Ok(()) => eprintln!("[dsh-shell] net: model selected {spec} on {id}"),
                                    Err(e) => eprintln!("[dsh-shell] net: selectModel FAILED: {e}"),
                                }
                            }
                            send_cmd(&cmd_bg, Cmd::Follow { id: id.clone(), parent_id: None });
                            send(&ui_bg, &waker_bg, NetEvent::SessionCreated(id));
                        }
                        Err(e) => send(&ui_bg, &waker_bg, NetEvent::CreateSessionFailed(e)),
                    });
                }
                Cmd::Follow { id, parent_id } => {
                    if follow_session.as_deref() != Some(id.as_str()) {
                        if let MuxConn::Live(live) = &mut mux_conn {
                            open_follow(live, &id, parent_id.as_deref());
                        }
                        // Dead 期间只记期望：重连成功后按期望重开（快照重同步）。
                        follow_session = Some(id);
                        follow_parent = parent_id;
                    }
                }
                Cmd::FollowJob { session_id, job_id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        if let Some(old) = live.job_follow_sid.take() {
                            live.mux.cancel_stream(&old);
                        }
                        live.job_follow_sid = Some(live.mux.open_stream(
                            "job/follow",
                            json!({"args": {"request": {"sessionId": session_id, "jobId": job_id}}}),
                        ));
                    }
                    continue;
                }
                Cmd::UnfollowJob => {
                    if let MuxConn::Live(live) = &mut mux_conn
                        && let Some(old) = live.job_follow_sid.take()
                    {
                        live.mux.cancel_stream(&old);
                    }
                    continue;
                }
                Cmd::FileRefs { session_id, query } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = list_file_references(port, &cookie_bg, &session_id, &query);
                        let results = match &result {
                            Ok(v) => v
                                .as_array()
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|c| {
                                            Some((
                                                c.get("path").and_then(Value::as_str)?.to_string(),
                                                c.get("kind").and_then(Value::as_str) == Some("directory"),
                                            ))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                            Err(e) => {
                                eprintln!("[dsh-shell] fileReferences/list FAILED: {e}");
                                Vec::new()
                            }
                        };
                        eprintln!("[dsh-shell] fileReferences/list results={} err={}", results.len(), result.is_err());
                        send(&ui_bg, &waker_bg, NetEvent::FileRefs { query, results });
                    });
                    continue;
                }
                Cmd::KillJob { session_id, job_id } => {
                    let cookie_bg = cookie.clone();
                    dispatch_ui(move || match kill_job(port, &cookie_bg, &session_id, &job_id) {
                        Ok(v) => eprintln!("[dsh-shell] job/kill {job_id}: {}", preview(&v, 120)),
                        Err(e) => eprintln!("[dsh-shell] job/kill {job_id} FAILED: {e}"),
                    });
                }
                Cmd::Prompt { session_id, text, images, files, file_receipts, mode } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = send_prompt(port, &cookie_bg, &session_id, &text, &images, &files, &file_receipts, &mode);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] net: prompt error: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::PromptResult { session_id, result });
                    });
                }
                Cmd::InitializeDefaultWorkspace => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || match initialize_default_workspace(port, &cookie_bg) {
                        Ok(workspace) => send(&ui_bg, &waker_bg, NetEvent::DefaultWorkspaceInitialized { workspace, error: None }),
                        Err(e) => send(&ui_bg, &waker_bg, NetEvent::DefaultWorkspaceInitialized { workspace: None, error: Some(e) }),
                    });
                }
                Cmd::FetchOpenInApps => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let apps = fetch_open_in_apps(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::OpenInApps(apps));
                    });
                }
                Cmd::OpenInApp { app_id, path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = open_in_app(port, &cookie_bg, &app_id, &path);
                        send(&ui_bg, &waker_bg, NetEvent::OpenInAppResult { app_id, result });
                    });
                }
                Cmd::FetchPathApps { path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let apps = fetch_workspace_path_apps(port, &cookie_bg, &path);
                        send(&ui_bg, &waker_bg, NetEvent::PathAppsLoaded { path, apps });
                    });
                }
                Cmd::OpenWorkspacePath { path, application, reveal } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = open_workspace_path(
                            port,
                            &cookie_bg,
                            &path,
                            application.as_deref(),
                            reveal,
                        );
                        send(&ui_bg, &waker_bg, NetEvent::OpenWorkspacePathResult { result });
                    });
                }
                Cmd::UploadFileBinary { session_id, local_id, name, bytes } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = upload_file_binary(port, &cookie_bg, &session_id, &name, &bytes);
                        send(&ui_bg, &waker_bg, NetEvent::FileUploadDone { session_id, local_id, result });
                    });
                }
                Cmd::SessionRefCandidates { session_id, query } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let candidates = list_session_refs(port, &cookie_bg, &session_id, &query);
                        send(&ui_bg, &waker_bg, NetEvent::SessionRefCandidates { query, candidates });
                    });
                }
                Cmd::SteerQueued { session_id, item_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = steer_queued(port, &cookie_bg, &session_id, &item_id);
                        send(&ui_bg, &waker_bg, NetEvent::QueueUpdated { session_id, result });
                    });
                }
                Cmd::GoalAction { session_id, kind } => {
                    if matches!(kind, GoalActionKind::Get) {
                        let cookie_bg = cookie.clone();
                        let ui_bg = ui.clone();
                        let waker_bg = waker.clone();
                        dispatch_bg(move || {
                            match run_goal_action(port, &cookie_bg, &session_id, &kind) {
                                Ok(Some(active)) => send(&ui_bg, &waker_bg, NetEvent::GoalActivation { session_id, active }),
                                Ok(None) => send(&ui_bg, &waker_bg, NetEvent::GoalActionResult { session_id, result: Ok(()) }),
                                Err(e) => {
                                    if let Some(ev) = classify_goal_error(&session_id, true, e) {
                                        send(&ui_bg, &waker_bg, ev);
                                    }
                                }
                            }
                        });
                    } else {
                        let cookie_bg = cookie.clone();
                        let ui_bg = ui.clone();
                        let waker_bg = waker.clone();
                        dispatch_ui(move || match run_goal_action(port, &cookie_bg, &session_id, &kind) {
                            Ok(Some(active)) => send(&ui_bg, &waker_bg, NetEvent::GoalActivation { session_id, active }),
                            Ok(None) => send(&ui_bg, &waker_bg, NetEvent::GoalActionResult { session_id, result: Ok(()) }),
                            Err(e) => {
                                if let Some(ev) = classify_goal_error(&session_id, false, e) {
                                    send(&ui_bg, &waker_bg, ev);
                                }
                            }
                        });
                    }
                }
                Cmd::SessionFeedback { session_id, category, text } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = record_session_feedback(port, &cookie_bg, &session_id, category.as_deref(), text.as_deref());
                        send(&ui_bg, &waker_bg, NetEvent::SessionFeedbackResult { result });
                    });
                }
                Cmd::ExportSession { session_id, dest_path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = export_session_zip(port, &cookie_bg, &session_id, &dest_path);
                        send(&ui_bg, &waker_bg, NetEvent::SessionExportResult { result });
                    });
                }
                Cmd::FetchChangesSummary { session_id, seq } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = fetch_changes_summary(port, &cookie_bg, &session_id, seq);
                        send(&ui_bg, &waker_bg, NetEvent::ChangesSummaryLoaded { session_id, seq, result });
                    });
                }
                Cmd::FetchChangesDiff { session_id, seq, index } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = fetch_changes_diff(port, &cookie_bg, &session_id, seq, index);
                        send(&ui_bg, &waker_bg, NetEvent::ChangesDiffLoaded { session_id, seq, index, result });
                    });
                }
                Cmd::OpenChangedFile { session_id, seq, index } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        if let Err(e) = open_changed_file(port, &cookie_bg, &session_id, seq, index) {
                            send(&ui_bg, &waker_bg, NetEvent::Error(e));
                        }
                    });
                }
                Cmd::WorkspaceFilesList { session_id, path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = workspace_files_list(port, &cookie_bg, &session_id, &path);
                        send(&ui_bg, &waker_bg, NetEvent::WorkspaceFilesListed { session_id, path, result });
                    });
                }
                Cmd::WorkspaceFilesRead { session_id, path, offset, limit, append } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = workspace_files_read(port, &cookie_bg, &session_id, &path, offset, limit);
                        send(&ui_bg, &waker_bg, NetEvent::WorkspaceFilesRead { session_id, path, append, result });
                    });
                }
                Cmd::WorkspaceFilesReadBytes { session_id, path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = workspace_files_read_bytes(port, &cookie_bg, &session_id, &path);
                        send(&ui_bg, &waker_bg, NetEvent::WorkspaceFilesBytesRead { session_id, path, result });
                    });
                }
                Cmd::OfficeRender { session_id, path } => {
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let cookie_bg = cookie.clone();
                    std::thread::spawn(move || {
                        let result = office_kit_render(port, &cookie_bg, &session_id, &path);
                        send(&ui_bg, &waker_bg, NetEvent::OfficeRendered { session_id, path, result });
                    });
                }
                Cmd::FetchRemoteImage { url } => {
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let result = fetch_remote_image(&url);
                        send(&ui_bg, &waker_bg, NetEvent::RemoteImageLoaded { url, result });
                    });
                }
                Cmd::WorkspaceFilesStat { session_id, path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = workspace_files_stat(port, &cookie_bg, &session_id, &path);
                        send(&ui_bg, &waker_bg, NetEvent::WorkspaceFilesStated { session_id, path, result });
                    });
                }
                Cmd::WorkspaceFilesWatch { session_id, path } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.file_watch_sids.retain(|sid, (wsid, watched)| {
                            if wsid == &session_id && watched == &path {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                        let sid = live.mux.open_stream(
                            "workspaceFiles/changes",
                            json!({"args": {"workspaceFileScopeId": session_id, "path": path}}),
                        );
                        live.file_watch_sids.insert(sid, (session_id, path));
                    }
                }
                Cmd::WorkspaceFilesUnwatch { session_id, path } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.file_watch_sids.retain(|sid, (wsid, watched)| {
                            if wsid == &session_id && watched == &path {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
                Cmd::TerminalLoadEnv { session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let (env, shells, terminals) = terminal_load_env(port, &cookie_bg, &session_id);
                        send(&ui_bg, &waker_bg, NetEvent::TerminalEnvLoaded { session_id, env, shells, terminals });
                    });
                }
                Cmd::TerminalCreate { session_id, id, cols, rows, shell_path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = terminal_create(port, &cookie_bg, &session_id, &id, cols, rows, shell_path.as_deref());
                        send(&ui_bg, &waker_bg, NetEvent::TerminalCreated { session_id, id, result });
                    });
                }
                Cmd::TerminalAttach { session_id, id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.terminal_attach_streams.retain(|sid, tid| {
                            if tid == &id {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                        live.terminal_attach_seq.remove(&id);
                        let attach_sid = live.mux.open_stream(
                            "terminal/attach",
                            terminal_attach_payload(&session_id, &id),
                        );
                        live.terminal_attach_streams.insert(attach_sid, id.clone());
                        live.terminal_attach_seq.insert(id.clone(), 1);
                        if !live.terminal_retain_sids.contains_key(&id) {
                            let retain_sid = live.mux.open_stream(
                                "terminal/retain",
                                json!({"args": {"sessionId": session_id, "id": id}}),
                            );
                            live.terminal_retain_sids.insert(id, retain_sid);
                        }
                    }
                }
                Cmd::TerminalDetach { id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.terminal_attach_streams.retain(|sid, tid| {
                            if tid == &id {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                        live.terminal_attach_seq.remove(&id);
                    }
                }
                Cmd::TerminalWrite { session_id, id, data } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        let stream_id = live
                            .terminal_attach_streams
                            .iter()
                            .find_map(|(sid, tid)| (tid == &id).then(|| sid.clone()));
                        if let Some(sid) = stream_id {
                            let max_chunk = live
                                .terminal_max_input_bytes
                                .get(&session_id)
                                .copied()
                                .unwrap_or(4096)
                                .saturating_sub(256)
                                .max(512);
                            let seq_entry = live.terminal_attach_seq.entry(id.clone()).or_insert(1);
                            for chunk in terminal_write_chunks(&data, max_chunk) {
                                live.mux.send_item(&sid, terminal_write_item(*seq_entry, chunk));
                                *seq_entry += 1;
                            }
                        } else {
                            send(
                                &ui,
                                &waker,
                                NetEvent::TerminalWriteError {
                                    id,
                                    error: "terminal attach stream inactive".to_string(),
                                },
                            );
                        }
                    }
                }
                Cmd::TerminalResize { session_id: _, id, cols, rows } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        let stream_id = live
                            .terminal_attach_streams
                            .iter()
                            .find_map(|(sid, tid)| (tid == &id).then(|| sid.clone()));
                        if let Some(sid) = stream_id {
                            let seq_entry = live.terminal_attach_seq.entry(id.clone()).or_insert(1);
                            live.mux.send_item(&sid, terminal_resize_item(*seq_entry, cols, rows));
                            *seq_entry += 1;
                        }
                    }
                }
                Cmd::TerminalRename { session_id, id, title } => {
                    let cookie_bg = cookie.clone();
                    dispatch_ui(move || {
                        if let Err(e) = rpc(
                            port,
                            &cookie_bg,
                            "terminal/rename",
                            json!({"args": {"agentId": session_id, "id": id, "title": title}}),
                        ) {
                            eprintln!("[dsh-shell] terminal/rename FAILED: {e}");
                        }
                    });
                }
                Cmd::TerminalClose { session_id, id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.terminal_attach_streams.retain(|sid, tid| {
                            if tid == &id {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                        live.terminal_attach_seq.remove(&id);
                        if let Some(rsid) = live.terminal_retain_sids.remove(&id) {
                            live.mux.cancel_stream(&rsid);
                        }
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = rpc(port, &cookie_bg, "terminal/close", json!({"args": {"agentId": session_id, "id": id}}))
                            .map(|_| ())
                            .map_err(|e| format!("terminal/close: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::TerminalClosed { id, result });
                    });
                }
                Cmd::FetchSubagentSnapshot { session_id, parent_id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.subagent_follow_sids.retain(|sid, child| {
                            if child == &session_id {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                        let sid = live.mux.open_stream(
                            "session/follow",
                            follow_request_payload(&session_id, Some(&parent_id)),
                        );
                        live.subagent_follow_sids.insert(sid, session_id);
                    }
                }
                Cmd::CloseSubagentStream { subagent_id } => {
                    if let MuxConn::Live(live) = &mut mux_conn {
                        live.subagent_follow_sids.retain(|sid, child| {
                            if child == &subagent_id {
                                live.mux.cancel_stream(sid);
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
                Cmd::SubagentPrompt { parent_session_id, child_session_id, text, delivery } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let req_id = uuid::Uuid::new_v4().to_string();
                        let payload = json!({"args": {"request": {
                            "requestId": req_id,
                            "parentSessionId": parent_session_id,
                            "childSessionId": child_session_id,
                            "mode": "continuable",
                            "delivery": delivery,
                            "content": [{"type": "text", "text": text}],
                        }}});
                        let result = rpc(port, &cookie_bg, "subagents/prompt", payload)
                            .map(|_| ())
                            .map_err(|e| format!("subagents/prompt: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::SubagentActionResult { child_id: child_session_id, result });
                    });
                }
                Cmd::SubagentInterrupt { parent_session_id, child_session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let payload = json!({"args": {
                            "childSessionId": child_session_id,
                            "parentSessionId": parent_session_id,
                            "mode": "continuable",
                        }});
                        let result = rpc(port, &cookie_bg, "subagents/interruptByParent", payload)
                            .map(|_| ())
                            .map_err(|e| format!("subagents/interruptByParent: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::SubagentActionResult { child_id: child_session_id, result });
                    });
                }
                Cmd::AnswerWaterfall { event_id, value } => {
                    if client_id.is_empty() {
                        eprintln!("[dsh-shell] waterfall: no clientId yet（events ready 未到/重连中），拒答");
                        send(&ui, &waker, NetEvent::WaterfallAnswered {
                            event_id,
                            result: Err("events 流 ready 未到（或重连中），无 clientId".into()),
                        });
                        continue;
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let client_bg = client_id.clone();
                    dispatch_ui(move || {
                        let result = answer_waterfall(port, &cookie_bg, &client_bg, &event_id, &value);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] approval: answer FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::WaterfallAnswered { event_id, result });
                    });
                }
                Cmd::RejectWaterfall { event_id, name, code, message } => {
                    if client_id.is_empty() {
                        eprintln!("[dsh-shell] waterfall: no clientId yet，无法发送拒绝");
                        send(&ui, &waker, NetEvent::WaterfallAnswered {
                            event_id,
                            result: Err("events 流 ready 未到（或重连中），无 clientId".into()),
                        });
                        continue;
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let client_bg = client_id.clone();
                    dispatch_ui(move || {
                        let result = reject_waterfall(port, &cookie_bg, &client_bg, &event_id, &name, &code, &message);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] waterfall: reject FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::WaterfallAnswered { event_id, result });
                    });
                }
                Cmd::CancelSession { session_id } => {
                    eprintln!("[dsh-shell] cancel: requesting {session_id}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = cancel_session(port, &cookie_bg, &session_id);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] cancel: FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::CancelResult { session_id, result });
                    });
                }
                Cmd::EditQueued { session_id, item_id, text } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = edit_queued(port, &cookie_bg, &session_id, &item_id, &text);
                        send(&ui_bg, &waker_bg, NetEvent::QueueUpdated { session_id, result });
                    });
                }
                Cmd::RemoveQueued { session_id, item_id } => {
                    eprintln!("[dsh-shell] queue: removing {item_id} from {session_id}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = remove_queued(port, &cookie_bg, &session_id, &item_id);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] queue: remove FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::QueueUpdated { session_id, result });
                    });
                }
                Cmd::FetchCommands { session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = list_commands(port, &cookie_bg, &session_id);
                        send(&ui_bg, &waker_bg, NetEvent::CommandCatalog { session_id, result });
                    });
                }
                Cmd::FetchSkills { session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = list_skills(port, &cookie_bg, &session_id);
                        send(&ui_bg, &waker_bg, NetEvent::SkillCatalog { session_id, result });
                    });
                }
                Cmd::FetchAgentPresets => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = list_agent_presets(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::AgentPresetRoster { result });
                    });
                }
                Cmd::SelectAgentPreset { session_id, preset } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                    let r = rpc(port, &cookie_bg, "agentPresets/select", json!({"args": {"agentId": session_id, "agentPreset": preset}}));
                    let result = match r {
                        Ok(v) => {
                            // domain union：{ok,value}/{ok,error}——错误面钻孔（feedback 同款教训）。
                            if let Some(err) = v.get("error").and_then(|e| e.get("code")).and_then(Value::as_str) {
                                let msg = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("");
                                Err(format!("{err}: {msg}"))
                            } else {
                                Ok(())
                            }
                        }
                        Err(e) => Err(format!("agentPresets/select: {e}")),
                    };
                    send(&ui_bg, &waker_bg, NetEvent::AgentPresetSelected { session_id, result });
                    });
                }
                Cmd::RunCommand { session_id, line } => {
                    eprintln!("[dsh-shell] command: executing {line:?} in {session_id}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                    let result = execute_command(port, &cookie_bg, &session_id, &line);
                    match &result {
                        Ok(CommandOutcome::Matched { text, error }) => {
                            eprintln!("[dsh-shell] command: matched error={error} text={}", text.as_deref().unwrap_or("(none)"));
                        }
                        Ok(CommandOutcome::NoMatch) => eprintln!("[dsh-shell] command: no match — UI 回退 prompt"),
                        Err(e) => eprintln!("[dsh-shell] command: execute FAILED: {e}"),
                    }
                    send(&ui_bg, &waker_bg, NetEvent::CommandResult { session_id, line, result });
                    });
                }
            Cmd::FeedbackList { session_id } => {
                let cookie_bg = cookie.clone();
                let ui_bg = ui.clone();
                let waker_bg = waker.clone();
                dispatch_bg(move || {
                    let r = rpc(port, &cookie_bg, "messageFeedback/list", json!({"args": {"request": {"sessionId": session_id}}}));
                    match r {
                        Ok(v) => {
                            let mut ratings = Vec::new();
                            let inner = v.get("value").filter(|x| x.is_object());
                            for container in [inner, Some(&v)].into_iter().flatten() {
                                for key in ["items", "entries", "feedbacks"] {
                                    if let Some(arr) = container.get(key).and_then(Value::as_array) {
                                        scan_feedback_entries(arr, &mut ratings);
                                        break;
                                    }
                                }
                                if !ratings.is_empty() { break; }
                            }
                            if ratings.is_empty() {
                                if let Some(arr) = v.as_array() { scan_feedback_entries(arr, &mut ratings); }
                            }
                            eprintln!("[dsh-shell] feedback list {}: {} entries", &session_id[..session_id.len().min(12)], ratings.len());
                            send(&ui_bg, &waker_bg, NetEvent::FeedbackRatings { session_id, ratings });
                        }
                        Err(e) => {
                            eprintln!("[dsh-shell] feedback list failed (non-fatal): {e}");
                        }
                    }
                });
            }
            Cmd::FeedbackPut { session_id, message_id, rating, version, category, note } => {
                let ver = version.map(Value::from).unwrap_or(Value::Null);
                let mut req = json!({"sessionId": session_id, "messageId": message_id, "rating": rating, "ifVersion": ver});
                if let Some(cat) = category.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    req["category"] = json!(cat);
                }
                if let Some(nt) = note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    req["note"] = json!(nt);
                }
                let cookie_bg = cookie.clone();
                let ui_bg = ui.clone();
                let waker_bg = waker.clone();
                dispatch_ui(move || {
                let r = rpc(port, &cookie_bg, "messageFeedback/put", json!({"args": {"request": req}})).map_err(|e| e.to_string());
                let done = match r {
                    Ok(v) => {
                        // domain union：{ok:false,error:{code,message,current?}} 走业务错误面
                        // （version-conflict 时 current 携带权威态——list 修复后正常流程
                        // 不应踩冲突，此路径是并发/陈旧防御）。
                        if v.get("ok").and_then(Value::as_bool) == Some(false) {
                            let err = v.get("error").cloned().unwrap_or(Value::Null);
                            let code = err.get("code").and_then(Value::as_str).unwrap_or("unknown");
                            let msg = err.get("message").and_then(Value::as_str).unwrap_or("");
                            Err(format!("put: {code}: {msg}"))
                        } else {
                            // 成功形状 {ok:true,value:{messageId,rating,version,…}}——版本回写供改评。
                            let value = v.get("value").cloned().unwrap_or(v.clone());
                            let new_ver = value.get("version").and_then(Value::as_str).unwrap_or("").to_string();
                            let new_rating = value.get("rating").and_then(Value::as_str).unwrap_or(&rating).to_string();
                            if new_ver.is_empty() { Err(format!("put: no version in {}", preview(&v, 200))) } else { Ok(Some((new_rating, new_ver))) }
                        }
                    }
                    Err(e) => Err(e),
                };
                if let Err(e) = &done {
                    eprintln!("[dsh-shell] feedback put FAILED: {e}");
                }
                send(&ui_bg, &waker_bg, NetEvent::FeedbackDone { session_id, message_id, result: done });
                });
            }
            Cmd::FeedbackDelete { session_id, message_id, version } => {
                let req = json!({"sessionId": session_id, "messageId": message_id, "ifVersion": version});
                let cookie_bg = cookie.clone();
                let ui_bg = ui.clone();
                let waker_bg = waker.clone();
                dispatch_ui(move || {
                let r = rpc(port, &cookie_bg, "messageFeedback/delete", json!({"args": {"request": req}})).map_err(|e| e.to_string());
                let done = match r {
                    Ok(_) => Ok(None),
                    Err(e) => {
                        eprintln!("[dsh-shell] feedback delete FAILED: {e}");
                        Err(e)
                    }
                };
                send(&ui_bg, &waker_bg, NetEvent::FeedbackDone { session_id, message_id, result: done });
                });
            }
            Cmd::ForkSession { session_id, at_seq } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = fork_session(port, &cookie_bg, &session_id, at_seq);
                        send(&ui_bg, &waker_bg, NetEvent::ForkResult { result });
                    });
            }
            Cmd::PinSession { session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || match pin_session(port, &cookie_bg, &session_id) {
                        Ok(ids) => send(&ui_bg, &waker_bg, NetEvent::PinnedSessions(ids)),
                        Err(e) => eprintln!("[dsh-shell] workspace: pin FAILED: {e}"),
                    });
            }
            Cmd::UnpinSession { session_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || match unpin_session(port, &cookie_bg, &session_id) {
                        Ok(ids) => send(&ui_bg, &waker_bg, NetEvent::PinnedSessions(ids)),
                        Err(e) => eprintln!("[dsh-shell] workspace: unpin FAILED: {e}"),
                    });
            }
            Cmd::UnarchiveSession { session_id } => {
                    eprintln!("[dsh-shell] workspace: unarchiving {session_id}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || match unarchive_session(port, &cookie_bg, &session_id) {
                        Ok(ids) => {
                            eprintln!("[dsh-shell] workspace: unarchived ok, set size {}", ids.len());
                            send(&ui_bg, &waker_bg, NetEvent::ArchivedSessions(ids));
                        }
                        Err(e) => {
                            eprintln!("[dsh-shell] workspace: unarchive FAILED: {e}");
                        }
                    });
            }
            Cmd::ArchiveSession {
                session_id,
                stop_activity,
            } => {
                eprintln!("[dsh-shell] workspace: archiving {session_id} (stop={stop_activity})");
                let cookie_bg = cookie.clone();
                let ui_bg = ui.clone();
                let waker_bg = waker.clone();
                dispatch_ui(move || match archive_session(port, &cookie_bg, &session_id, stop_activity) {
                        Ok(ids) => {
                            eprintln!("[dsh-shell] workspace: archived ok, set size {}", ids.len());
                            send(&ui_bg, &waker_bg, NetEvent::ArchivedSessions(ids));
                        }
                        Err(e) => {
                            eprintln!("[dsh-shell] workspace: archive FAILED: {e}");
                            send(&ui_bg, &waker_bg, NetEvent::ArchiveError { session_id, error: e });
                        }
                    });
                }
                Cmd::SearchSessions { query } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = search_sessions(port, &cookie_bg, &query);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] search: FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::SearchResults { query, result });
                    });
                }
                Cmd::RenameSession { session_id, title } => {
                    eprintln!("[dsh-shell] rename: {session_id} → {title:?}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = rename_session(port, &cookie_bg, &session_id, &title);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] rename: FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::SessionRenamed { session_id, result });
                    });
                }
                Cmd::RenameWorkspace { workspace_id, title } => {
                    // 成功回声走 workspace/follow upsert（全集上行已实证）——
                    // 仅错误需日志 surfacing（name-conflict/not-found 族）。
                    let cookie_bg = cookie.clone();
                    dispatch_ui(move || {
                        if let Err(e) = rename_workspace(port, &cookie_bg, &workspace_id, &title) {
                            eprintln!("[dsh-shell] workspace rename FAILED: {e}");
                        }
                    });
                }
                Cmd::CreateWorkspace { path } => {
                    // 同上——upsert 增量即权威回声；invalid-path 错误族日志。
                    let cookie_bg = cookie.clone();
                    dispatch_ui(move || {
                        if let Err(e) = create_workspace(port, &cookie_bg, &path) {
                            eprintln!("[dsh-shell] workspace create FAILED: {e}");
                        }
                    });
                }
                Cmd::DeleteWorkspace { workspace_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = delete_workspace(port, &cookie_bg, &workspace_id);
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] workspace delete FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::WorkspaceDeleteResult { workspace_id, result });
                    });
                }
                Cmd::CreateSessionInWorkspace { workspace_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let cmd_bg = cmd_tx.clone();
                    dispatch_ui(move || match create_session_in_workspace(port, &cookie_bg, &workspace_id) {
                        Ok(id) => {
                            send_cmd(&cmd_bg, Cmd::Follow { id: id.clone(), parent_id: None });
                            send(&ui_bg, &waker_bg, NetEvent::SessionCreated(id));
                        }
                        Err(e) => send(&ui_bg, &waker_bg, NetEvent::CreateSessionFailed(e)),
                    });
                }
                Cmd::SelectModel { session_id, provider, model, effort } => {
                    eprintln!("[dsh-shell] model: selecting {provider}/{model} effort={effort:?} for {session_id}");
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let result = select_model(port, &cookie_bg, &session_id, &provider, &model, effort.as_deref());
                        if let Err(e) = &result {
                            eprintln!("[dsh-shell] model: selectModel FAILED: {e}");
                        }
                        send(&ui_bg, &waker_bg, NetEvent::ModelSelected { session_id, result });
                    });
                }
                Cmd::LoadOlder { session_id, through_seq, before_seq } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        eprintln!("[dsh-shell] page: loading older cut={through_seq} before={before_seq} for {session_id}");
                        match load_page(port, &cookie_bg, &session_id, through_seq, before_seq) {
                            Ok((records, has_more)) => {
                                eprintln!("[dsh-shell] page: {} records, hasMore={has_more}", records.len());
                                send(&ui_bg, &waker_bg, NetEvent::PageLoaded { session_id, records, has_more, through_seq });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::PageError { session_id, error: e }),
                        }
                    });
                }
                Cmd::Connect(link) => {
                    #[cfg(target_os = "android")]
                    adopt_connected_link(
                        &link,
                        &mut port,
                        &mut cookie,
                        &mut mux_conn,
                        &mut follow_session,
                        &mut follow_parent,
                        &mut client_id,
                        &ui,
                        &waker,
                        &host,
                    );
                    #[cfg(not(target_os = "android"))]
                    {
                        let _ = link;
                    }
                }
                Cmd::Shutdown => {
                    eprintln!("[dsh-shell] net: shutdown");
                    return;
                }
                Cmd::FetchSettings => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let res = fetch_settings_snapshot(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::SettingsLoaded(res));
                    });
                }
                Cmd::MutateSettings { ns, ops, expected_revision } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = mutate_settings(port, &cookie_bg, &ns, &ops, expected_revision);
                        send(&ui_bg, &waker_bg, NetEvent::SettingsMutated { ns, result });
                    });
                }
                Cmd::UpdateSettings { ns, patch, expected_revision } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = update_settings(port, &cookie_bg, &ns, &patch, expected_revision);
                        send(&ui_bg, &waker_bg, NetEvent::SettingsMutated { ns, result });
                    });
                }
                Cmd::OpenSettingsDocument => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = rpc(port, &cookie_bg, "settings/openSettingsDocument", json!({"args":{}}))
                            .map(|_| ())
                            .map_err(|e| format!("settings/openSettingsDocument: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::SettingsDocOpened(result));
                    });
                }
                Cmd::DescribeCredentials { refs } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = describe_credentials(port, &cookie_bg, &refs);
                        send(&ui_bg, &waker_bg, NetEvent::CredentialsLoaded(result));
                    });
                }
                Cmd::SetCredential { cred_ref, value } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = if !is_valid_credential_ref(&cred_ref) {
                            Err(format!("invalid credential ref: {cred_ref}"))
                        } else if value.is_empty() {
                            Err("API key cannot be empty".to_string())
                        } else {
                            rpc(port, &cookie_bg, "credentials/set", json!({"args": {"ref": cred_ref, "value": value}}))
                                .map(|_| ())
                                .map_err(|e| format!("credentials/set: {e}"))
                        };
                        send(&ui_bg, &waker_bg, NetEvent::CredentialUpdated { cred_ref, result });
                    });
                }
                Cmd::UnsetCredential { cred_ref } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = if !is_valid_credential_ref(&cred_ref) {
                            Err(format!("invalid credential ref: {cred_ref}"))
                        } else {
                            rpc(port, &cookie_bg, "credentials/unset", json!({"args": {"ref": cred_ref}}))
                                .map(|_| ())
                                .map_err(|e| format!("credentials/unset: {e}"))
                        };
                        send(&ui_bg, &waker_bg, NetEvent::CredentialUpdated { cred_ref, result });
                    });
                }
                Cmd::ListConfigurableProviders => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_settings(move || {
                        let result = list_configurable_providers(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::ConfigurableProviders(result));
                    });
                }
                Cmd::DiscoverModels { settings_ns, provider, base_url, api, api_key } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = discover_models(
                            port,
                            &cookie_bg,
                            &settings_ns,
                            provider.as_deref(),
                            base_url.as_deref(),
                            api.as_deref(),
                            api_key.as_deref(),
                        );
                        send(&ui_bg, &waker_bg, NetEvent::ModelsDiscovered { settings_ns, result });
                    });
                }
                Cmd::FetchAccountState => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    dispatch_bg(move || {
                        let result = fetch_account_state(port, &cookie_bg, &loc_bg);
                        send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(result));
                        if let Ok((name, contact, balance, avatar_url)) = query_account(port, &cookie_bg, &loc_bg) {
                            send(&ui_bg, &waker_bg, NetEvent::AccountProfile { name, contact, balance, avatar_url });
                        }
                    });
                }
                Cmd::CheckRunningAccountTasks => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let has = rpc(port, &cookie_bg, "account/hasRunningAccountTasks", json!({"args":{}}))
                            .ok()
                            .and_then(|v| v.as_bool());
                        send(&ui_bg, &waker_bg, NetEvent::RunningAccountTasks(has));
                    });
                }
                Cmd::RefreshCatalog => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        match query_catalog(port, &cookie_bg) {
                            Ok(c) => send(&ui_bg, &waker_bg, NetEvent::ModelCatalog(c)),
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::ModelCatalogError(e)),
                        }
                    });
                }
                Cmd::AccountStartSignIn { callback_origin } => {
                    let attempt_gen = account_signin_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    let gen_ref = Arc::clone(&account_signin_gen);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    std::thread::spawn(move || {
                        let client = json!({"version": env!("CARGO_PKG_VERSION"), "locale": &loc_bg, "timezoneOffsetSeconds": 28800});
                        let result = rpc(
                            port,
                            &cookie_bg,
                            "account/startSignIn",
                            json!({"args": {"client": client, "callbackOrigin": callback_origin, "loginSource": "desktop"}}),
                        )
                        .map(|v| parse_account_view(&v, Vec::new(), Vec::new()))
                        .map_err(|e| format!("account/startSignIn: {e}"));
                        let should_poll = result.as_ref().is_ok_and(|st| {
                            st.status == "signing-in"
                                || st.attempt_phase.as_deref() == Some("waiting-browser")
                        });
                        send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(result));
                        if should_poll {
                            for _ in 0..60 {
                                std::thread::sleep(Duration::from_millis(1500));
                                if gen_ref.load(Ordering::Relaxed) != attempt_gen {
                                    break;
                                }
                                if let Ok(st) = fetch_account_state(port, &cookie_bg, &loc_bg) {
                                    let still_waiting = st.status == "signing-in"
                                        || st.attempt_phase.as_deref() == Some("waiting-browser");
                                    if st.status == "credential-stored"
                                        && let Ok((name, contact, balance, avatar_url)) = query_account(port, &cookie_bg, &loc_bg)
                                    {
                                        send(&ui_bg, &waker_bg, NetEvent::AccountProfile { name, contact, balance, avatar_url });
                                    }
                                    send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(Ok(st)));
                                    if !still_waiting {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }
                Cmd::AccountCancelSignIn { attempt_id } => {
                    account_signin_gen.fetch_add(1, Ordering::Relaxed);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = rpc(
                            port,
                            &cookie_bg,
                            "account/cancelSignIn",
                            json!({"args": {"attemptId": attempt_id}}),
                        )
                        .map(|v| parse_account_view(&v, Vec::new(), Vec::new()))
                        .map_err(|e| format!("account/cancelSignIn: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(result));
                    });
                }
                Cmd::AccountSignOut => {
                    account_signin_gen.fetch_add(1, Ordering::Relaxed);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    dispatch_bg(move || {
                        let client = json!({"version": env!("CARGO_PKG_VERSION"), "locale": &loc_bg, "timezoneOffsetSeconds": 28800});
                        let result = rpc(port, &cookie_bg, "account/signOut", json!({"args": {"client": client}}))
                            .map(|v| parse_account_view(&v, Vec::new(), Vec::new()))
                            .map_err(|e| format!("account/signOut: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::AccountStateUpdated(result));
                    });
                }
                Cmd::FetchPluginsAll => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    dispatch_bg(move || {
                        let (bundles, plugins, inventory, registries, desktop_extra) = std::thread::scope(|sc| {
                            let h1 = sc.spawn(|| fetch_plugin_bundles(port, &cookie_bg, &loc_bg));
                            let h2 = sc.spawn(|| fetch_plugin_list(port, &cookie_bg, &loc_bg));
                            let h3 = sc.spawn(|| fetch_plugin_inventory(port, &cookie_bg, &loc_bg));
                            let h4 = sc.spawn(|| fetch_plugin_registries(port, &cookie_bg));
                            let h5 = sc.spawn(scan_desktop_profile_extra_bundles);
                            (
                                h1.join().unwrap_or_else(|_| Err("plugin bundles panicked".into())),
                                h2.join().unwrap_or_else(|_| Err("plugin list panicked".into())),
                                h3.join().unwrap_or_else(|_| Err("plugin inventory panicked".into())),
                                h4.join().unwrap_or_else(|_| Err("plugin registries panicked".into())),
                                h5.join().unwrap_or_default(),
                            )
                        });
                        send(
                            &ui_bg,
                            &waker_bg,
                            NetEvent::PluginsLoaded { bundles, plugins, inventory, registries, desktop_extra },
                        );
                    });
                }
                Cmd::FetchPluginTabsData => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let (meter_providers, meter_balances, remote_config, remote_status) =
                            fetch_plugin_tabs_snapshot(port, &cookie_bg);
                        send(
                            &ui_bg,
                            &waker_bg,
                            NetEvent::PluginTabsLoaded {
                                meter_providers,
                                meter_balances,
                                remote_config,
                                remote_status,
                            },
                        );
                    });
                }
                Cmd::FetchMeterQuota { provider, model, force } => {
                    last_meter_target = Some((provider.clone(), model.clone(), Instant::now()));
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let quota = fetch_meter_quota(port, &cookie_bg, &provider, &model, force);
                        send(&ui_bg, &waker_bg, NetEvent::MeterQuota(quota));
                    });
                }
                Cmd::MeterSaveSetup { family, cookie: raw_cookie } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let target_bg = last_meter_target.as_ref().map(|(p, m, _)| (p.clone(), m.clone()));
                    dispatch_bg(move || {
                        let path = format!("/plugins/dsh-meter/setup?family={}", percent_encode_component(&family));
                        match post_json_http(port, &cookie_bg, &path, &json!({ "cookie": raw_cookie })) {
                            Ok(v) if v.get("status").and_then(Value::as_str) == Some("ok") => {
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: true, message: "已绑定".into() });
                                if let Some((mp, mm)) = &target_bg {
                                    send(&ui_bg, &waker_bg, NetEvent::MeterQuota(fetch_meter_quota(port, &cookie_bg, mp, mm, true)));
                                }
                            }
                            Ok(v) => {
                                let msg = v.get("message").and_then(Value::as_str).unwrap_or("绑定失败").to_string();
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: msg });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: e }),
                        }
                    });
                }
                Cmd::MeterStartLogin { family } => {
                    let attempt_gen = meter_login_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    let gen_ref = Arc::clone(&meter_login_gen);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let target_bg = last_meter_target.as_ref().map(|(p, m, _)| (p.clone(), m.clone()));
                    std::thread::spawn(move || {
                        let path = format!("/plugins/dsh-meter/login/start?family={}&mode=auto", percent_encode_component(&family));
                        match post_json_http(port, &cookie_bg, &path, &json!({})) {
                            Ok(v) => {
                                if gen_ref.load(Ordering::Relaxed) != attempt_gen {
                                    return;
                                }
                                let phase = v.get("phase").and_then(Value::as_str).unwrap_or("starting").to_string();
                                let message = v.get("message").and_then(Value::as_str).unwrap_or("").to_string();
                                send(&ui_bg, &waker_bg, NetEvent::MeterLoginPhase { family: family.clone(), phase: phase.clone(), message });
                                if matches!(phase.as_str(), "starting" | "checking" | "waiting" | "verifying") {
                                    for _ in 0..80 {
                                        std::thread::sleep(Duration::from_millis(1500));
                                        if gen_ref.load(Ordering::Relaxed) != attempt_gen {
                                            break;
                                        }
                                        let sp = format!("/plugins/dsh-meter/login/status?family={}", percent_encode_component(&family));
                                        let Some(sv) = fetch_json_http(port, &cookie_bg, &sp) else { continue };
                                        if gen_ref.load(Ordering::Relaxed) != attempt_gen {
                                            break;
                                        }
                                        let ph = sv.get("phase").and_then(Value::as_str).unwrap_or("idle").to_string();
                                        let msg = sv.get("message").and_then(Value::as_str).unwrap_or("").to_string();
                                        send(&ui_bg, &waker_bg, NetEvent::MeterLoginPhase { family: family.clone(), phase: ph.clone(), message: msg });
                                        if ph == "bound" {
                                            if let Some((mp, mm)) = &target_bg {
                                                send(&ui_bg, &waker_bg, NetEvent::MeterQuota(fetch_meter_quota(port, &cookie_bg, mp, mm, true)));
                                            }
                                            let (mp2, mb2, rc2, rs2) = fetch_plugin_tabs_snapshot(port, &cookie_bg);
                                            send(&ui_bg, &waker_bg, NetEvent::PluginTabsLoaded { meter_providers: mp2, meter_balances: mb2, remote_config: rc2, remote_status: rs2 });
                                            break;
                                        }
                                        if matches!(ph.as_str(), "timeout" | "error" | "cancelled" | "idle") {
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                if gen_ref.load(Ordering::Relaxed) == attempt_gen {
                                    send(&ui_bg, &waker_bg, NetEvent::MeterLoginPhase { family, phase: "error".into(), message: e });
                                }
                            }
                        }
                    });
                }
                Cmd::MeterCancelLogin { family } => {
                    meter_login_gen.fetch_add(1, Ordering::Relaxed);
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let path = format!("/plugins/dsh-meter/login/cancel?family={}", percent_encode_component(&family));
                        let _ = post_json_http(port, &cookie_bg, &path, &json!({}));
                        send(&ui_bg, &waker_bg, NetEvent::MeterLoginPhase { family, phase: "cancelled".into(), message: String::new() });
                    });
                }
                Cmd::MeterSyncEdge { family } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let target_bg = last_meter_target.as_ref().map(|(p, m, _)| (p.clone(), m.clone()));
                    dispatch_bg(move || {
                        let path = format!("/plugins/dsh-meter/login/sync-edge?family={}", percent_encode_component(&family));
                        match post_json_http(port, &cookie_bg, &path, &json!({})) {
                            Ok(v) if v.get("status").and_then(Value::as_str) == Some("ok") => {
                                let b = v.get("browser").and_then(Value::as_str).unwrap_or("Edge");
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: true, message: format!("已从 {b} 同步绑定") });
                                if let Some((mp, mm)) = &target_bg {
                                    send(&ui_bg, &waker_bg, NetEvent::MeterQuota(fetch_meter_quota(port, &cookie_bg, mp, mm, true)));
                                }
                            }
                            Ok(v) => {
                                let msg = v.get("message").and_then(Value::as_str).unwrap_or("同步失败").to_string();
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: msg });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: e }),
                        }
                    });
                }
                Cmd::MeterGatewayAction { payload } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        match post_json_http(port, &cookie_bg, "/plugins/dsh-meter/gateways", &payload) {
                            Ok(v) if v.get("status").and_then(Value::as_str) == Some("ok") => {
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: true, message: "网关映射已更新".into() });
                                let (meter_providers, meter_balances, remote_config, remote_status) =
                                    fetch_plugin_tabs_snapshot(port, &cookie_bg);
                                send(&ui_bg, &waker_bg, NetEvent::PluginTabsLoaded { meter_providers, meter_balances, remote_config, remote_status });
                            }
                            Ok(v) => {
                                let msg = v.get("message").and_then(Value::as_str).unwrap_or("更新失败").to_string();
                                send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: msg });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::MeterOpResult { ok: false, message: e }),
                        }
                    });
                }
                Cmd::RemoteSaveConfig { payload } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        match post_json_http(port, &cookie_bg, "/dsh-remote/config", &payload) {
                            Ok(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
                                send(&ui_bg, &waker_bg, NetEvent::RemoteOpResult { ok: true, message: "已保存并重启网关（几秒后生效）".into() });
                                std::thread::sleep(Duration::from_millis(2500));
                                let (meter_providers, meter_balances, remote_config, remote_status) =
                                    fetch_plugin_tabs_snapshot(port, &cookie_bg);
                                send(&ui_bg, &waker_bg, NetEvent::PluginTabsLoaded { meter_providers, meter_balances, remote_config, remote_status });
                            }
                            Ok(v) => {
                                let msg = v.get("errors").and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("；"))
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "保存失败".into());
                                send(&ui_bg, &waker_bg, NetEvent::RemoteOpResult { ok: false, message: msg });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::RemoteOpResult { ok: false, message: e }),
                        }
                    });
                }
                Cmd::RemoteRestart => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        match post_json_http(port, &cookie_bg, "/dsh-remote/restart", &json!({})) {
                            Ok(_) => {
                                send(&ui_bg, &waker_bg, NetEvent::RemoteOpResult { ok: true, message: "重启指令已发出".into() });
                                std::thread::sleep(Duration::from_millis(2500));
                                let (meter_providers, meter_balances, remote_config, remote_status) =
                                    fetch_plugin_tabs_snapshot(port, &cookie_bg);
                                send(&ui_bg, &waker_bg, NetEvent::PluginTabsLoaded { meter_providers, meter_balances, remote_config, remote_status });
                            }
                            Err(e) => send(&ui_bg, &waker_bg, NetEvent::RemoteOpResult { ok: false, message: e }),
                        }
                    });
                }
                Cmd::SetBundleEnabled { name, enabled } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let message = rpc_long(
                            port,
                            &cookie_bg,
                            "pluginManager/setBundleEnabled",
                            json!({"args": {"name": name, "enabled": enabled}}),
                        )
                        .map_err(|e| format!("pluginManager/setBundleEnabled: {e}"))
                        .and_then(|v| format_plugin_change_result(&v, "已更新插件开关"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginToggleDone { is_bundle: true, target: name, message });
                    });
                }
                Cmd::SetPluginEnabled { id, enabled } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let message = rpc_long(
                            port,
                            &cookie_bg,
                            "pluginManager/setPluginEnabled",
                            json!({"args": {"id": id, "enabled": enabled}}),
                        )
                        .map_err(|e| format!("pluginManager/setPluginEnabled: {e}"))
                        .and_then(|v| format_plugin_change_result(&v, "已更新组件开关"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginToggleDone { is_bundle: false, target: id, message });
                    });
                }
                Cmd::InspectPluginSpec { spec, registry } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let mut args = json!({"spec": spec});
                        if let Some(reg) = registry.filter(|s| !s.is_empty()) {
                            args["options"] = json!({"registry": reg});
                        }
                        let res = rpc_long(port, &cookie_bg, "pluginManager/inspect", json!({"args": args}))
                            .map_err(|e| format!("pluginManager/inspect: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginInspected(res));
                    });
                }
                Cmd::InstallPluginBundle { spec, registry, request_id, approved_builds } => {
                    let mut opts = json!({"enabled": false, "requestId": request_id});
                    if let Some(reg) = registry.filter(|s| !s.is_empty()) {
                        opts["registry"] = json!(reg);
                    }
                    if let Some(builds) = approved_builds.filter(|b| !b.is_empty()) {
                        opts["approvedBuilds"] = json!(builds);
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let req_id_bg = request_id.clone();
                    std::thread::spawn(move || {
                        let res = rpc_long(
                            port,
                            &cookie_bg,
                            "pluginManager/installBundle",
                            json!({"args": {"spec": spec, "options": opts}}),
                        )
                        .map_err(|e| format!("pluginManager/installBundle: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginInstallFinished { request_id: req_id_bg, result: res });
                    });
                }
                Cmd::CancelPluginInstall { request_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let message = rpc(
                            port,
                            &cookie_bg,
                            "pluginManager/cancelInstall",
                            json!({"args": {"requestId": request_id}}),
                        )
                        .map(|v| match v.get("status").and_then(Value::as_str) {
                            Some("cancelled") => "已取消安装".to_string(),
                            Some("too-late") => "正在应用安装包，无法取消".to_string(),
                            _ => "安装任务已结束".to_string(),
                        })
                        .map_err(|e| format!("pluginManager/cancelInstall: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginOpDone { message });
                    });
                }
                Cmd::RemovePluginBundle { name } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let message = rpc_long(
                            port,
                            &cookie_bg,
                            "pluginManager/removeBundle",
                            json!({"args": {"name": name}}),
                        )
                        .map_err(|e| format!("pluginManager/removeBundle: {e}"))
                        .and_then(|v| format_plugin_change_result(&v, "已卸载插件"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginOpDone { message });
                    });
                }
                Cmd::FetchBundleDetail { name, language } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = fetch_bundle_detail(port, &cookie_bg, &name, &language);
                        send(&ui_bg, &waker_bg, NetEvent::BundleDetailLoaded { name, result });
                    });
                }
                Cmd::CheckBundleVersions { name } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let result = check_bundle_versions(port, &cookie_bg, &name);
                        send(&ui_bg, &waker_bg, NetEvent::BundleVersionsLoaded { name, result });
                    });
                }
                Cmd::UpdatePluginBundle { name, version, registry } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let mut opts = json!({});
                        if let Some(reg) = registry.filter(|s| !s.is_empty()) {
                            opts["registry"] = json!(reg);
                        }
                        let message = rpc_long(
                            port,
                            &cookie_bg,
                            "pluginManager/updateBundle",
                            json!({"args": {"name": name, "version": version, "options": opts}}),
                        )
                        .map_err(|e| format!("pluginManager/updateBundle: {e}"))
                        .and_then(|v| {
                            if let Some(res) = v.get("result") {
                                format_plugin_change_result(res, "插件已更新")
                            } else {
                                let st = v.get("status").and_then(Value::as_str).unwrap_or("ok");
                                if st == "updated" || st == "restart-required" || st == "ok" {
                                    Ok("插件已更新".to_string())
                                } else {
                                    Err(format!("更新状态：{st}"))
                                }
                            }
                        });
                        send(&ui_bg, &waker_bg, NetEvent::PluginBundleUpdated { name, message });
                    });
                }
                Cmd::FetchPluginMarketIndexes => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    dispatch_bg(move || {
                        let res = fetch_market_indexes(port, &cookie_bg, &loc_bg);
                        send(&ui_bg, &waker_bg, NetEvent::PluginMarketIndexesLoaded(res));
                    });
                }
                Cmd::SearchPluginMarket { url, text, category } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    let loc_bg = rpc_loc.clone();
                    std::thread::spawn(move || {
                        let result = search_plugin_market(
                            port,
                            &cookie_bg,
                            &url,
                            &text,
                            category.as_deref(),
                            &loc_bg,
                        );
                        send(&ui_bg, &waker_bg, NetEvent::PluginMarketSearchLoaded { url, result });
                    });
                }
                Cmd::SetPluginMarketIndexes { urls } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let urls_ok = urls.clone();
                        let res = rpc(
                            port,
                            &cookie_bg,
                            "pluginMarket/setIndexes",
                            json!({"args": {"urls": urls}}),
                        )
                        .map(|_| urls_ok)
                        .map_err(|e| format!("pluginMarket/setIndexes: {e}"));
                        send(&ui_bg, &waker_bg, NetEvent::PluginMarketIndexesSaved(res));
                    });
                }
                Cmd::FetchSchedules => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let res = fetch_schedule_catalog(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::SchedulesLoaded(res));
                    });
                }
                Cmd::FetchScheduleHistory { session_id, id, limit, before, append } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = fetch_schedule_history(port, &cookie_bg, &session_id, &id, limit, before.as_deref());
                        send(&ui_bg, &waker_bg, NetEvent::ScheduleHistoryLoaded { id, append, result });
                    });
                }
                Cmd::UpdateSchedule { id, expected_updated_at, title, prompt, timing, active } => {
                    let mut patch = serde_json::Map::new();
                    if let Some(t) = title {
                        patch.insert("title".into(), json!(t));
                    }
                    if let Some(p) = prompt {
                        patch.insert("prompt".into(), json!(p));
                    }
                    if let Some(tm) = timing {
                        patch.insert("timing".into(), tm);
                    }
                    if let Some(a) = active {
                        patch.insert("active".into(), json!(a));
                    }
                    if patch.is_empty() {
                        send(&ui, &waker, NetEvent::ScheduleMutated {
                            id,
                            result: Ok("规则未变更".to_string()),
                        });
                        continue;
                    }
                    let mut req = json!({"id": id, "action": "update", "patch": Value::Object(patch)});
                    if let Some(ts) = expected_updated_at {
                        req["expectedUpdatedAt"] = json!(ts);
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = rpc(port, &cookie_bg, "schedule/edit", json!({"args": {"request": req}}))
                            .map_err(|e| format!("schedule/edit: {e}"))
                            .and_then(|v| {
                                if let Some(code) = v.get("code").and_then(Value::as_str) {
                                    let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
                                    Err(if msg.is_empty() { code.to_string() } else { format!("{code}: {msg}") })
                                } else {
                                    Ok("自动化任务已更新".to_string())
                                }
                            });
                        send(&ui_bg, &waker_bg, NetEvent::ScheduleMutated { id, result });
                    });
                }
                Cmd::DeleteSchedule { id, expected_updated_at } => {
                    let mut req = json!({"id": id, "action": "delete"});
                    if let Some(ts) = expected_updated_at {
                        req["expectedUpdatedAt"] = json!(ts);
                    }
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = rpc(port, &cookie_bg, "schedule/edit", json!({"args": {"request": req}}))
                            .map_err(|e| format!("schedule/edit: {e}"))
                            .and_then(|v| {
                                if let Some(code) = v.get("code").and_then(Value::as_str) {
                                    let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
                                    Err(if msg.is_empty() { code.to_string() } else { format!("{code}: {msg}") })
                                } else {
                                    Ok("自动化任务已删除".to_string())
                                }
                            });
                        send(&ui_bg, &waker_bg, NetEvent::ScheduleMutated { id, result });
                    });
                }
                Cmd::RunScheduleNow { id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = rpc(
                            port,
                            &cookie_bg,
                            "schedule/run",
                            json!({"args": {"request": {"id": id}}}),
                        )
                        .map_err(|e| format!("schedule/run: {e}"))
                        .and_then(|v| {
                            if let Some(code) = v.get("code").and_then(Value::as_str) {
                                let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
                                Err(if msg.is_empty() { code.to_string() } else { format!("{code}: {msg}") })
                            } else {
                                Ok("已触发立即执行".to_string())
                            }
                        });
                        send(&ui_bg, &waker_bg, NetEvent::ScheduleMutated { id, result });
                    });
                }
                Cmd::ClearInactiveSchedules => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = rpc(port, &cookie_bg, "schedule/deleteInactive", json!({"args": {}}))
                            .map_err(|e| format!("schedule/deleteInactive: {e}"))
                            .map(|v| v.get("deleted").and_then(Value::as_u64).unwrap_or(0));
                        send(&ui_bg, &waker_bg, NetEvent::SchedulesCleared(result));
                    });
                }
                Cmd::DirPickerList { path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let res = dir_picker_list_rpc_or_local(port, &cookie_bg, path.as_deref());
                        send(&ui_bg, &waker_bg, NetEvent::DirPickerListed(res));
                    });
                }
                Cmd::DirPickerPreview { path } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    std::thread::spawn(move || {
                        let result = dir_picker_list_rpc_or_local(port, &cookie_bg, Some(&path))
                            .map(|listing| listing.entries);
                        send(&ui_bg, &waker_bg, NetEvent::DirPickerPreviewLoaded { path, result });
                    });
                }
                Cmd::DirPickerCreate { path, name } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_ui(move || {
                        let res = dir_picker_create_rpc_or_local(port, &cookie_bg, &path, &name);
                        send(&ui_bg, &waker_bg, NetEvent::DirPickerCreated(res));
                    });
                }
                Cmd::RestartHost => {
                    eprintln!("[dsh-shell] host: user requested restart");
                    force_respawn = true;
                    ws_items.clear();
                    client_id.clear();
                    let was_live = matches!(mux_conn, MuxConn::Live(_));
                    mux_conn = MuxConn::Dead { attempt: 0, next_attempt: Instant::now() };
                    if was_live {
                        send(&ui, &waker, NetEvent::MuxDied { reason: "user requested host restart".into() });
                    }
                    break;
                }
                Cmd::ReadAgentPreset { preset_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = read_agent_preset(port, &cookie_bg, &preset_id);
                        send(&ui_bg, &waker_bg, NetEvent::AgentPresetDetail { preset_id, result });
                    });
                }
                Cmd::FetchLlmProviders => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = list_llm_providers(port, &cookie_bg);
                        send(&ui_bg, &waker_bg, NetEvent::LlmProvidersLoaded(result));
                    });
                }
                Cmd::ReadSessionAttachment { session_id, attachment_id } => {
                    let cookie_bg = cookie.clone();
                    let ui_bg = ui.clone();
                    let waker_bg = waker.clone();
                    dispatch_bg(move || {
                        let result = read_session_attachment(port, &cookie_bg, &session_id, &attachment_id);
                        send(&ui_bg, &waker_bg, NetEvent::SessionAttachmentLoaded { session_id, attachment_id, result });
                    });
                }
                Cmd::SetLocale(loc) => {
                    rpc_loc = crate::i18n::rpc_locale(&loc).to_string();
                }
            }
        }

        // ── 死亡检测聚合：终止事件（空 streamId + Error kind，先于 channel 断开
        // 到达且带诊断细节）、channel 断开、测试钩子强制。统一在圈尾做死亡转移。
        let mut death: Option<String> = None;
        if let Some(kill_at) = mux_kill_at
            && Instant::now() >= kill_at
        {
            mux_kill_at = None;
            if matches!(mux_conn, MuxConn::Live(_)) {
                eprintln!("[dsh-shell] TEST-HOOK: forcing mux death (DSH_SHELL_MUX_KILL_AFTER)");
                death = Some("test-hook forced kill".into());
            }
        }
        if death.is_none() {
            if let MuxConn::Live(live) = &mut mux_conn {
                match live.mux.rx.try_recv() {
                    Ok(ev) => {
                        if let Some(cap) = capture.as_mut() {
                            use std::io::Write;
                            let _ = writeln!(cap, "{}", ev.value);
                        }
                        let inner = payload(&ev.value);
                        // mux 终止事件：空 stream_id + Error kind（type 区分 close/error）。
                        if ev.stream_id.is_empty() && ev.kind == StreamKind::Error {
                            death = Some(format!(
                                "{}: {}",
                                inner.get("type").and_then(Value::as_str).unwrap_or("transport"),
                                preview(&inner, 200)
                            ));
                        } else if ev.stream_id == live.workspace_sid {
                            // workspace/follow 帧：首帧 baseline `{type:'baseline',value:{items,
                            // archivedSessionIds[],pinnedSessionIds[]}}`，之后 upsert/remove/order/
                            // archived/pinned 增量（wire-facts 实证）。归档集合的权威来源——
                            // 凡帧内出现 archivedSessionIds 数组即作全集替换（baseline 与
                            // archived 增量帧同形携带全集，官方客户端同语义）。
                            let preview_ty = inner.get("type").and_then(Value::as_str).unwrap_or("?");
                            let carrier = inner.get("value").unwrap_or(&inner);
                            if let Some(ids) = carrier.get("archivedSessionIds").and_then(Value::as_array) {
                                let ids: Vec<String> = ids.iter().filter_map(Value::as_str).map(str::to_string).collect();
                                eprintln!("[dsh-shell] workspace: {preview_ty} archived set size {}", ids.len());
                                send(&ui, &waker, NetEvent::ArchivedSessions(ids));
                            }
                            if let Some(ids) = carrier.get("pinnedSessionIds").and_then(Value::as_array) {
                                let ids: Vec<String> = ids.iter().filter_map(Value::as_str).map(str::to_string).collect();
                                eprintln!("[dsh-shell] workspace: {preview_ty} pinned set size {}", ids.len());
                                send(&ui, &waker, NetEvent::PinnedSessions(ids));
                            }
                            // workspace 条目维护：baseline.items 全集 / upsert 替换或追加 /
                            // remove 撤除 / order 重排（durable order——wire 词汇表实证）。
                            let mut ws_dirty = false;
                            if preview_ty == "baseline" {
                                if let Some(items) = carrier.get("items").and_then(Value::as_array) {
                                    ws_items = items.iter().filter_map(parse_workspace).collect();
                                    ws_dirty = true;
                                }
                            } else if preview_ty == "upsert" {
                                if let Some(w) = inner.get("workspace").and_then(parse_workspace) {
                                    if let Some(slot) = ws_items.iter_mut().find(|x| x.id == w.id) {
                                        *slot = w;
                                    } else {
                                        ws_items.push(w);
                                    }
                                    ws_dirty = true;
                                }
                            } else if preview_ty == "remove" {
                                if let Some(id) = inner.get("workspaceId").and_then(Value::as_str) {
                                    let before = ws_items.len();
                                    ws_items.retain(|x| x.id != id);
                                    ws_dirty = ws_items.len() != before;
                                }
                            } else if preview_ty == "order" {
                                if let Some(ids) = inner.get("workspaceIds").and_then(Value::as_array) {
                                    let rank: std::collections::HashMap<&str, usize> = ids
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .enumerate()
                                        .map(|(i, s)| (s, i))
                                        .collect();
                                    ws_items.sort_by_key(|x| rank.get(x.id.as_str()).copied().unwrap_or(usize::MAX));
                                    ws_dirty = true;
                                }
                            }
                            if ws_dirty {
                                eprintln!("[dsh-shell] workspace: {preview_ty} items now {} — {:?}", ws_items.len(), ws_items.iter().map(|w| w.title.clone()).collect::<Vec<_>>());
                                send(&ui, &waker, NetEvent::Workspaces(ws_items.clone()));
                            }
                            if carrier.get("archivedSessionIds").is_none() && carrier.get("pinnedSessionIds").is_none() && !ws_dirty {
                                eprintln!("[dsh-shell] workspace: frame {} {}", preview_ty, preview(&inner, 140));
                            }
                        } else if ev.stream_id == live.events_sid {
                            let ty = inner.get("type").and_then(Value::as_str).unwrap_or("");
                            match ty {
                                "ready" => {
                                    client_id = inner
                                        .get("clientId")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    eprintln!("[dsh-shell] events: ready clientId={client_id}");
                                    send(&ui, &waker, NetEvent::Global(inner));
                                }
                                "waterfall" => {
                                    let event = inner.get("event").and_then(Value::as_str).unwrap_or("?");
                                    let event_id = inner.get("eventId").and_then(Value::as_str).unwrap_or("").to_string();
                                    eprintln!(
                                        "[dsh-shell] approval: waterfall {event} eventId={event_id} agent={}",
                                        inner.get("agentId").and_then(Value::as_str).unwrap_or("?"),
                                    );
                                    if event == "approval/request" || event == "user-questions/request" {
                                        send(&ui, &waker, NetEvent::Waterfall(inner));
                                    } else {
                                        // 非审批类 waterfall（user-questions/request 等）：round-2 不处理——
                                        // 立即答 {kind:"next"} 传给下一个 listener，避免阻塞整条瀑布链
                                        //（host 无其他 handler 时落到默认 fail-closed，语义正确）。
                                        if !client_id.is_empty() {
                                            let cookie_bg = cookie.clone();
                                            let client_bg = client_id.clone();
                                            let event_bg = event.to_string();
                                            dispatch_bg(move || {
                                                let payload = json!({"args":{
                                                    "clientId": client_bg,
                                                    "eventId": event_id,
                                                    "outcome": {"kind": "next"},
                                                }});
                                                match rpc(port, &cookie_bg, "$events/result", payload) {
                                                    Ok(_) => eprintln!("[dsh-shell] waterfall {event_bg}: answered next（未实现类型，传递）"),
                                                    Err(e) => eprintln!("[dsh-shell] waterfall {event_bg}: next answer FAILED: {e}"),
                                                }
                                            });
                                        }
                                    }
                                }
                                "cancel" => {
                                    let event_id = inner
                                        .get("eventId")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    eprintln!("[dsh-shell] approval: cancel eventId={event_id}");
                                    send(&ui, &waker, NetEvent::WaterfallCancel { event_id });
                                }
                                "emit" => {
                                    // host 事件总线 relay（api-session/* 家族，capture 实证）——
                                    // 会话列表的实时更新通道，workspace/follow 不管 session 元数据。
                                    let event = inner.get("event").and_then(Value::as_str).unwrap_or("");
                                    let args = inner.get("args").and_then(Value::as_array);
                                    match event {
                                        "api-session/added" => {
                                            if let Some(summary) = args.and_then(|a| a.first()) {
                                                let id = summary.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string();
                                                let title = summary
                                                    .get("projections")
                                                    .and_then(|p| p.get("values"))
                                                    .and_then(|v| v.get("title"))
                                                    .and_then(Value::as_str)
                                                    .unwrap_or("")
                                                    .to_string();
                                                let running = summary.get("running").and_then(Value::as_bool) == Some(true);
                                                let cwd = summary.get("cwd").and_then(Value::as_str).unwrap_or("").to_string();
                                                let updated_at = summary.get("updatedAt").map(parse_updated_at).unwrap_or(0);
                                                let parent_id = summary.get("parentSessionId").and_then(Value::as_str).unwrap_or("").to_string();
                                                let origin = summary.get("origin").and_then(Value::as_str).unwrap_or("").to_string();
                                                if !id.is_empty() {
                                                    eprintln!("[dsh-shell] emit: session added {id} title={title:?} running={running}");
                                                    send(&ui, &waker, NetEvent::SessionUpsert { info: SessionInfo { id, title, running,
                                                blank: summary.get("blank").and_then(Value::as_bool) == Some(true), cwd, updated_at, parent_id, origin } });
                                                }
                                            }
                                        }
                                        "api-session/status" => {
                                            if let Some(a) = args
                                                && a.len() >= 2
                                            {
                                                let id = a[0].as_str().unwrap_or("").to_string();
                                                let running = a[1].as_bool() == Some(true);
                                                if !id.is_empty() {
                                                    send(&ui, &waker, NetEvent::SessionRunning { session_id: id, running });
                                                }
                                            }
                                        }
                                        "api-session/removed" => {
                                            if let Some(id) = args.and_then(|a| a.first()).and_then(Value::as_str) {
                                                eprintln!("[dsh-shell] emit: session removed {id}");
                                                send(&ui, &waker, NetEvent::SessionRemoved { session_id: id.to_string() });
                                            }
                                        }
                                        "api-session/activity" => {
                                            // args=[sessionId, epochMillis]——活跃脉冲驱动 sidebar
                                            // 排序（最近活跃上浮）；不含其他状态，只 bump 时间戳。
                                            if let Some(a) = args
                                                && a.len() >= 2
                                            {
                                                let id = a[0].as_str().unwrap_or("").to_string();
                                                let at = a[1].as_u64().unwrap_or(0);
                                                if !id.is_empty() && at > 0 {
                                                    send(&ui, &waker, NetEvent::SessionActivity { session_id: id, at });
                                                }
                                            }
                                        }
                                        "permission-presets/catalog-changed" => {
                                            let cookie_bg = cookie.clone();
                                            let ui_bg = ui.clone();
                                            let waker_bg = waker.clone();
                                            dispatch_bg(move || match fetch_permission_catalog(port, &cookie_bg) {
                                                Ok(cat) => send(&ui_bg, &waker_bg, NetEvent::PermissionCatalog(cat)),
                                                Err(e) => eprintln!("[dsh-shell] permissionPresets/catalog refetch FAILED: {e}"),
                                            });
                                        }
                                        "schedule/changed" => {
                                            send(&ui, &waker, NetEvent::ScheduleChanged);
                                        }
                                        "plugin-manager/changed" => {
                                            send(&ui, &waker, NetEvent::PluginManagerChanged);
                                        }
                                        "settings/document-updated" | "settings/changed" => {
                                            send(&ui, &waker, NetEvent::SettingsDocumentChanged);
                                        }
                                        "goal/activation-changed" => {
                                            let sid = args
                                                .and_then(|a| a.first())
                                                .and_then(|v| v.get("sessionId").or_else(|| v.as_str().map(|_| v)))
                                                .and_then(Value::as_str)
                                                .or_else(|| follow_session.as_deref())
                                                .unwrap_or("")
                                                .to_string();
                                            if !sid.is_empty() {
                                                let cookie_bg = cookie.clone();
                                                let ui_bg = ui.clone();
                                                let waker_bg = waker.clone();
                                                dispatch_bg(move || {
                                                    if let Ok(Some(active)) = run_goal_action(port, &cookie_bg, &sid, &GoalActionKind::Get) {
                                                        send(&ui_bg, &waker_bg, NetEvent::GoalActivation { session_id: sid, active });
                                                    }
                                                });
                                            }
                                        }
                                        // 其他家族：噪声或未知——计数进 Global 不逐帧打扰。
                                        _ => send(&ui, &waker, NetEvent::Global(inner)),
                                    }
                                }
                                _ => send(&ui, &waker, NetEvent::Global(inner)),
                            }
                        } else if Some(&ev.stream_id) == live.jobs_sid.as_ref() {
                            // job/list rows 帧：整集替换语义——直接覆盖，无需合并。
                            if ev.kind == StreamKind::Item {
                                let inner = payload(&ev.value);
                                if inner.get("type").and_then(Value::as_str) == Some("rows") {
                                    send(&ui, &waker, NetEvent::JobsRoster { jobs: JobInfo::parse_roster(&inner) });
                                }
                            }
                        } else if Some(&ev.stream_id) == live.job_follow_sid.as_ref() {
                            if ev.kind == StreamKind::Item {
                                let inner = payload(&ev.value);
                                match inner.get("type").and_then(Value::as_str) {
                                    Some("opened") => send(&ui, &waker, NetEvent::JobOutputReset),
                                    Some("output") => {
                                        // chunks 拼合：at 序乱序到达由 host coalesce 保证（帧注释实证），
                                        // gapBefore 标 retention 丢头——append 前插省略标记。
                                        let mut text = String::new();
                                        let mut lossy = inner.get("lossy").and_then(Value::as_bool).unwrap_or(false);
                                        if let Some(chunks) = inner.get("chunks").and_then(Value::as_array) {
                                            for c in chunks {
                                                if c.get("gapBefore").and_then(Value::as_bool).unwrap_or(false) {
                                                    lossy = true;
                                                }
                                                if let Some(t) = c.get("text").and_then(Value::as_str) {
                                                    text.push_str(t);
                                                }
                                            }
                                        }
                                        if !text.is_empty() || lossy {
                                            send(&ui, &waker, NetEvent::JobOutput { append: text, lossy });
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        } else if Some(&ev.stream_id) == live.follow_sid.as_ref() {
                            let session_id = follow_session.clone().unwrap_or_default();
                            match ev.kind {
                                StreamKind::Item => {
                                    // smoke 结果判定：turn/end 是终局语义——completed 成功，
                                    // 其余 reason kind（error/aborted/未知）都是失败。帧已落 capture，
                                    // 进程随即退出，UI 渲染与否无关紧要（回放场景离线复核）。
                                    if smoke_scan && smoke_msg_id.is_none() {
                                        // assistant/message 的 message.id：反馈探针目标。
                                        fn scan_msg_id(ev: &Value) -> Option<String> {
                                            if ev.get("type").and_then(Value::as_str) != Some("assistant/message") {
                                                return None;
                                            }
                                            ev.get("data")
                                                .and_then(|d| d.get("message"))
                                                .and_then(|m| m.get("id"))
                                                .and_then(Value::as_str)
                                                .filter(|s| !s.is_empty())
                                                .map(str::to_string)
                                        }
                                        smoke_msg_id = match inner.get("type").and_then(Value::as_str) {
                                            Some("event") => scan_msg_id(&inner["event"]),
                                            Some("snapshot") => inner
                                                .get("records")
                                                .and_then(Value::as_array)
                                                .and_then(|recs| recs.iter().find_map(|r| scan_msg_id(&r["event"]))),
                                            _ => None,
                                        };
                                    }
                                    if smoke_scan
                                        && let Some(kind) = turn_end_kind(&inner)
                                    {
                                        // cancel 测试的成功判据反转：aborted 家族正是要验证的终局
                                        //（completed 说明 cancel 没赶上——测试失败但非产品缺陷）。
                                        let code = if smoke_cancelled {
                                            if kind.starts_with("abort") || kind == "interrupted" { 0 } else { 1 }
                                        } else if kind == "completed" {
                                            0
                                        } else {
                                            1
                                        };
                                        // DSH_SHELL_SMOKE_FEEDBACK：live 会话实证 messageFeedback/put——
                                        // 裁决「write-handle 拒锁是架构 blocker 还是残留租约假象」。
                                        // 探针在 archive 前：归档后会话转 cold，结论会被污染。
                                        if std::env::var("DSH_SHELL_SMOKE_FEEDBACK").is_ok_and(|v| v != "0") {
                                            match &smoke_msg_id {
                                                Some(mid) => {
                                                    let req = json!({"sessionId": session_id, "messageId": mid, "rating": "positive", "ifVersion": Value::Null});
                                                    match rpc(port, &cookie, "messageFeedback/put", json!({"args": {"request": req}})) {
                                                        Ok(v) => {
                                                            let ver = v.get("value").and_then(|x| x.get("version")).and_then(Value::as_str).unwrap_or("?");
                                                            eprintln!("[dsh-shell] smoke: feedback put OK version={ver}");
                                                            match rpc(port, &cookie, "messageFeedback/list", json!({"args": {"request": {"sessionId": session_id}}})) {
                                                                Ok(lv) => {
                                                                    let echo = lv.to_string().contains(mid.as_str());
                                                                    eprintln!("[dsh-shell] smoke: feedback list echo={echo}");
                                                                    if !echo {
                                                                        smoke_exit(&host, &mut capture, 1, "feedback list 未回显 put 的消息");
                                                                    }
                                                                }
                                                                Err(e) => smoke_exit(&host, &mut capture, 1, &format!("feedback list 失败: {e}")),
                                                            }
                                                        }
                                                        Err(e) => {
                                                            smoke_exit(&host, &mut capture, 1, &format!("feedback put 拒绝: {e}"));
                                                        }
                                                    }
                                                }
                                                None => smoke_exit(&host, &mut capture, 1, "帧流中未捕获 assistant message id"),
                                            }
                                        }
                                        // DSH_SHELL_SMOKE_ARCHIVE：turn 完结（无活动——host 对活跃
                                        // 会话的归档会拒 session-active）后归档本会话并断言响应全集
                                        // 包含它，端到端验证 archiveSession RPC 形状。
                                        if code == 0
                                            && std::env::var("DSH_SHELL_SMOKE_ARCHIVE").is_ok_and(|v| v != "0")
                                        {
                                            match archive_session(port, &cookie, &session_id, false) {
                                                Ok(ids) if ids.iter().any(|i| i == &session_id) => {
                                                    eprintln!("[dsh-shell] smoke: archive verified — set size {}", ids.len());
                                                }
                                                Ok(ids) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("archive 响应全集（{} 项）不含本会话", ids.len()));
                                                }
                                                Err(e) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("archive RPC 失败: {e}"));
                                                }
                                            }
                                        }
                                        // DSH_SHELL_SMOKE_RENAME：turn 完结后重命名并断言回值 title
                                        // 一致——端到端验证 rename RPC 请求/响应双形状。
                                        if code == 0
                                            && std::env::var("DSH_SHELL_SMOKE_RENAME").is_ok_and(|v| v != "0")
                                        {
                                            match rename_session(port, &cookie, &session_id, "smoke 重命名验证") {
                                                Ok(title) if title == "smoke 重命名验证" => {
                                                    eprintln!("[dsh-shell] smoke: rename verified — authoritative title echoed");
                                                }
                                                Ok(title) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("rename 回值 title 不符: {title:?}"));
                                                }
                                                Err(e) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("rename RPC 失败: {e}"));
                                                }
                                            }
                                        }
                                        // DSH_SHELL_SMOKE_SEARCH：turn 终结（任意 kind）后搜 prompt 里的
                                        // 独特词，断言本会话在结果集。用户 prompt 无论 turn 成败都落
                                        // 会话日志，故不设 code==0 门槛——搜索模式下搜索裁决即终局
                                        // （混合 home 验证：LLM 认证不可移植但日志索引链完整）。
                                        if let Ok(q) = std::env::var("DSH_SHELL_SMOKE_SEARCH")
                                            && !q.is_empty() && q != "0"
                                        {
                                            match search_sessions(port, &cookie, &q) {
                                                Ok((items, _)) if items.iter().any(|(id, _)| id == &session_id) => {
                                                    smoke_exit(&host, &mut capture, 0, &format!("search verified — self in {} hits (turn kind={kind})", items.len()));
                                                }
                                                Ok((items, _)) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("search 结果（{} 项）不含本会话", items.len()));
                                                }
                                                Err(e) => {
                                                    smoke_exit(&host, &mut capture, 1, &format!("search RPC 失败: {e}"));
                                                }
                                            }
                                        }
                                        smoke_exit(&host, &mut capture, code, &format!("turn/end reason.kind={kind}"));
                                    }
                                    send(&ui, &waker, NetEvent::FollowItem { session_id, value: inner })
                                }
                                StreamKind::End => {
                                    send(&ui, &waker, NetEvent::FollowEnd { session_id })
                                }
                                StreamKind::Error => {
                                    send(&ui, &waker, NetEvent::FollowError {
                                        session_id,
                                        error: extract_stream_error(&inner, 300),
                                    })
                                }
                            }
                        } else if let Some((watch_sid, watch_path)) = live.file_watch_sids.get(&ev.stream_id).cloned() {
                            if ev.kind == StreamKind::Item
                                && inner.get("kind").and_then(Value::as_str) == Some("change")
                            {
                                let ch = inner.get("change").unwrap_or(&Value::Null);
                                let abs = ch.get("absolutePath").and_then(Value::as_str).unwrap_or("").to_string();
                                let ver = ch.get("version").and_then(Value::as_str).map(str::to_string);
                                let absent = ch.get("absent").and_then(Value::as_bool) == Some(true);
                                send(&ui, &waker, NetEvent::WorkspaceFileChanged {
                                    session_id: watch_sid,
                                    path: watch_path,
                                    absolute_path: abs,
                                    version: ver,
                                    absent,
                                });
                            }
                        } else if let Some(term_id) = live.terminal_attach_streams.get(&ev.stream_id).cloned() {
                            match ev.kind {
                                StreamKind::Item => {
                                    if let Some(frame) = parse_terminal_frame_item(&inner) {
                                        send(&ui, &waker, NetEvent::TerminalFrame { id: term_id, frame });
                                    }
                                }
                                StreamKind::End => {
                                    live.terminal_attach_streams.remove(&ev.stream_id);
                                    live.terminal_attach_seq.remove(&term_id);
                                    send(&ui, &waker, NetEvent::TerminalFrame {
                                        id: term_id,
                                        frame: TerminalFrameKind::Closed(None),
                                    });
                                }
                                StreamKind::Error => {
                                    live.terminal_attach_streams.remove(&ev.stream_id);
                                    live.terminal_attach_seq.remove(&term_id);
                                    send(&ui, &waker, NetEvent::TerminalFrame {
                                        id: term_id,
                                        frame: TerminalFrameKind::Closed(Some(extract_stream_error(&inner, 240))),
                                    });
                                }
                            }
                        } else if let Some(sub_id) = live.subagent_follow_sids.get(&ev.stream_id).cloned() {
                            match ev.kind {
                                StreamKind::Item => send(&ui, &waker, NetEvent::SubagentFollowItem {
                                    subagent_id: sub_id,
                                    value: inner,
                                }),
                                StreamKind::Error => send(&ui, &waker, NetEvent::SubagentFollowError {
                                    subagent_id: sub_id,
                                    error: extract_stream_error(&inner, 240),
                                }),
                                StreamKind::End => {}
                            }
                        }
                        // 不再跟踪的旧 follow 流的尾帧：丢掉。
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        // 命令入队和 mux 帧都会 unpark。100ms 只留给重连和 smoke 定时器。
                        std::thread::park_timeout(Duration::from_millis(100));
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        death = Some("channel disconnected without terminal event".into());
                    }
                }
            } else {
                // Dead 时同样停在 park 上，命令进来立刻醒来。50ms 是重连检查的上限。
                std::thread::park_timeout(Duration::from_millis(50));
            }
        }

        // ── 统一死亡转移：drop 连接（写线程 disconnect 退出→socket shutdown→读线程
        // 退出，工单 B 卫生保证无泄漏）、clientId 作废、UI 转降级态、重连排起。
        if let Some(reason) = death {
            let prev = std::mem::replace(
                &mut mux_conn,
                MuxConn::Dead { attempt: 0, next_attempt: Instant::now() + backoff(0) },
            );
            if let MuxConn::Live(live) = prev {
                drop(live);
            }
            ws_items.clear();
            client_id.clear();
            eprintln!("[dsh-shell] net: mux died — {reason}；自动重连已排起");
            send(&ui, &waker, NetEvent::MuxDied { reason });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_roster_full_shape() {
        // schema 实证：dsh-jobs/view.d.ts JobView——五态 status + progress/detail 可缺。
        let frame = json!({"type":"rows","jobs":[
            {"id":"bash-1","kind":"bash","label":"npm test","status":"running","progress":"3/10"},
            {"id":"subagent-2","kind":"subagent","label":"explore repo","status":"completed","detail":"exit code: 0"},
            {"id":"bash-3","kind":"bash","label":"build","status":"failed","detail":"exit code: 3"}
        ]});
        let jobs = JobInfo::parse_roster(&frame);
        assert_eq!(jobs.len(), 3);
        assert_eq!(jobs[0].id, "bash-1");
        assert_eq!(jobs[0].progress.as_deref(), Some("3/10"));
        assert_eq!(jobs[1].detail.as_deref(), Some("exit code: 0"));
        assert_eq!(jobs[2].status, "failed");
    }

    #[test]
    fn parse_roster_tolerates_missing_and_empty() {
        // 整集替换空帧 = 无任务信号；schema 外字段/缺失键不 panic。
        assert!(JobInfo::parse_roster(&json!({"type":"rows","jobs":[]})).is_empty());
        assert!(JobInfo::parse_roster(&json!({"type":"rows"})).is_empty());
        let j = JobInfo::parse_roster(&json!({"jobs":[{"id":"x-1"}]}));
        assert_eq!(j.len(), 1);
        assert_eq!(j[0].status, "running");
        assert!(j[0].label.is_empty());
    }

    #[test]
    fn parse_multipart_binary_rpc_extracts_metadata_and_bytes() {
        let boundary = "----dshBoundaryTest";
        let meta = r#"{"type":"server-response","rpcId":"r1","result":{"ok":true,"value":{"offset":0,"data":null,"eof":true,"absolutePath":"/tmp/a.png","version":"v1","bytes":4}},"attachments":[{"path":["data"],"codec":"bytes","part":"bytes-0"}]}"#;
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\r\n{meta}\r\n").as_bytes());
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"bytes-0\"\r\n\r\n").as_bytes());
        body.extend_from_slice(&[0x89, b'P', b'N', b'G']);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let (val, bytes) = parse_multipart_binary_rpc("multipart/form-data; boundary=----dshBoundaryTest", &body).unwrap();
        assert_eq!(val["absolutePath"], "/tmp/a.png");
        assert_eq!(val["version"], "v1");
        assert_eq!(bytes, vec![0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn resolve_localized_text_prefers_zh_then_en() {
        assert_eq!(resolve_localized_text(Some(&json!("plain"))), "plain");
        assert_eq!(resolve_localized_text(Some(&json!({"en": "Hello", "zh": "你好"}))), "你好");
        assert_eq!(resolve_localized_text(Some(&json!({"en": "Fallback", "zh-CN": "简体"}))), "简体");
        assert_eq!(resolve_localized_text(Some(&json!({"en": "OnlyEn"}))), "OnlyEn");
        assert_eq!(
            resolve_localized_text_for(Some(&json!({"en": "Hello", "zh": "你好"})), "en-US"),
            "Hello"
        );
        assert_eq!(
            resolve_localized_text_for(Some(&json!({"zh-CN": "仅中文"})), "en-US"),
            "仅中文"
        );
        assert_eq!(resolve_localized_text(None), "");
    }

    #[test]
    fn parse_schedule_catalog_handles_all_kinds() {
        let raw = json!([
            {
                "id": "sch-1",
                "sessionId": "sess-a",
                "kind": "daily",
                "title": "每日早报",
                "prompt": "汇总昨日工作",
                "time": "09:30",
                "timeZone": "Asia/Shanghai",
                "scheduledAt": "2026-12-02T09:30:00+08:00",
                "status": "active"
            },
            {
                "id": "sch-2",
                "sessionId": "sess-b",
                "kind": "every",
                "title": "轮询状态",
                "prompt": "检查构建",
                "everySeconds": 1800,
                "scheduledAt": "2026-12-01T21:00:00+08:00",
                "status": "inactive"
            }
        ]);
        let items = parse_schedule_catalog(&raw);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, "daily");
        assert_eq!(items[0].time, "09:30");
        assert_eq!(items[0].status, "active");
        assert_eq!(items[1].every_seconds, Some(1800));
        assert_eq!(items[1].status, "inactive");

        let modern = json!([
            {
                "id": "sch-target",
                "target": { "kind": "session", "sessionId": "sess-target" },
                "kind": "rrule",
                "rrule": "FREQ=WEEKLY;BYDAY=MO,FR",
                "updatedAt": "2026-12-03T10:00:00Z",
                "status": "paused"
            },
            {
                "id": "sch-delivery",
                "target": { "kind": "isolated-session" },
                "kind": "every",
                "everySeconds": 90,
                "lastDelivery": {
                    "targetSessionId": "sess-delivered",
                    "status": "succeeded"
                },
                "status": "active"
            }
        ]);
        let parsed = parse_schedule_catalog(&modern);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].session_id, "sess-target");
        assert_eq!(parsed[0].target_kind, "session");
        assert_eq!(parsed[0].rrule, "FREQ=WEEKLY;BYDAY=MO,FR");
        assert_eq!(parsed[0].updated_at.as_deref(), Some("2026-12-03T10:00:00Z"));
        assert_eq!(parsed[0].status, "paused");
        assert_eq!(parsed[1].session_id, "sess-delivered");
        assert_eq!(parsed[1].target_kind, "isolated-session");
    }

    #[test]
    fn dir_picker_list_local_lists_temp_dir() {
        let tmp = std::env::temp_dir().join("dsh-dirpicker-unit-test");
        let sub = tmp.join("alpha-dir");
        let _ = std::fs::create_dir_all(&sub);
        let listing = dir_picker_list_local(tmp.to_str()).unwrap();
        assert!(!listing.crumbs.is_empty());
        assert!(listing.entries.iter().any(|e| e.name == "alpha-dir" && !e.hidden));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn credential_ref_validation_and_derivation() {
        assert!(is_valid_credential_ref("DEEPSEEK_API_KEY"));
        assert!(is_valid_credential_ref("_LOCAL_1"));
        assert!(!is_valid_credential_ref(""));
        assert!(!is_valid_credential_ref("web-search-deepseek"));
        assert!(!is_valid_credential_ref("llm/deepseek"));
        assert!(!is_valid_credential_ref("llm:key.name"));
        assert!(!is_valid_credential_ref("9_DIGIT"));

        assert_eq!(derive_key_ref("deepseek"), "DEEPSEEK_API_KEY");
        assert_eq!(derive_key_ref("minimax-cn"), "MINIMAX_CN_API_KEY");
        assert_eq!(derive_key_ref("xiaomi-token-plan-cn"), "XIAOMI_TOKEN_PLAN_CN_API_KEY");
    }

    #[test]
    fn schedule_expected_strips_catalog_only_keys() {
        let stripped = strip_schedule_expected_fields(&json!({
            "id": "sch-1",
            "sessionId": "sess-a",
            "kind": "daily",
            "title": "t",
            "prompt": "p",
            "status": "active",
            "lastDelivery": {"messageId": "m1"}
        }));
        assert!(stripped.get("id").is_some());
        assert!(stripped.get("sessionId").is_none());
        assert!(stripped.get("status").is_none());
        assert!(stripped.get("lastDelivery").is_none());
    }

    #[test]
    fn parse_account_wallets_parses_all_currencies() {
        let raw = json!([
            {"currency": "CNY", "balance": "57.749"},
            {"currency": "USD", "balance": "12.500"}
        ]);
        let wallets = parse_account_wallets(raw.as_array());
        assert_eq!(
            wallets,
            vec![
                AccountWalletDto { currency: "CNY".into(), balance: "57.74".into() },
                AccountWalletDto { currency: "USD".into(), balance: "12.50".into() },
            ]
        );
    }

    #[test]
    fn parse_session_list_distinguishes_fork_vs_subagent_via_origin() {
        let raw = json!({
            "items": [
                {
                    "sessionId": "fork-1",
                    "parentSessionId": "root-1",
                    "updatedAt": 1000,
                    "title": "Forked branch"
                },
                {
                    "sessionId": "sub-1",
                    "parentSessionId": "root-1",
                    "origin": "subagent",
                    "updatedAt": 2000,
                    "title": "Explorer subagent"
                }
            ]
        });
        let sessions = parse_session_list(&raw);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].parent_id, "root-1");
        assert!(!sessions[0].is_subagent());
        assert_eq!(sessions[1].parent_id, "root-1");
        assert!(sessions[1].is_subagent());
    }

    #[test]
    fn follow_request_payload_opts_into_assistant_stream() {
        let root_req = follow_request_payload("sess-1", None);
        assert_eq!(root_req["args"]["request"]["assistantStream"], json!(true));
        assert_eq!(root_req["args"]["request"]["address"]["kind"], "session");
        assert_eq!(root_req["args"]["request"]["maxMessages"], json!(500));
        assert_eq!(
            root_req["args"]["request"]["turnWindow"]["minMessages"],
            json!(50)
        );
        assert_eq!(
            root_req["args"]["request"]["turnWindow"]["minTurns"],
            json!(2)
        );

        let sub_req = follow_request_payload("sub-1", Some("sess-1"));
        assert_eq!(sub_req["args"]["request"]["assistantStream"], json!(true));
        assert_eq!(sub_req["args"]["request"]["address"]["kind"], "subagent");
    }

    #[test]
    fn workspace_files_read_payload_enforces_one_based_offset() {
        let p0 = workspace_files_read_payload("s1", "README.md", Some(0), Some(2000));
        assert_eq!(p0["args"]["range"]["offset"], json!(1));
        assert_eq!(p0["args"]["range"]["limit"], json!(2000));

        let p2 = workspace_files_read_payload("s1", "README.md", Some(2001), Some(500));
        assert_eq!(p2["args"]["range"]["offset"], json!(2001));
    }

    #[test]
    fn parse_terminal_info_strips_windows_exe_dir_prefix() {
        let info = parse_terminal_info(&json!({
            "id": "term-1",
            "title": "C:\\WINDOWS\\system32\\cmd.exe",
            "cwd": "C:\\work",
            "cols": 80,
            "rows": 24,
            "state": "running"
        }))
        .unwrap();
        assert_eq!(info.title, "cmd.exe");
    }

    #[test]
    fn extract_stream_error_prefers_structured_message_over_truncated_json() {
        let long_msg = format!(
            "session \"s-1\" contains event type \"job/registered\" (seq 46) unknown to this harness ({})",
            "x".repeat(320)
        );
        let frame = json!({
            "type": "error",
            "streamId": "s9",
            "error": {
                "code": "gateway/internal",
                "message": long_msg,
            }
        });
        let extracted = extract_stream_error(&frame, 300);
        assert!(extracted.starts_with("session \"s-1\" contains event type \"job/registered\""));
        assert!(!extracted.starts_with('{'));
        assert_eq!(extracted.chars().count(), 300);

        let fallback = json!({"unexpected": 123});
        assert_eq!(extract_stream_error(&fallback, 300), "{\"unexpected\":123}");
    }

    #[test]
    fn resolve_dsh_bin_with_prefers_override_then_payload_then_repo_then_global() {
        let tmp = std::env::temp_dir().join(format!("dsh-bin-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let fake_repo = tmp.join("repo-bin.js");
        let fake_env = tmp.join("env-bin.js");
        let fake_payload = tmp.join("payload-bin.js");
        let fake_appdata = tmp.join("appdata");
        let fake_global = fake_appdata
            .join("npm")
            .join("node_modules")
            .join("@deepseek-ai")
            .join("dsh")
            .join("lib")
            .join("bin.js");
        std::fs::create_dir_all(fake_global.parent().unwrap()).unwrap();
        std::fs::write(&fake_global, "// global").unwrap();

        let missing = tmp.join("missing.js");
        assert_eq!(
            resolve_dsh_bin_with(
                None,
                None,
                &missing.to_string_lossy(),
                Some(&fake_appdata.to_string_lossy())
            ),
            fake_global.to_string_lossy().replace('\\', "/")
        );

        std::fs::write(&fake_repo, "// repo").unwrap();
        assert_eq!(
            resolve_dsh_bin_with(
                None,
                None,
                &fake_repo.to_string_lossy(),
                Some(&fake_appdata.to_string_lossy())
            ),
            fake_repo.to_string_lossy()
        );

        // 产物优先于 repo 树；产物路径不存在时回落到 repo。
        std::fs::write(&fake_payload, "// payload").unwrap();
        assert_eq!(
            resolve_dsh_bin_with(
                None,
                Some(&fake_payload.to_string_lossy()),
                &fake_repo.to_string_lossy(),
                Some(&fake_appdata.to_string_lossy())
            ),
            fake_payload.to_string_lossy()
        );
        assert_eq!(
            resolve_dsh_bin_with(
                None,
                Some(&missing.to_string_lossy()),
                &fake_repo.to_string_lossy(),
                Some(&fake_appdata.to_string_lossy())
            ),
            fake_repo.to_string_lossy()
        );

        // 显式覆盖仍然最高。
        std::fs::write(&fake_env, "// env").unwrap();
        assert_eq!(
            resolve_dsh_bin_with(
                Some(&fake_env.to_string_lossy()),
                Some(&fake_payload.to_string_lossy()),
                &fake_repo.to_string_lossy(),
                Some(&fake_appdata.to_string_lossy())
            ),
            fake_env.to_string_lossy()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_desktop_boot_js_with_prefers_override_then_payload_then_repo() {
        let tmp = std::env::temp_dir().join(format!("dsh-boot-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let repo_boot = tmp.join("repo-boot.mjs");
        let payload_boot = tmp.join("payload-boot.mjs");
        let env_boot = tmp.join("env-boot.mjs");
        let missing = tmp.join("missing.mjs");
        std::fs::write(&repo_boot, "// repo").unwrap();

        assert_eq!(
            resolve_desktop_boot_js_with(None, None, &repo_boot.to_string_lossy()),
            repo_boot.to_string_lossy()
        );

        std::fs::write(&payload_boot, "// payload").unwrap();
        assert_eq!(
            resolve_desktop_boot_js_with(
                None,
                Some(&payload_boot.to_string_lossy()),
                &repo_boot.to_string_lossy()
            ),
            payload_boot.to_string_lossy()
        );
        assert_eq!(
            resolve_desktop_boot_js_with(
                None,
                Some(&missing.to_string_lossy()),
                &repo_boot.to_string_lossy()
            ),
            repo_boot.to_string_lossy()
        );

        std::fs::write(&env_boot, "// env").unwrap();
        assert_eq!(
            resolve_desktop_boot_js_with(
                Some(&env_boot.to_string_lossy()),
                Some(&payload_boot.to_string_lossy()),
                &repo_boot.to_string_lossy()
            ),
            env_boot.to_string_lossy()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn payload_paths_match_pack_rune_layout() {
        let app = std::path::Path::new("C:/dist/app");
        let bin = payload_dsh_bin(app).to_string_lossy().replace('\\', "/");
        assert!(
            bin.ends_with("app/node_modules/@deepseek-ai/dsh/lib/bin.js"),
            "{bin}"
        );
        let boot = payload_desktop_boot_js(app)
            .to_string_lossy()
            .replace('\\', "/");
        assert!(boot.ends_with("app/boot-desktop-profile.mjs"), "{boot}");
        let node = payload_node_exe(app).to_string_lossy().replace('\\', "/");
        let expected = if cfg!(windows) {
            "dist/app/../node/node.exe"
        } else {
            "dist/app/../node/bin/node"
        };
        assert!(node.ends_with(expected), "{node}");
    }

    #[test]
    fn resolve_spawn_plan_prefers_env_then_desktop_then_web() {
        assert_eq!(
            resolve_spawn_plan_with(None, true, true, "/dsh/bin.js", "/dsh/boot-desktop.mjs"),
            ("/dsh/boot-desktop.mjs".into(), "desktop".into())
        );
        assert_eq!(
            resolve_spawn_plan_with(Some("web"), true, true, "/dsh/bin.js", "/dsh/boot-desktop.mjs"),
            ("/dsh/bin.js".into(), "web".into())
        );
        assert_eq!(
            resolve_spawn_plan_with(None, false, true, "/dsh/bin.js", "/dsh/boot-desktop.mjs"),
            ("/dsh/bin.js".into(), "web".into())
        );
        assert_eq!(
            resolve_spawn_plan_with(None, true, false, "/dsh/bin.js", "/dsh/boot-desktop.mjs"),
            ("/dsh/bin.js".into(), "web".into())
        );
    }

    #[test]
    fn parse_meter_quota_value_preserves_non_ok_states() {
        let nc = parse_meter_quota_value(&json!({
            "status": "no-credential",
            "setupFamily": "stepfun",
            "message": "No console cookie yet"
        })).unwrap();
        assert_eq!(nc.status, "no-credential");
        assert_eq!(nc.setup_family.as_deref(), Some("stepfun"));

        let err = parse_meter_quota_value(&json!({
            "status": "error",
            "provider": "minimax-cn",
            "message": "timeout"
        })).unwrap();
        assert_eq!(err.status, "error");
        assert_eq!(err.message.as_deref(), Some("timeout"));

        assert!(parse_meter_quota_value(&json!({ "status": "unsupported" })).is_none());
    }

    #[test]
    fn passive_goal_get_writer_held_never_emits_error_toast() {
        let ev = classify_goal_error(
            "session-044991c1",
            true,
            "goals/get: rpc session/writer-held: session is already owned by an active write handle".into(),
        );
        assert!(matches!(
            ev,
            Some(NetEvent::GoalActivation { session_id, active: false }) if session_id == "session-044991c1"
        ));

        let other = classify_goal_error("session-1", true, "goals/get: rpc internal".into());
        assert!(other.is_none());

        let write_err = classify_goal_error(
            "session-044991c1",
            false,
            "goals/edit: rpc session/writer-held".into(),
        );
        assert!(matches!(
            write_err,
            Some(NetEvent::GoalActionResult { session_id, result: Err(_) }) if session_id == "session-044991c1"
        ));
    }

    #[test]
    fn terminal_attach_wire_shapes_match_upstream() {
        let p = terminal_attach_payload("sess-1", "term-1");
        assert_eq!(p, json!({"args": {"agentId": "sess-1", "id": "term-1"}}));
        assert!(p["args"].get("attachmentId").is_none());

        assert_eq!(
            terminal_write_item(1, "pwd\r"),
            json!({"type": "write", "sequence": 1, "data": "pwd\r", "typed": true})
        );
        assert_eq!(
            terminal_resize_item(2, 120, 40),
            json!({"type": "resize", "sequence": 2, "cols": 120, "rows": 40})
        );

        let info = parse_terminal_info(&json!({
            "id": "term-1",
            "title": "C:\\WINDOWS\\system32\\cmd.exe",
            "shell": {"path": "cmd.exe", "args": [], "name": "cmd.exe"},
            "cwd": "C:\\proj",
            "cols": 100,
            "rows": 30,
            "state": "running",
            "origin": "user",
            "control": "user",
            "sandboxMode": "workspace-write"
        }))
        .expect("WebTerminalInfo");
        assert_eq!(info.title, "cmd.exe");
        assert_eq!(info.origin.as_deref(), Some("user"));
        assert_eq!(info.control.as_deref(), Some("user"));
        assert_eq!(info.sandbox_mode.as_deref(), Some("workspace-write"));

        let snap = parse_terminal_frame_item(&json!({
            "type": "snapshot",
            "sequence": 12,
            "screen": "ready>",
            "writable": true,
            "info": {
                "id": "term-1",
                "title": "cmd.exe",
                "cwd": ".",
                "cols": 100,
                "rows": 30,
                "state": "running",
                "origin": "user",
                "control": "user"
            }
        }));
        assert!(matches!(
            snap,
            Some(TerminalFrameKind::Snapshot { sequence: 12, writable: true, .. })
        ));

        let ack = parse_terminal_frame_item(&json!({
            "type": "ack",
            "sequence": 3,
            "refusal": "read-only"
        }));
        assert!(matches!(
            ack,
            Some(TerminalFrameKind::Ack { sequence: 3, refusal: Some(ref r) }) if r == "read-only"
        ));

        let chunks = terminal_write_chunks("你好世界abcdef", 6);
        assert_eq!(chunks.concat(), "你好世界abcdef");
        assert!(chunks.iter().all(|c| !c.is_empty()));
    }

    #[test]
    fn extract_part_name_ignores_filename_prefix() {
        let headers = "Content-Disposition: form-data; filename=\"blob\"; name=\"bytes-0\"";
        assert_eq!(extract_part_name(headers).as_deref(), Some("bytes-0"));
    }

    #[test]
    fn parked_net_thread_sees_a_command_without_waiting_out_the_poll() {
        let (tx, rx) = mpsc::channel::<std::time::Instant>();
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<u128>();
        let worker = std::thread::spawn(move || {
            bind_net_thread();
            ready_tx.send(()).expect("ready");
            std::thread::park_timeout(Duration::from_millis(500));
            let t0 = rx.recv_timeout(Duration::from_millis(50)).expect("command missing after wake");
            done_tx.send(t0.elapsed().as_micros()).expect("done");
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).expect("worker did not arm");
        std::thread::sleep(Duration::from_millis(20));
        let t0 = std::time::Instant::now();
        tx.send(t0).unwrap();
        wake_net();
        let us = done_rx.recv_timeout(Duration::from_secs(2)).expect("net thread did not wake");
        worker.join().unwrap();
        assert!(us < 30_000, "command sat for {us}us; the poll is still in front of it");
    }

    #[test]
    fn ui_http_returns_to_the_caller_and_keeps_click_order() {
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        dispatch_ui(|| {});
        std::thread::sleep(Duration::from_millis(20));
        let started = std::time::Instant::now();
        let first = std::sync::Arc::clone(&log);
        dispatch_ui(move || {
            std::thread::sleep(Duration::from_millis(60));
            first.lock().expect("log").push(1);
        });
        assert!(started.elapsed() < Duration::from_millis(30), "HTTP lane blocked the caller");
        let second = std::sync::Arc::clone(&log);
        dispatch_ui(move || {
            second.lock().expect("log").push(2);
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline && log.lock().expect("log").len() < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(log.lock().expect("log").as_slice(), &[1, 2]);
    }
}
