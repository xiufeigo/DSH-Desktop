//! dsh-shell — DeepSeek Harness 的 Rune 原生桌面客户端，round-2 UX。
//! 后台线程起 host sidecar（真实 home）→ 认证 → mux + $events → session/list；
//! 会话时间线由 session/follow 事件流折叠而成；底部 composer 回车提交 prompt。
//! round-2：审批 waterfall 交互卡片、工作指示动画、工具结果合并、稳定行 key、
//! 顶部自动/手动分页（session/page）。
//! 运行：cargo run -p dsh-shell；快照：-- --snap slice.png [--scene demo]；
//! 冒烟：DSH_SHELL_SMOKE=1 或 -- --smoke（自动建会话 + 罐头 prompt）。
//! 冒烟覆盖：DSH_SHELL_SMOKE_PROMPT / DSH_SHELL_SMOKE_MODEL=provider/model /
//! DSH_SHELL_SMOKE_ANSWER=approve|deny（waterfall 到达即按按钮同路径自动应答）。

#![forbid(unsafe_code)]

mod net;

use net::{Cmd, CommandOutcome, NetEvent, SessionInfo};
use serde_json::json;
use dsh_session::reduce;
use dsh_session::reduce::{ApprovalInfo, RowKind, Timeline};
use rune::tok::{self, type_};
use rune::{
    App, AppSpec, Color, Cx, El, ScrollSpec, TextEdit, Tx, Waker, col, el, row, spacer, text,
    text_input,
};
use rune_kit::{Dialog, Kit, Markdown, MarkdownStyle, Select};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Conn {
    Booting,
    Ready(u16),
    /// host 在但 mux 死亡，net 层自动重连中（重连后 follow 快照权威重同步）。
    Reconnecting(u16),
    Failed(String),
}

/// 一个进行中的 waterfall 审批请求（$events 流下行帧的 UI 侧投影）。
/// 交互回答需要 eventId + clientId（后者留在 net 层）；卡片展示数据全在这里。
#[derive(Debug, Clone)]
struct Waterfall {
    event_id: String,
    /// waterfall 帧的 agentId——实证等于 session id。
    session_id: String,
    call_id: Option<String>,
    /// 卡片正文：displayReason.zh → displayReason.en → reason（实证三键链）。
    display: String,
    /// 我们已发送的回答：Some(true)=批准 / Some(false)=拒绝；None=未答。
    answered: Option<bool>,
    /// 应答 RPC 失败时的原因（按钮恢复可用，卡片提示）。
    answer_error: Option<String>,
}

/// user-questions waterfall 的单个问题（host dsh-user-questions questionSchema 形状）。
#[derive(Debug, Clone)]
struct Question {
    id: String,
    question: String,
    header: Option<String>,
    detail: Option<String>,
    /// (label, description?) 选项对；空数组 = 纯文本回答题。
    options: Vec<(String, Option<String>)>,
    multi_select: bool,
}

/// 一个进行中的 user-questions waterfall 卡片。与审批不同：waterfall 请求里
/// 没有 callId（host ask() 只传 {questions,agent?,signal}），无法可靠关联
/// 时间线行——渲染为 composer 上方的独立卡片区，按 eventId 管理生命周期。
#[derive(Debug)]
struct QuestionCard {
    event_id: String,
    /// waterfall 帧的 agentId（同审批，实证等于 session id）。
    session_id: String,
    questions: Vec<Question>,
    /// 与 questions 同索引的作答状态：已选 label 集。
    selections: Vec<Vec<String>>,
    /// 与 questions 同索引的自定义文本输入（"Other" 自由文本路径）。
    customs: Vec<TextEdit>,
    submitted: bool,
    answer_error: Option<String>,
}

struct State {
    input: TextEdit,
    conn: Conn,
    sessions: Vec<SessionInfo>,
    selected: Option<String>,
    timeline: Timeline,
    global_events: u64,
    host: Option<net::SharedHost>,
    smoke: bool,
    ui_rx: mpsc::Receiver<NetEvent>,
    ui_tx: mpsc::Sender<NetEvent>,
    cmd_tx: mpsc::Sender<Cmd>,
    cmd_rx: Option<mpsc::Receiver<Cmd>>,
    /// 进行中的 waterfall（eventId 索引扫描即可，同时挂起的审批个位数）。
    waterfalls: Vec<Waterfall>,
    /// 进行中的 user-questions 卡片（同 waterfall 生命周期：连接死即作废）。
    question_cards: Vec<QuestionCard>,
    /// 已移除卡片的编辑孤儿接收槽（on_edit 必须返回 &mut TextEdit，无处可写时落这里）。
    orphan_edit: TextEdit,
    /// smoke 自动应答：approve=true / deny=false（DSH_SHELL_SMOKE_ANSWER）。
    smoke_answer: Option<bool>,
    /// 工作指示动画节拍（poll 按 clock 推进）。
    tick: u64,
    /// 时间线滚动位置（on_scroll_offset 只能写 live/Cell，poll 读它驱动分页）。
    scroll_off: Rc<Cell<f32>>,
    /// 内容滚动上限：0 表示内容未溢出——此时不自动分页（避免无意义全量加载）。
    scroll_max: Rc<Cell<f32>>,
    /// 分页状态机：loading 防重入，anchor 用于 prepend 后保持视口，exhausted 防空页死循环。
    page_loading: bool,
    page_anchor: Option<u64>,
    page_exhausted: bool,
    /// smoke 自动翻页剩余次数（DSH_SHELL_SMOKE_PAGE=<n>）：snapshot hasMore 时自动
    /// 触发 load_older，端到端验证翻页链路；0 = 不自动。
    smoke_pages_left: u8,
    /// modelCatalog 的 UI 投影：mux 连通后到达（重连重查覆盖）。
    catalog: Option<net::CatalogInfo>,
    /// 模型选择下拉的开合（Select widget 的 open 归 app 所有）。
    model_open: bool,
    /// 归档会话全集（workspace/follow baseline / archive 响应同语义替换）。
    archived: std::collections::BTreeSet<String>,
    /// 行内二段确认的待归档会话 id（一点 ✕ armed，二点确认执行）。
    archive_armed: Option<String>,
    /// 展开的工具行 id 集（row.id 键控——重同步换行 id 自然失效收起，语义正确）。
    expanded_tools: std::collections::BTreeSet<u64>,
    /// messageFeedback 归属态：messageId → (rating, version)——uuid 全局唯一，
    /// 跨会话不串（无需按会话分桶）；version 是乐观并发键（改评/撤销必带）。
    feedback: std::collections::HashMap<String, (String, String)>,
    /// 重命名中的 workspace id（组头行内编辑态）——与会话重命名复用
    /// rename_edit 文本模型（二者互斥：同一时刻只开一个编辑态）。
    renaming_ws: Option<String>,
    /// 重命名中的会话 id（行内编辑态）；rename_edit 是其文本模型。
    renaming: Option<String>,
    rename_edit: TextEdit,
    /// 「+ 新会话」的工作目录输入（空 = host 默认 cwd）。
    new_session_cwd: TextEdit,
    /// 侧栏显隐（Ctrl+Alt+B——官方 Collapse sidebar 等价面）。
    sidebar_hidden: bool,
    /// workspace 注册表镜像（workspace/follow 全集上行——net 层维护增量）。
    /// 侧栏分组标题/成员序的权威来源；空=host 无注册 workspace（纯 cwd 回落）。
    workspaces: Vec<net::WorkspaceInfo>,
    /// 收起的 cwd 分组（官方 workspace 树折叠等价面——分组键是 cwd 本体，
    /// 持久化刻意不做：折叠是临时导航态不是偏好）。
    collapsed_groups: std::collections::HashSet<String>,
    /// 归档箱展开态（底部「已归档 (N)」节）。
    archive_bin_open: bool,
    /// 归档元数据缓存：id → (title, updated_at)——archive/unarchive echo 只有
    /// id 集合（wire 实证），标题在归档动作发生时从列表快照留档；持久化到
    /// ~/.dsh/dsh-shell/archive-cache.json 跨重启存活。
    archive_meta: std::collections::HashMap<String, (String, u64)>,
    /// pin 集合（最新 pin 在前——workspace echo/baseline 数组序即排序键）。
    pinned: Vec<String>,
    /// 会话搜索输入框模型；非空且已提交时 search_results 承载结果集。
    search_edit: TextEdit,
    /// 搜索结果 (sessionId, snippet)——Some 时 sidebar 切结果模式；
    /// query 回显做过期守卫（旧查询后到丢弃）。
    search_results: Option<(String, Vec<(String, String)>)>,
    /// composer 历史：已发 prompt（新→旧 push 尾，上限 100 滚动）。
    history: std::collections::VecDeque<String>,
    /// 召回导航位：None = 未在召回；Some(i) = history[i] 正在输入框。
    history_nav: Option<usize>,
    /// 召回开始时输入框的草稿（Down 越过最新条恢复——shell 语义）。
    history_draft: String,
    /// React 兼容层（web GUI 表面）的 token URL——boot/重生时由 net 更新；
    /// None = host 未就绪。按需加载语义：仅用户点击才开浏览器，否则零占用。
    web_url: Option<String>,
    /// 设置面板开关（⚙ 触发，overlay 模态）。
    settings_open: bool,
    /// 文件预览 overlay：(路径, 内容或错误文案, 截断标记)——交付物/文件引用点击的内联预览。
    preview: Option<(String, Result<String, String>, bool)>,
    /// access-mode 菜单开合——composer 权限 chip 的下拉。
    perm_menu_open: bool,
    /// Standard mode 菜单开合 + agent 预设目录缓存（懒拉取）：(id, name, description, isDefault)。
    preset_menu_open: bool,
    /// effort 菜单开合——模型选择器旁的 reasoning 档 chip。
    effort_menu_open: bool,
    /// 编辑器打开菜单（📂▾——官方 More ways to open 等价面）。
    editor_menu_open: bool,
    /// danger-full-access 风险门挂起态：Some(line) = 待确认的 /permission 命令。
    perm_risk_pending: Option<String>,
    agent_presets: Vec<(String, String, String, bool)>,
    agent_presets_fetched: bool,
    /// 兼容层总开关（持久化 %APPDATA%/dsh-shell/settings.json）——关闭时
    /// 打开按钮禁用，提示文案解释 React 插件可能报错。
    compat_enabled: bool,
    /// 本次运行内是否开过浏览器（状态行显示用，不持久化）。
    compat_opened_once: bool,
    /// 当前会话的后台任务花名册（job/list 整集替换帧驱动；空=隐藏条带）。
    jobs: Vec<net::JobInfo>,
    /// 展开观察中的任务 id（None=全部收起——v1 单任务展开）。
    job_expanded: Option<String>,
    /// 任务输出累积尾部（有界滚动——8KB 截头保尾；lossy=retention 丢头标记）。
    job_output: String,
    job_output_lossy: bool,
    /// @ 文件提及：活动 token 文本（含 @，用于过期判定——空串=无活动 token）。
    at_token: String,
    /// 候选结果（path, is_dir）——仅在 at_token 非空时有意义。
    at_candidates: Vec<(String, bool)>,
    /// 主区视图 tab：false=对话 true=轨迹（官方双 tab——轨迹为执行账本视图）。
    view_trajectory: bool,
    /// 轨迹账本折叠的回合集合（boundary 行 id）——官方组头折叠等价面。
    collapsed_turns: std::collections::HashSet<u64>,
    /// 轨迹账本展开全文的行集合——官方单元格展开等价面。
    expanded_traj_rows: std::collections::HashSet<u64>,
    /// 自动化任务页（官方 nav 目的地）：true 时主区换为 jobs 全页视图。
    view_jobs: bool,
    /// 插件页（官方 nav 目的地）：true 时主区换为插件全页视图。
    view_plugins: bool,
    /// chat 视图折叠的回合集合（boundary 行 id）——折叠只隐工具/推理工作行，
    /// 用户/助手消息保持可见（官方 collapse chain 语义）。
    collapsed_chat_turns: std::collections::HashSet<u64>,
    /// 展开全文的推理行集合——官方 thinking 展开等价面。
    expanded_reasoning: std::collections::HashSet<u64>,
    /// 账号投影（侧栏底部用户卡片）——启动时 account/getProfile+getBalance 双查。
    account_name: String,
    account_contact: String,
    account_balance: String,
    /// 设置模态左 nav 当前节（官方五节：账号/通用/模型/内置插件/Agent预设）。
    settings_nav: String,
    /// 组内展开集（官方每组默认显 5 条+「展开其余 N 个会话」链）。
    expanded_groups: std::collections::HashSet<String>,
    /// cwd 输入行开合（默认收——官方侧栏无此常驻物，功能经 ▸ 展开）。
    cwd_input_open: bool,
    /// 系统主题：启动时注册表检测（true=dark）。helper 渲染统一 tok::theme(s.dark)。
    dark: bool,
    /// 待发送图片附件（composer 粘贴捕获）——发送后清空。
    pending_images: Vec<PendingImage>,
    /// 待发送文件附件（📎 选取，字节已入内存——receipt 上传在发送时进行）。
    pending_files: Vec<(String, std::sync::Arc<[u8]>)>,
    /// 排队项编辑态：正在行内编辑的 itemId；queue_edit 是其文本模型。
    queue_editing: Option<String>,
    queue_edit: TextEdit,
    /// 斜杠命令目录缓存：sessionId → (name, description) 列表——自动补全数据源。
    command_catalogs: std::collections::HashMap<String, Vec<(String, String)>>,
    /// skill 目录缓存：与命令同生命周期——合并进斜杠候选（上游 skill 触发符同为 "/"）。
    skill_catalogs: std::collections::HashMap<String, Vec<(String, String)>>,
    /// 已请求过目录的会话（懒加载去重——输入 `/` 才触发，失败不重复打扰）。
    catalog_requested: std::collections::HashSet<String>,
}

fn smoke_enabled() -> bool {
    std::env::var("DSH_SHELL_SMOKE").is_ok_and(|v| v != "0")
        || rune::extra_args().iter().any(|a| a == "--smoke")
}

/// smoke 问题自动应答开关（DSH_SHELL_SMOKE_QA）：question 卡片到达即选
/// 每题第一个选项（无选项题落固定自定义文本）并提交，走与按钮相同的路径。
fn smoke_qa() -> bool {
    std::env::var("DSH_SHELL_SMOKE_QA").is_ok_and(|v| v != "0")
}

fn smoke_answer() -> Option<bool> {
    let v = std::env::var("DSH_SHELL_SMOKE_ANSWER").ok()?;
    match v.as_str() {
        "approve" | "yes" | "allow" | "1" => Some(true),
        "deny" | "no" | "reject" | "0" => Some(false),
        _ => None,
    }
}

impl State {
    fn new() -> State {
        let (ui_tx, ui_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        State {
            input: TextEdit::new(""),
            conn: Conn::Booting,
            sessions: Vec::new(),
            selected: None,
            timeline: Timeline::default(),
            global_events: 0,
            host: None,
            smoke: smoke_enabled(),
            ui_rx,
            ui_tx,
            cmd_tx,
            cmd_rx: Some(cmd_rx),
            waterfalls: Vec::new(),
            question_cards: Vec::new(),
            orphan_edit: TextEdit::new(""),
            smoke_answer: smoke_answer(),
            tick: 0,
            scroll_off: Rc::new(Cell::new(0.0)),
            scroll_max: Rc::new(Cell::new(0.0)),
            page_loading: false,
            page_anchor: None,
            page_exhausted: false,
            smoke_pages_left: std::env::var("DSH_SHELL_SMOKE_PAGE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            catalog: None,
            model_open: false,
            archived: std::collections::BTreeSet::new(),
            archive_armed: None,
            expanded_tools: std::collections::BTreeSet::new(),
            feedback: std::collections::HashMap::new(),
            renaming: None,
            renaming_ws: None,
            rename_edit: TextEdit::default(),
            new_session_cwd: TextEdit::default(),
            sidebar_hidden: false,
            collapsed_groups: std::collections::HashSet::new(),
            workspaces: Vec::new(),
            archive_bin_open: false,
            archive_meta: load_archive_meta(),
            pinned: Vec::new(),
            search_edit: TextEdit::default(),
            search_results: None,
            history: std::collections::VecDeque::new(),
            history_nav: None,
            history_draft: String::new(),
            web_url: None,
            settings_open: false,
            preview: None,
            perm_menu_open: false,
            preset_menu_open: false,
            effort_menu_open: false,
            editor_menu_open: false,
            perm_risk_pending: None,
            agent_presets: Vec::new(),
            agent_presets_fetched: false,
            compat_enabled: load_settings().compat_enabled,
            compat_opened_once: false,
            jobs: Vec::new(),
            job_expanded: None,
            job_output: String::new(),
            job_output_lossy: false,
            at_token: String::new(),
            at_candidates: Vec::new(),
            view_trajectory: false,
            collapsed_turns: std::collections::HashSet::new(),
            expanded_traj_rows: std::collections::HashSet::new(),
            view_jobs: false,
            view_plugins: false,
            collapsed_chat_turns: std::collections::HashSet::new(),
            expanded_reasoning: std::collections::HashSet::new(),
            account_name: String::new(),
            account_contact: String::new(),
            account_balance: String::new(),
            settings_nav: "通用设置".to_string(),
            expanded_groups: std::collections::HashSet::new(),
            cwd_input_open: false,
            dark: system_dark(),
            pending_images: Vec::new(),
            pending_files: Vec::new(),
            queue_editing: None,
            queue_edit: TextEdit::default(),
            command_catalogs: std::collections::HashMap::new(),
            skill_catalogs: std::collections::HashMap::new(),
            catalog_requested: std::collections::HashSet::new(),
        }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// messageFeedback toggle：未评→put；已评同档→delete；已评异档→put 带版本改评。
    /// 乐观并发键来自 feedback 表的 version（put 成功回写、list 恢复）。
    fn toggle_feedback(&mut self, message_id: String, rating: &str) {
        let sid = match self.selected.clone() {
            Some(s) => s,
            None => return,
        };
        match self.feedback.get(&message_id) {
            Some((cur, ver)) if cur == rating => {
                self.send(Cmd::FeedbackDelete { session_id: sid, message_id, version: ver.clone() });
            }
            Some((_, ver)) => {
                self.send(Cmd::FeedbackPut { session_id: sid, message_id, rating: rating.to_string(), version: Some(ver.clone()) });
            }
            None => {
                self.send(Cmd::FeedbackPut { session_id: sid, message_id, rating: rating.to_string(), version: None });
            }
        }
    }

    fn select_session(&mut self, id: String) {
        // 选中即退出 jobs/插件全页（页面是 nav 上下文，选会话=回会话语义）。
        self.view_jobs = false;
        self.view_plugins = false;
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected = Some(id.clone());
        self.jobs.clear();
        self.timeline.clear();
        self.page_loading = false;
        self.page_anchor = None;
        self.page_exhausted = false;
        self.send(Cmd::FeedbackList { session_id: id.clone() });
        // subagent 子会话寻址：parent_id 来自 sessions 元数据（api-session/added
        // 实证携带）——kind:"subagent" 直 follow 才不出 session/ 错误。
        let parent_id = self.sessions.iter().find(|x| x.id == id).and_then(|x| {
            if x.parent_id.is_empty() { None } else { Some(x.parent_id.clone()) }
        });
        self.send(Cmd::Follow { id, parent_id });
    }

    fn submit_prompt(&mut self) {
        let text = self.input.text.trim().to_string();
        // 空文本+有附件可发（官方客户端同行为——附件本身就是 prompt）。
        if text.is_empty() && self.pending_images.is_empty() && self.pending_files.is_empty() {
            return;
        }
        let Some(session_id) = self.selected.clone() else {
            self.timeline.push(
                RowKind::Error,
                "未选择会话：先点左侧会话或「+ 新会话」",
            );
            return;
        };
        self.input.clear();
        // 历史入栈：连续重复去重（shell 惯例）；上限 100 滚动淘汰最旧。
        if self.history.back().map(String::as_str) != Some(text.as_str()) {
            self.history.push_back(text.clone());
            while self.history.len() > 100 {
                self.history.pop_front();
            }
        }
        self.history_nav = None;
        self.history_draft.clear();
        // 斜杠命令路由：host 有独立命令执行系统（commands/execute），prompt 路径
        // 不拦截 `/`（实证：`/permission` 作 prompt 落普通 user/message 进 LLM）。
        // NoMatch 时回退 prompt——用户真心想发的斜杠文本不会被吞。
        // 附件编码打包（base64 在这侧做——net 只拼形）；附件随发送清空。
        let images: Vec<String> = self.pending_images.iter().map(|pi| base64_encode(&pi.png)).collect();
        let files: Vec<(String, String)> = self.pending_files.iter().map(|(n, b)| (n.clone(), base64_encode(b))).collect();
        // 斜杠路由只对纯文本生效（带图必是 prompt——命令系统不理解附件）。
        if images.is_empty() && files.is_empty() && text.starts_with('/') && text.len() > 1 && text.chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic()) {
            self.send(Cmd::RunCommand { session_id, line: text });
        } else {
            self.pending_images.clear();
            self.pending_files.clear();
            self.send(Cmd::Prompt { session_id, text, images, files });
        }
    }

    /// NoMatch 回退：命令未注册时把原文当普通 prompt 重发（绕过命令路由防循环）。
    fn send_as_prompt(&mut self, session_id: String, text: String) {
        self.send(Cmd::Prompt { session_id, text, images: Vec::new(), files: Vec::new() });
    }

    /// 回答审批——按钮处理器与 smoke 自动应答共用同一入口（wire 路径完全一致）。
    fn answer_waterfall(&mut self, event_id: &str, approve: bool) {
        if let Some(w) = self.waterfalls.iter_mut().find(|w| w.event_id == event_id) {
            if w.answered.is_some() {
                return;
            }
            w.answered = Some(approve);
            w.answer_error = None;
        }
        let value = serde_json::Value::String(if approve { "allowed-once" } else { "rejected" }.into());
        self.send(Cmd::AnswerWaterfall { event_id: event_id.to_string(), value });
    }

    /// 切换问题选项选中态。单选替换整个选中集，多选 toggle。
    fn toggle_option(&mut self, event_id: &str, question_id: &str, label: &str) {
        let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id) else { return };
        if card.submitted {
            return;
        }
        let Some(qi) = card.questions.iter().position(|q| q.id == question_id) else { return };
        let sel = &mut card.selections[qi];
        if card.questions[qi].multi_select {
            if let Some(p) = sel.iter().position(|l| l == label) {
                sel.remove(p);
            } else {
                sel.push(label.to_string());
            }
        } else {
            *sel = vec![label.to_string()];
        }
    }

    /// 提交问题卡片回答：每题聚合 selected + custom 为 `{answers:[…]}` 批次
    /// （host answerSchema 形状），与按钮处理器/smoke 自动应答共用同一入口。
    fn answer_questions(&mut self, event_id: &str) {
        let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id) else { return };
        if card.submitted {
            return;
        }
        let answers: Vec<serde_json::Value> = card
            .questions
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let mut a = serde_json::json!({"id": q.id, "selected": card.selections[i]});
                let custom = card.customs[i].text.trim();
                if !custom.is_empty() {
                    a["custom"] = serde_json::json!(custom);
                }
                a
            })
            .collect();
        card.submitted = true;
        card.answer_error = None;
        self.send(Cmd::AnswerWaterfall { event_id: event_id.to_string(), value: serde_json::json!({"answers": answers}) });
    }

    /// 卡片可提交性：每题至少有一个选中或一段自定义文本。
    fn questions_answerable(card: &QuestionCard) -> bool {
        card.questions.iter().enumerate().all(|(i, _q)| {
            !card.selections[i].is_empty() || !card.customs[i].text.trim().is_empty()
        })
    }

    /// 顶部分页触发（手动按钮与滚到顶自动都走这里）。
    /// host 语义（实证）：throughSeq 固定为 follow opening 的 cursor（cut），
    /// beforeSeq 排他——传已加载最老 seq，页覆盖严格更老的事件。
    fn load_older(&mut self) {
        if self.page_loading || self.page_exhausted || !self.timeline.has_more {
            return;
        }
        let Some(session_id) = self.selected.clone() else { return };
        let Some(oldest) = self.timeline.oldest_seq else { return };
        let Some(cut) = self.timeline.cut else { return };
        if oldest == 0 {
            self.timeline.has_more = false;
            return;
        }
        self.page_loading = true;
        // 锚定当前首行：prepend 后 keep_on_screen 把它留在原视口位置。
        self.page_anchor = self.timeline.rows.first().map(|r| r.id);
        self.send(Cmd::LoadOlder {
            session_id,
            through_seq: cut as i64,
            before_seq: oldest as i64,
        });
    }
}

/// waterfall ↔ 审批卡片关联：优先 callId 精确匹配（审批问到的工具调用），
/// 降级为会话内唯一未答 waterfall（覆盖无 callId 的审批类型——但只匹配待决卡，
/// 已决卡不能借别的 waterfall 的文案/句柄）。
fn waterfall_for<'a>(s: &'a State, info: &ApprovalInfo) -> Option<&'a Waterfall> {
    let session = s.selected.as_deref().unwrap_or("");
    for w in &s.waterfalls {
        if w.session_id != session {
            continue;
        }
        if let (Some(a), Some(b)) = (&w.call_id, &info.call_id)
            && a == b
        {
            return Some(w);
        }
    }
    if info.outcome.is_some() {
        return None;
    }
    let unans: Vec<&Waterfall> = s
        .waterfalls
        .iter()
        .filter(|w| w.session_id == session && w.answered.is_none())
        .collect();
    if unans.len() == 1 { Some(unans[0]) } else { None }
}

/// user-questions waterfall 帧 → QuestionCard。wire 形状（host dsh-user-questions +
/// 探针实证）：`request.questions[]` 每项 `{id,question,header?,detail?,options?
/// [{label,description?}],multiSelect?}`。防御解析：questions 缺失/为空/畸形 → None，
/// 调用方回落 net 层的 auto-next（fail-safe，不阻塞瀑布链）。
fn parse_questions(v: &serde_json::Value) -> Option<QuestionCard> {
    let event_id = v.get("eventId").and_then(serde_json::Value::as_str)?.to_string();
    let session_id = v.get("agentId").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
    let arr = v.get("request")?.get("questions")?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut questions = Vec::new();
    for q in arr {
        let id = q.get("id").and_then(serde_json::Value::as_str)?.to_string();
        let question = q.get("question").and_then(serde_json::Value::as_str)?.to_string();
        let header = q.get("header").and_then(serde_json::Value::as_str).map(str::to_string);
        let detail = q.get("detail").and_then(serde_json::Value::as_str).map(str::to_string);
        let options = q
            .get("options")
            .and_then(serde_json::Value::as_array)
            .map(|os| {
                os.iter()
                    .filter_map(|o| {
                        let label = o.get("label").and_then(serde_json::Value::as_str)?.to_string();
                        let desc = o.get("description").and_then(serde_json::Value::as_str).map(str::to_string);
                        Some((label, desc))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let multi_select = q.get("multiSelect").and_then(serde_json::Value::as_bool) == Some(true);
        questions.push(Question { id, question, header, detail, options, multi_select });
    }
    let n = questions.len();
    Some(QuestionCard {
        event_id,
        session_id,
        questions,
        selections: vec![Vec::new(); n],
        customs: (0..n).map(|_| TextEdit::new("")).collect(),
        submitted: false,
        answer_error: None,
    })
}

fn setup(s: &mut State, waker: Waker) {
    if rune::is_headless() {
        eprintln!("[dsh-shell] headless: net thread skipped");
        return;
    }
    let Some(cmd_rx) = s.cmd_rx.take() else { return };
    let ui_tx = s.ui_tx.clone();
    let smoke = s.smoke;
    thread::spawn(move || net::run(ui_tx, cmd_rx, waker, smoke));
}

/// 瀑布帧原文 → Waterfall 投影。形状实证见 net.rs 模块文档；
/// （wire-probe capture）`request.displayReason` 同时带 en/zh。
fn parse_waterfall(v: &serde_json::Value) -> Option<Waterfall> {
    // net 层已过滤：到达这里的只有 event=="approval/request" 的帧
    //（其余 waterfall 类型在 net 自动答 next 传递，不进 UI）。
    let event_id = v.get("eventId").and_then(serde_json::Value::as_str)?.to_string();
    let session_id = v.get("agentId").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
    let req = v.get("request").cloned().unwrap_or(serde_json::Value::Null);
    let call_id = req.get("callId").and_then(serde_json::Value::as_str).map(str::to_string);
    let reason = req.get("reason").and_then(serde_json::Value::as_str).unwrap_or("");
    let display = req
        .get("displayReason")
        .and_then(|d| {
            d.get("zh").and_then(serde_json::Value::as_str).or_else(|| d.get("en").and_then(serde_json::Value::as_str))
        })
        .unwrap_or(reason)
        .to_string();
    Some(Waterfall {
        event_id,
        session_id,
        call_id,
        display,
        answered: None,
        answer_error: None,
    })
}

fn poll(s: &mut State, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    while let Ok(ev) = s.ui_rx.try_recv() {
        changed = true;
        match ev {
            NetEvent::Booted { port, host, web_url } => {
            eprintln!("[dsh-shell] ui: web_url {web_url}");
                eprintln!("[dsh-shell] ui: booted port={port}");
                s.conn = Conn::Ready(port);
                s.host = Some(host);
                s.web_url = Some(web_url);
            }
            NetEvent::JobOutput { append, lossy } => {
                s.job_output.push_str(&append);
                if lossy {
                    s.job_output_lossy = true;
                }
                // 有界滚动：8KB 截头保尾（输出是 tail 语义——头部丢失本来就该发生）。
                if s.job_output.len() > 8192 {
                    let cut = s.job_output.len() - 8192;
                    let boundary = s.job_output.char_indices().map(|(i, _)| i).find(|i| *i >= cut).unwrap_or(s.job_output.len());
                    s.job_output.replace_range(..boundary, "");
                    s.job_output_lossy = true;
                }
            }
            NetEvent::JobOutputReset => {
                // opened 锚：重连/重开——之前累积的一概不可信（offset 系已重启）。
                s.job_output.clear();
                s.job_output_lossy = false;
            }
            NetEvent::FileRefs { query, results } => {
                // 过期丢弃：响应对不上当前活动 token 的 query 即为乱序帧。
                if s.at_token.strip_prefix('@').unwrap_or(&s.at_token) == query {
                    s.at_candidates = results;
                }
            }
            NetEvent::JobsRoster { jobs } => {
                // 整集替换语义：roster 帧直接覆盖（空 vec = 条带隐藏）。
                s.jobs = jobs;
            }
            NetEvent::BootFailed(e) => {
                s.conn = Conn::Failed(e);
            }
            NetEvent::MuxReady => {
                // 重连成功：降级态回到 Ready，时间线留重连证据（首次 boot 的 MuxReady 不落行）。
                if let Conn::Reconnecting(port) = s.conn {
                    s.conn = Conn::Ready(port);
                    s.timeline.push(RowKind::Log, "已重连 — 会话按最新快照重同步");
                }
            }
            NetEvent::Sessions(list) => {
                s.sessions = list;
                // 还没选中任何会话时自动选第一个，让首屏有内容。
                // smoke/follow 模式下不自动选：脚本化选择有自己的 follow 流，
                // 自动选会触发 Follow 命令把它 cancel 掉（实证竞态 ×2）。
                let scripted = s.smoke || std::env::var("DSH_SHELL_FOLLOW").is_ok();
                if s.selected.is_none()
                    && !scripted
                    && let Some(first) = s.sessions.first()
                {
                    let id = first.id.clone();
                    s.select_session(id);
                }
            }
            NetEvent::SessionCreated(id) => {
                eprintln!("[dsh-shell] ui: session created {id}");
                s.selected = Some(id.clone());
                s.jobs.clear();
                s.timeline.clear();
                s.page_loading = false;
                s.page_exhausted = false;
                s.send(Cmd::RefreshSessions);
            }
            NetEvent::FollowItem { session_id, value } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.timeline.fold(&value);
                }
            }
            NetEvent::FollowEnd { .. } => {
                // 流生命周期噪声——官方 UI 从不显影流开闭，抑制。
            }
            NetEvent::FollowError { session_id, error } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    // wire 实证错误帧是 JSON 串（{"error":{"code","message"}}）——
                    // 提取 message 短句渲染；解析失败回退截断原文。
                    let short = serde_json::from_str::<serde_json::Value>(&error)
                        .ok()
                        .and_then(|v| {
                            v.get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(|m| m.as_str())
                                .map(|s| s.to_string())
                        })
                        .unwrap_or_else(|| error.chars().take(120).collect());
                    s.timeline.push(RowKind::Error, format!("流错误: {short}"));
                }
            }
            NetEvent::Global(value) => {
                s.global_events += 1;
                let ty = value.get("type").and_then(|t| t.as_str()).unwrap_or("?");
                if ty == "ready" {
                    eprintln!("[dsh-shell] lifecycle: events-ready {}", net::preview(&value, 160));
                }
            }
            NetEvent::Waterfall(value) => {
                eprintln!("[dsh-shell] ui: waterfall frame {}", net::preview(&value, 200));
                let event = value.get("event").and_then(|e| e.as_str()).unwrap_or("");
                if event == "user-questions/request" {
                    if let Some(card) = parse_questions(&value) {
                        s.question_cards.retain(|c| c.event_id != card.event_id);
                        let eid = card.event_id.clone();
                        let auto = smoke_qa();
                        s.question_cards.push(card);
                        if auto {
                            eprintln!("[dsh-shell] smoke: auto-answering questions {eid}（首选项路径）");
                            // 每题选第一个 option（无选项则落自定义文本）后走同一提交路径。
                            let picks: Vec<(String, String)> = s
                                .question_cards
                                .iter()
                                .find(|c| c.event_id == eid)
                                .map(|c| {
                                    c.questions
                                        .iter()
                                        .filter_map(|q| q.options.first().map(|(l, _)| (q.id.clone(), l.clone())))
                                        .collect()
                                })
                                .unwrap_or_default();
                            for (qid, label) in picks {
                                s.toggle_option(&eid, &qid, &label);
                            }
                            if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid) {
                                for (i, q) in c.questions.iter().enumerate() {
                                    if q.options.is_empty() && c.selections[i].is_empty() {
                                        c.customs[i].text = "smoke 自动回答".into();
                                    }
                                }
                            }
                            s.answer_questions(&eid);
                        }
                    } else {
                        eprintln!("[dsh-shell] ui: user-questions frame 畸形，忽略（net 层未答将悬挂——probe capture 复核）");
                    }
                } else if let Some(w) = parse_waterfall(&value) {
                    // 去重：同 eventId 重投（重连重建）覆盖而不是堆积。
                    s.waterfalls.retain(|x| x.event_id != w.event_id);
                    let eid = w.event_id.clone();
                    let auto = s.smoke_answer;
                    s.waterfalls.push(w);
                    if let Some(approve) = auto {
                        eprintln!("[dsh-shell] smoke: auto-answering waterfall {eid} approve={approve}");
                        s.answer_waterfall(&eid, approve);
                    }
                }
            }
            NetEvent::WaterfallCancel { event_id } => {
                s.waterfalls.retain(|w| w.event_id != event_id);
                s.question_cards.retain(|c| c.event_id != event_id);
            }
            NetEvent::WaterfallAnswered { event_id, result } => {
                if let Err(e) = result {
                    eprintln!("[dsh-shell] ui: waterfall answer failed: {e}");
                    if let Some(w) = s.waterfalls.iter_mut().find(|w| w.event_id == event_id) {
                        w.answer_error = Some(e.clone());
                        w.answered = None; // 失败则恢复可答状态，允许重试
                    }
                    if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == event_id) {
                        c.answer_error = Some(e);
                        c.submitted = false;
                    }
                }
            }
            NetEvent::PromptResult { session_id, result } => {
                if s.selected.as_deref() == Some(session_id.as_str())
                    && let Err(e) = result
                {
                    s.timeline.push(RowKind::Error, format!("prompt 被拒: {e}"));
                }
            }
            NetEvent::PageLoaded { session_id, records, has_more, through_seq } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    // 过期页守卫：请求发出后发生过重同步（cut 被快照重设）时整页丢弃——
                    // 页记录是与旧 cut 对齐的窗口，prepend 会与新快照时间线重叠/错位。
                    // page_loading 无论如何都复位：在途请求已了结，不阻塞后续翻页。
                    let stale = s.timeline.cut != Some(through_seq as u64);
                    if stale {
                        eprintln!("[dsh-shell] ui: page STALE (cut moved by resync), dropped");
                        s.page_anchor = None;
                    } else if records.is_empty() {
                        // 空页防死循环：视为没有更多。
                        eprintln!("[dsh-shell] ui: page empty — pagination exhausted");
                        s.page_exhausted = true;
                        s.timeline.has_more = false;
                    } else {
                        s.timeline.prepend_page(&records, has_more);
                        if let Some(anchor) = s.page_anchor.take() {
                            tx.keep_on_screen(format!("tl-{anchor}"));
                        }
                    }
                    s.page_loading = false;
                }
            }
            NetEvent::PageError { session_id, error } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    eprintln!("[dsh-shell] ui: page error: {error}");
                    s.page_loading = false;
                    s.page_exhausted = true; // 错了就停自动重试，手动按钮仍会因 exhausted 挡住——保守
                }
            }
            NetEvent::Error(e) => {
                s.timeline.push(RowKind::Error, e);
            }
            NetEvent::HostRestarting => {
                eprintln!("[dsh-shell] ui: host restarting");
                s.timeline.push(RowKind::Log, "host 进程已退出 — 自动重启中…");
            }
            NetEvent::HostRestarted { port, web_url } => {
                eprintln!("[dsh-shell] ui: host restarted port={port}");
                if let Conn::Reconnecting(p) = &mut s.conn {
                    *p = port;
                }
                // 重生后 port/token 双变——旧 URL 已死，必须替换（浏览器里的旧页面会 401）。
                s.web_url = Some(web_url);
                s.timeline.push(RowKind::Log, format!("host 已重启（端口 {port}）— 重连中…"));
            }
            NetEvent::ModelCatalog(c) => {
                eprintln!("[dsh-shell] ui: catalog {} groups default {:?}", c.groups.len(), c.default_spec);
                s.catalog = Some(c);
            }
            NetEvent::ModelSelected { session_id, result } => {
                if let Err(e) = result {
                    s.timeline.push(RowKind::Error, format!("selectModel 失败（{session_id}）: {e}"));
                }
                // 成功无显式确认：selectModel 写 model/selection 事件进会话日志，
                // follow 流折进 reducer（model_spec 更新 + Log 行）即被动确认。
            }
            NetEvent::ArchivedSessions(ids) => {
                let newly: std::collections::BTreeSet<String> = ids.into_iter().collect();
                // 留档新归档项的标题快照（恢复后缓存条目顺势清除——集合差分双向维护）。
                for id in newly.iter() {
                    if !s.archive_meta.contains_key(id) {
                        if let Some(info) = s.sessions.iter().find(|x| &x.id == id) {
                            s.archive_meta.insert(id.clone(), (info.title.clone(), info.updated_at));
                        }
                    }
                }
                s.archive_meta.retain(|id, _| newly.contains(id));
                save_archive_meta(&s.archive_meta);
                // 当前选中的会话被归档（本端或他端）：清选择与时间线，避免编辑幻影会话。
                if let Some(sel) = &s.selected
                    && newly.contains(sel)
                {
                    eprintln!("[dsh-shell] ui: selected session archived — clearing selection");
                    s.selected = None;
                    s.timeline = Timeline::default();
                }
                s.archived = newly;
                s.archive_armed = None;
            }
            NetEvent::Workspaces(ws) => {
                s.workspaces = ws;
            }
            NetEvent::AccountProfile { name, contact, balance } => {
                s.account_name = name;
                s.account_contact = contact;
                s.account_balance = balance;
            }
            NetEvent::PinnedSessions(ids) => {
                s.pinned = ids;
            }
            NetEvent::ForkResult { result } => {
                match result {
                    Ok(new_id) => {
                        // 分支即上下文：刷新列表（forked 会话经 upsert 到达）并选中。
                        s.send(Cmd::RefreshSessions);
                        s.select_session(new_id);
                    }
                    Err(e) => s.timeline.push(RowKind::Error, format!("分支失败：{e}")),
                }
            }
            NetEvent::SearchResults { query, result } => {
                // 过期守卫：结果只对当前输入框文本负责——用户已改 query 则丢弃。
                if query == s.search_edit.text.trim() {
                    match result {
                        Ok(items) => s.search_results = Some((query, items)),
                        Err(e) => s.timeline.push(RowKind::Log, format!("搜索失败：{e}")),
                    }
                }
            }
            NetEvent::SessionActivity { session_id, at } => {
                if let Some(x) = s.sessions.iter_mut().find(|x| x.id == session_id)
                    && at > x.updated_at
                {
                    x.updated_at = at;
                }
            }
            NetEvent::SessionRenamed { session_id, result } => {
                match result {
                    Ok(title) => {
                        // RPC 回值是权威（host 可能 trim/规范化）；
                        // emit added 再广播到达时 upsert 同值覆盖，幂等。
                        if let Some(info) = s.sessions.iter_mut().find(|i| i.id == session_id) {
                            info.title = title;
                        }
                    }
                    Err(e) => {
                        s.timeline.push(RowKind::Log, format!("重命名失败 #{session_id}：{e}"));
                    }
                }
            }
            NetEvent::ArchiveError { session_id, error } => {
                s.archive_armed = None;
                let short = &session_id[..session_id.len().min(20)];
                s.timeline.push(RowKind::Error, format!("归档失败（{short}）: {error}"));
            }
            NetEvent::CancelResult { session_id, result } => {
                match result {
                    Ok(()) => {
                        // accepted 只是受理回执；turn/end aborted 到达前给即时反馈。
                        s.timeline.push(RowKind::Log, "中断请求已受理，等待生成停止…".to_string());
                    }
                    Err(e) => {
                        let short = &session_id[..session_id.len().min(20)];
                        s.timeline.push(RowKind::Error, format!("中断失败（{short}）: {e}"));
                    }
                }
            }
            NetEvent::QueueUpdated { session_id, result } => {
                // 成功无操作：splice 回声经 follow 流折回即生效证据（与 selectModel 同构）；
                // 仅错误 surfacing——典型场景：项已被消费后点到 ✕。
                if let Err(e) = result {
                    let short = &session_id[..session_id.len().min(20)];
                    s.timeline.push(RowKind::Error, format!("移除排队失败（{short}）: {e}"));
                }
            }
            NetEvent::FeedbackRatings { session_id, ratings } => {
            // 过期守卫：list 是慢 RPC，返回时用户可能已切换会话——uuid 全局唯一
            // 虽无串扰，但无谓写表；更重要的是语义明晰（归属当前观察会话）。
            if s.selected.as_deref() == Some(session_id.as_str()) {
                for (mid, rating, ver) in ratings {
                    s.feedback.insert(mid, (rating, ver));
                }
            }
        }
        NetEvent::FeedbackDone { session_id, message_id, result } => {
            if s.selected.as_deref() == Some(session_id.as_str()) {
            match result {
                Ok(Some((rating, ver))) => {
                    s.feedback.insert(message_id, (rating, ver));
                }
                Ok(None) => {
                    s.feedback.remove(&message_id);
                }
                Err(e) => {
                    // 版本冲突等失败落日志行——评价是增强，不打断时间线主流。
                    s.timeline.push(RowKind::Log, format!("评价提交失败：{e}"));
                }
            }
            }
        }
        NetEvent::CommandCatalog { session_id, result } => {
            // 失败静默（catalog 是增强而非必需——下次输入 `/` 不重复请求由
            // catalog_requested 已纳入保证）；成功缓存供 composer 过滤建议。
            if let Ok(cmds) = result {
                s.command_catalogs.insert(session_id, cmds);
            }
        }
        NetEvent::SkillCatalog { session_id, result } => {
            if let Ok(skills) = result {
                s.skill_catalogs.insert(session_id, skills);
            }
        }
            NetEvent::AgentPresetRoster { result } => {
                match result {
                    Ok(rows) => {
                        s.agent_presets = rows.clone();
                        s.agent_presets_fetched = true;
                    }
                    Err(e) => {
                        s.agent_presets_fetched = true;
                        s.timeline.push(RowKind::Error, format!("agent 预设目录拉取失败：{e}"));
                    }
                }
            }
            NetEvent::AgentPresetSelected { session_id, result } => {
                // 成功回声走 agent-preset/selected 事件（reducer 落行）；错误在此落行。
                if let Err(e) = result {
                    let short = &session_id[..session_id.len().min(16)];
                    s.timeline.push(RowKind::Error, format!("agent 预设切换失败（{short}）：{e}"));
                }
            }
            NetEvent::CommandResult { session_id, line, result } => {
                match result {
                    // Matched 无操作：command/done 经 follow 流成行即规范反馈通道。
                    Ok(CommandOutcome::Matched { .. }) => {}
                    // 未匹配（名称未注册/语法非命令）：回退为普通 prompt——
                    // 用户真心想发的斜杠文本不被吞（resolver 设计前提）。
                    Ok(CommandOutcome::NoMatch) => {
                        s.send_as_prompt(session_id, line);
                    }
                    Err(e) => {
                        s.timeline.push(RowKind::Error, format!("命令执行失败: {e}"));
                    }
                }
            }
            NetEvent::SessionUpsert { info } => {
                // upsert 语义：同 id 覆盖（标题后补/running 翻转），新 id 插首部
                //（session/list 按 updatedAt 倒序，新会话最年轻）。
                if let Some(x) = s.sessions.iter_mut().find(|x| x.id == info.id) {
                    // 标题后补（null→LLM 生成）是主要更新路径；空标题不覆盖已有的。
                    if !info.title.is_empty() {
                        x.title = info.title;
                    }
                    if !info.cwd.is_empty() {
                        x.cwd = info.cwd.clone();
                    }
                    if info.updated_at > x.updated_at {
                        x.updated_at = info.updated_at;
                    }
                    x.running = info.running;
                } else {
                    s.sessions.insert(0, info);
                }
            }
            NetEvent::SessionRunning { session_id, running } => {
                if let Some(x) = s.sessions.iter_mut().find(|x| x.id == session_id) {
                    x.running = running;
                }
            }
            NetEvent::SessionRemoved { session_id } => {
                s.sessions.retain(|x| x.id != session_id);
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.selected = None;
                    s.timeline = Timeline::default();
                }
            }
            NetEvent::MuxDied { reason } => {
                eprintln!("[dsh-shell] ui: mux died — {reason}");
                if let Conn::Ready(port) = s.conn {
                    s.conn = Conn::Reconnecting(port);
                }
                // 待决 waterfall 句柄按连接有效——连接死了全部作废；host 若仍持有
                // 未决审批会在重连后的新 events 流上重投（实证问题，重投则卡片重建）。
                if !s.waterfalls.is_empty() {
                    s.waterfalls.clear();
                }
                if !s.question_cards.is_empty() {
                    s.question_cards.clear();
                }
                s.timeline.push(
                    RowKind::Log,
                    format!("连接中断（{}）— 自动重连中…", if reason.len() > 60 { reduce::floor_char_boundary(&reason, 60) } else { &reason }),
                );
            }
        }
    }

    // 审批决议到达后清理 waterfall 投影：会话内已决的审批行对应的 waterfall 不再需要。
    // （决议本身由 follow 流 approval/decided 折叠进 reducer，卡片状态以 reducer 为准。）
    let before = s.waterfalls.len();
    s.waterfalls.retain(|w| {
        // 已答且时间线里对应卡片已决：清掉。
        let decided = s.timeline.rows.iter().any(|r| {
            r.kind == RowKind::Approval
                && r.approval.as_ref().is_some_and(|i| {
                    i.outcome.is_some()
                        && match (&i.call_id, &w.call_id) {
                            (Some(a), Some(b)) => a == b,
                            _ => false,
                        }
                })
        });
        !(w.answered.is_some() && decided)
    });
    if s.waterfalls.len() != before {
        changed = true;
    }

    // 工作指示动画：生成/执行期间 ~3fps 走点；结束后自然停摆（idle 不出帧）。
    if s.timeline.working.is_some() {
        let tick = (clock * 3.0) as u64;
        if tick != s.tick {
            s.tick = tick;
            changed = true;
        }
        tx.wake_after(Duration::from_millis(340));
    }

    // 滚到顶自动分页：内容溢出（max>0）且接近顶部时触发；按钮路径见 load-older 行。
    if !s.page_loading
        && !s.page_exhausted
        && s.timeline.has_more
        && s.scroll_max.get() > 1.0
        && s.scroll_off.get() < 80.0
    {
        s.load_older();
        changed = true;
    }

    // smoke 自动翻页测试钩子（DSH_SHELL_SMOKE_PAGE=<n>）：快照落地后串链翻 n 页，
    // 不依赖滚动位置——headless/脚本验证分页链路用。
    if s.smoke_pages_left > 0
        && !s.page_loading
        && !s.page_exhausted
        && s.timeline.has_more
        && s.selected.is_some()
    {
        s.smoke_pages_left -= 1;
        eprintln!("[dsh-shell] smoke: auto load-older ({} left after this)", s.smoke_pages_left);
        s.load_older();
        changed = true;
    }

    changed
}

/// 设置持久化：`%APPDATA%/dsh-shell/settings.json`（Windows）或 `~/.config/dsh-shell/`。
/// 手写 JSON——单字段 schema，引入 serde derive 不值。
struct AppSettings {
    compat_enabled: bool,
}

fn settings_path() -> Option<std::path::PathBuf> {
    let base = std::env::var("APPDATA").map(std::path::PathBuf::from).ok()
        .or_else(|| std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".config")).ok())?;
    Some(base.join("dsh-shell").join("settings.json"))
}

fn load_settings() -> AppSettings {
    let default = AppSettings { compat_enabled: true };
    let Some(path) = settings_path() else { return default };
    let Ok(text) = std::fs::read_to_string(&path) else { return default };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return default };
    AppSettings {
        compat_enabled: v.get("compat_enabled").and_then(serde_json::Value::as_bool).unwrap_or(true),
    }
}

fn save_settings(s: &State) {
    let Some(path) = settings_path() else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let v = json!({"compat_enabled": s.compat_enabled});
    if let Err(e) = std::fs::write(&path, v.to_string()) {
        eprintln!("[dsh-shell] settings 写入失败: {e}");
    }
}

/// 活动 @ token 检测：输入末尾的尾随非空白 run，以 @ 开头即活跃。
/// 语法实证（dsh-file-reference/grammar）：@path / @"quoted"——v1 不展开引号态
///（输入 @" 时 query 含引号字符，host 自然无匹配，无害降级）。
fn active_at_token(text: &str) -> Option<String> {
    let start = text.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(0);
    let token = &text[start..];
    if token.starts_with('@') && !token[1..].contains('@') { Some(token.to_string()) } else { None }
}

/// 附件入库共享逻辑（📎 picker 与拖拽同路径）：20MB/文件防卫——
/// host admission 还有自己的批量上限，超限错误经 PromptResult 落时间线。
fn attach_pending(s: &mut State, path: &std::path::Path) {
    if let Ok(bytes) = std::fs::read(path) {
        if bytes.len() > 20 * 1024 * 1024 {
            s.timeline.push(RowKind::Error, format!("附件过大（>20MB）：{}", path.display()));
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file.bin".into());
        s.pending_files.push((name, bytes.into()));
    }
}

/// mention 格式化（formatFileMention 规则实证）：目录补尾斜杠、含空格引号包裹。
fn format_mention(path: &str, is_dir: bool) -> String {
    let mut p = path.to_string();
    if is_dir && !p.ends_with('/') {
        p.push('/');
    }
    if p.contains(' ') { format!("@\"{p}\"") } else { format!("@{p}") }
}

/// Windows 系统主题检测：HKCU\…\Personalize\AppsUseLightTheme（rune 内部 titlebar
/// 同款真相源）。用 `reg query` 免依赖——一次进程代价换 winreg crate 不值。
/// 读失败/非 Windows 默认 dark（原硬编码行为，保守回归）。启动时读一次：
/// 会话中翻转主题是稀有事件，重启即跟随——live 监听不值那点复杂度。
fn system_dark() -> bool {
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "/v", "AppsUseLightTheme"])
        .output();
    match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            // 形如 "    AppsUseLightTheme    REG_DWORD    0x1"——0x1=light 则非 dark。
            !text.contains("0x1")
        }
        Err(_) => true,
    }
}

/// RFC 4648 标准 base64——依赖树里没有现成 encoder，30 行手写比引 crate 便宜。
fn base64_encode(bytes: &[u8]) -> String {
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
    out
}

/// 待发送图片附件：clipboard 抓到的 PNG 字节 + 解码后的 Pixels 缩略图句柄。
/// wire 形状实证（typert.host.js）：`{type:"image",mediaType:"image/png",data:base64,name?}`。
struct PendingImage {
    png: std::sync::Arc<[u8]>,
    size: (u32, u32),
    pixels: rune::Pixels,
}

/// PNG 字节 → Pixels 缩略图句柄；解码失败退回 None（仍可按字节发送，只是没预览）。
fn decode_thumb(png: &[u8]) -> Option<rune::Pixels> {
    let img = rune::image::png_rgba8(png).ok()?;
    let p = rune::Pixels::new();
    p.set(img.width(), img.height(), img.into_raw());
    Some(p)
}

/// 系统浏览器打开 URL——兼容层按需加载的执行点：只有这里才产生浏览器进程，
/// 不点击则零占用（OpenCode 浏览器网关同哲学）。Windows `start` 的引号解析怪癖：
/// 空标题占位 + URL 整体引号。
/// 交付物文件打开：OS 默认处理器（explorer 直开——无 shell 拼接注入面）。
/// 相对路径按会话 cwd 解析；失败静默落日志（文件可能已被移动/删除——
/// 交付物是历史声明不是现存保证）。
/// 预览加载：本地直读（原生优势——web GUI 需 RPC 往返）。512KB 截断；
/// UTF-8 失败判二进制——explorer 是唯一合理出路，错误文案引导。
fn load_preview(path: &str, cwd: &str) -> (String, Result<String, String>, bool) {
    let full = if std::path::Path::new(path).is_absolute() {
        std::path::PathBuf::from(path)
    } else {
        std::path::Path::new(cwd).join(path)
    };
    let display = full.to_string_lossy().to_string();
    const CAP: usize = 512 * 1024;
    match std::fs::read(&full) {
        Ok(bytes) => {
            let truncated = bytes.len() > CAP;
            let slice = if truncated { &bytes[..CAP] } else { &bytes[..] };
            match std::str::from_utf8(slice) {
                Ok(text) => (display, Ok(text.to_string()), truncated),
                Err(_) => (display, Err("二进制文件——请用在文件夹中显示打开".to_string()), false),
            }
        }
        Err(e) => (display, Err(format!("读取失败：{e}")), false),
    }
}

/// 扩展名 → markdown 代码围栏语言标记（复用 highlight 管线的零成本高亮）。
fn ext_lang(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "rs" => "rust", "py" => "python", "js" => "javascript", "ts" | "tsx" => "typescript",
        "jsx" => "javascript", "json" => "json", "md" => "markdown", "toml" => "toml",
        "yaml" | "yml" => "yaml", "sh" | "ps1" => "powershell", "html" => "html",
        "css" => "css", "cpp" | "cc" | "h" | "hpp" => "cpp", "c" => "c", "go" => "go",
        "java" => "java", "sql" => "sql", "xml" => "xml", _ => "",
    }
}

/// 工具参数里的文件路径提取：file_path 优先（read/write/edit 专用键）；
/// path 兜底（grep/glob 的目录路径点击会优雅落错误文案——自解释降级）。
fn extract_file_path(args_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(args_json).ok()?;
    for key in ["file_path", "path"] {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("cmd").args(["/c", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        eprintln!("[dsh-shell] 浏览器打开失败: {e}");
    }
}

fn conn_label(s: &State) -> String {
    match &s.conn {
        Conn::Booting => "连接 host 中…".to_string(),
        Conn::Ready(_) => "已连接".to_string(),
        Conn::Reconnecting(_) => "连接中断 · 自动重连中…".to_string(),
        Conn::Failed(e) => format!("连接失败: {e}"),
    }
}

/// 侧栏 nav 行（官方 插件/自动化任务/更多 形态）——图标+标签全宽行。
/// 壳位语义：插件行接线设置面板（React 兼容层所在），其余暂为视觉壳。
fn nav_row<'a>(key: &'static str, label: &'static str, glyph: &'static str, t: tok::Theme, dark: bool) -> El {
    let _ = dark;
    let r = row()
        .key(key)
        .w_full()
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .child(text(glyph).font(type_::LABEL).color(t.text_secondary).w(16.0))
        .child(text(label).font(type_::BODY).color(t.text));
    if key == "nav-plugins" {
        // 插件行 → 主区插件全页视图（官方 nav 目的地语义，与自动化任务对称）。
        r.role("button")
            .label(label)
            .focusable(true)
            .on_press(|s: &mut State| { s.view_plugins = !s.view_plugins; s.view_jobs = false; })
    } else if key == "nav-tasks" {
        // 自动化任务行 → 主区 jobs 全页视图（官方 nav 目的地语义）。
        r.role("button")
            .label(label)
            .focusable(true)
            .on_press(|s: &mut State| { s.view_jobs = !s.view_jobs; s.view_plugins = false; })
    } else if key == "nav-more" {
        // 更多行 → 设置模态（官方「更多」含设置入口——直落通用节）。
        r.role("button")
            .label(label)
            .focusable(true)
            .on_press(|s: &mut State| {
                s.settings_nav = "通用设置".to_string();
                s.settings_open = true;
            })
    } else {
        r
    }
}

fn chip<'a>(key: &'static str, label: &'static str, accent: bool, dark: bool) -> El {
    let t = tok::theme(dark);
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(22.0)
        .px(9.0)
        .radius(11.0)
        .center_y()
        .fill(if accent { tok::accent(0, dark).alpha(0.85) } else { t.control_off.alpha(0.4) })
        .border(1.0, if accent { tok::accent(0, dark).alpha(0.0) } else { t.separator })
        .child(text(label).font(type_::LABEL).color(if accent { Color::WHITE } else { t.text_secondary }))
}

/// composer 历史召回（shell 语义改造的输入框安全版）：
/// - 触发门槛：输入框为空时 ↑ 才进召回——多行光标导航权不被劫持（核心冲突回避）；
/// - 进入后 ↑/↓ 自由走位（此刻输入框内容是历史条目，光标导航价值让位）；
/// - 进入瞬间草稿入 stash，↓ 越过最新条恢复草稿并退出召回；
/// - 返回 true = 键已消费。文本替换整体重置 TextEdit，光标落末尾（召回的自然位）。
fn history_key(s: &mut State, up: bool) -> bool {
    if s.history.is_empty() {
        return false;
    }
    if up {
        let next = match s.history_nav {
            None => {
                // 门槛：仅空输入框可进召回。
                if !s.input.text.is_empty() {
                    return false;
                }
                s.history_draft = s.input.text.clone();
                s.history.len() - 1
            }
            Some(0) => return true, // 顶端停住——键消费但无走位（防穿出回到底部）。
            Some(i) => i - 1,
        };
        s.history_nav = Some(next);
    } else {
        let Some(i) = s.history_nav else { return false };
        if i + 1 < s.history.len() {
            s.history_nav = Some(i + 1);
        } else {
            // 越过最新条：恢复草稿退出召回。
            s.history_nav = None;
            let draft = s.history_draft.clone();
            let mut edit = TextEdit::default();
            edit.insert(&draft);
            s.input = edit;
            return true;
        }
    }
    let text = s.history[s.history_nav.unwrap()].clone();
    let mut edit = TextEdit::default();
    edit.insert(&text);
    s.input = edit;
    true
}

/// 重命名提交：空标题拒发（host 侧 title 为空无意义）；撤回编辑态并走 RPC。
/// 权威回写靠 SessionRenamed 事件（host 可能 trim）——这里不做乐观更新，
/// 编辑态先行退出避免输入滞留感。
fn commit_rename(s: &mut State, session_id: &str) {
    let title = s.rename_edit.text.trim().to_string();
    s.renaming = None;
    s.rename_edit = TextEdit::default();
    if title.is_empty() {
        return;
    }
    s.send(Cmd::RenameSession { session_id: session_id.to_string(), title });
}

/// workspace 重命名提交：空标题拒发；权威回声走 workspace/follow upsert
/// （全集上行——ws-rename-probe 实证链路），不做乐观更新。
fn commit_ws_rename(s: &mut State, workspace_id: &str) {
    let title = s.rename_edit.text.trim().to_string();
    s.renaming_ws = None;
    s.rename_edit = TextEdit::default();
    if title.is_empty() {
        return;
    }
    s.send(Cmd::RenameWorkspace { workspace_id: workspace_id.to_string(), title });
}

/// 全局快捷键族（官方 keyshortcuts 实测：Ctrl+Alt+N/B/K/, 与 Ctrl+Shift+O）。
/// 纯函数匹配——单测可构造 KeyEvent 直验（UIA 禁全局键盘注入：
/// 会落进用户活跃窗口）。
enum Shortcut {
    NewSession,
    ToggleSidebar,
    FocusSearch,
    ToggleSettings,
    OpenExplorer,
}

fn shortcut_of(ev: &rune::KeyEvent) -> Option<Shortcut> {
    let alt = ev.mods.alt;
    let shift = ev.mods.shift;
    if ev.is_command('n') && alt && !shift {
        Some(Shortcut::NewSession)
    } else if ev.is_command('b') && alt && !shift {
        Some(Shortcut::ToggleSidebar)
    } else if ev.is_command('k') && alt && !shift {
        Some(Shortcut::FocusSearch)
    } else if ev.is_command(',') && alt {
        Some(Shortcut::ToggleSettings)
    } else if ev.is_command('o') && shift && !alt {
        Some(Shortcut::OpenExplorer)
    } else {
        None
    }
}

/// 归档元数据缓存路径：~/.dsh/dsh-shell/archive-cache.json。
fn archive_cache_path() -> Option<std::path::PathBuf> {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok()?;
    Some(std::path::PathBuf::from(home).join(".dsh").join("dsh-shell"))
}

fn load_archive_meta() -> std::collections::HashMap<String, (String, u64)> {
    let mut out = std::collections::HashMap::new();
    let Some(dir) = archive_cache_path() else { return out };
    let Ok(text) = std::fs::read_to_string(dir.join("archive-cache.json")) else { return out };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return out };
    if let Some(obj) = v.as_object() {
        for (id, val) in obj {
            let title = val.get("title").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
            let ts = val.get("updated_at").and_then(serde_json::Value::as_u64).unwrap_or(0);
            out.insert(id.clone(), (title, ts));
        }
    }
    out
}

fn save_archive_meta(meta: &std::collections::HashMap<String, (String, u64)>) {
    let Some(dir) = archive_cache_path() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let obj: serde_json::Map<String, serde_json::Value> = meta
        .iter()
        .map(|(id, (title, ts))| (id.clone(), serde_json::json!({"title": title, "updated_at": ts})))
        .collect();
    if let Ok(text) = serde_json::to_string(&serde_json::Value::Object(obj)) {
        let _ = std::fs::write(dir.join("archive-cache.json"), text);
    }
}

/// session 引用 mention 编码（dsh-session-reference 包实证格式）：
/// `@[label](dsh-session:<base64url(JSON.stringify(sessionId))>)`——
/// host 在 prompt 时解析文本提取引用，无需任何特殊序列化通道。
fn encode_session_ref_uri(session_id: &str) -> String {
    // base64url 无填充（RFC 4648 §5）：输入是 JSON 字符串化的 id——
    // 即带引号的 `"session-..."` UTF-8 字节。
    let json = format!("\"{}\"", session_id);
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = json.as_bytes();
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    format!("dsh-session:{out}")
}

/// mention 标签转义（上游 escapeLabel 同形：`\` 与 `]` 反斜杠转义——
/// parse 正则 `((?:\.|[^\\]])*)` 实证）。
fn escape_ref_label(label: &str) -> String {
    label.replace('\\', "\\\\").replace(']', "\\]")
}

fn format_session_ref_mention(session_id: &str, label: &str) -> String {
    format!("@[{}]({})", escape_ref_label(label), encode_session_ref_uri(session_id))
}

/// 相对时间（官方侧栏行形态：12min/2d——中文化）：epoch millis → 刚刚/N 分钟前…
/// 消息行绝对时刻（官方 `14:27` 形态）——epoch ms 经本地时区偏移转 HH:MM。
fn abs_time(epoch_ms: u64) -> String {
    if epoch_ms == 0 {
        return String::new();
    }
    let secs = (epoch_ms / 1000) as i64;
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(secs) else {
        return String::new();
    };
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let local = utc.to_offset(offset);
    format!("{:02}:{:02}", local.hour(), local.minute())
}

/// 侧栏紧凑时间（官方 `2天/刚刚` 形态——无「前」字无空格）。
fn rel_time_compact(epoch_ms: u64) -> String {
    rel_time(epoch_ms).replace(" 分钟前", "分钟").replace(" 小时前", "小时").replace(" 天前", "天")
}

fn rel_time(epoch_ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if epoch_ms == 0 || epoch_ms > now {
        return String::new();
    }
    let mins = (now - epoch_ms) / 60_000;
    if mins < 1 {
        "刚刚".to_string()
    } else if mins < 60 {
        format!("{mins} 分钟前")
    } else if mins < 60 * 24 {
        format!("{} 小时前", mins / 60)
    } else {
        format!("{} 天前", mins / (60 * 24))
    }
}

/// token 数紧凑格式化（官方 2M/125K 形态）。
fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{}K", n / 1_000)
    } else {
        n.to_string()
    }
}

fn session_row(s: &State, info: &SessionInfo, index: usize) -> El {
    let t = tok::theme(s.dark);
    let on = s.selected.as_deref() == Some(info.id.as_str());
    let title = if info.title.is_empty() {
        format!("会话 {}", &info.id[..info.id.len().min(8)])
    } else {
        info.title.clone()
    };

    // 行内二段确认（避免 overlay dialog 成本）：✕ 一点 armed——行变确认态，
    // 「归档」执行 / 「×」撤回；二段同时是防误触（归档虽可逆，列表即时空缺仍惊扰）。
    if s.archive_armed.as_deref() == Some(info.id.as_str()) {
        let id_yes = info.id.clone();
        let warn = tok::accent(2, s.dark);
        return row()
            .key(format!("session-{index}"))
            .w_full()
            .h(34.0)
            .px(8.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .fill(warn.alpha(0.18))
            .child(text("归档？").font(type_::LABEL).color(warn))
            .child(spacer())
            .child(
                row()
                    .key(format!("arch-yes-{index}"))
                    .role("button")
                    .label("确认归档")
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(warn.alpha(0.75))
                    .child(text("归档").font(type_::LABEL).color(Color::WHITE))
                    .on_press(move |s: &mut State| {
                        s.archive_armed = None;
                        s.send(Cmd::ArchiveSession { session_id: id_yes.clone() });
                    }),
            )
            .child(
                row()
                    .key(format!("arch-no-{index}"))
                    .role("button")
                    .label("取消归档")
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.6))
                    .child(text("×").font(type_::LABEL).color(t.text_secondary))
                    .on_press(|s: &mut State| s.archive_armed = None),
            )
            .into();
    }

    // 行内重命名编辑态：text_input 原位替换标题 + [✓]提交/[×]撤回——
    // 与归档确认同一 idioms（行内二段、无 overlay 成本）。Enter 经 on_submit 提交。
    if s.renaming.as_deref() == Some(info.id.as_str()) {
        let accent = tok::accent(0, s.dark);
        let id_commit = info.id.clone();
        let id_commit2 = info.id.clone();
        let field = text_input(&s.rename_edit, type_::BODY)
            .key(format!("rename-input-{index}"))
            .label("重命名会话")
            .grow(1.0)
            .color(t.text)
            .on_edit(|s: &mut State| &mut s.rename_edit)
            .on_submit(move |s: &mut State, _tx| {
                commit_rename(s, &id_commit);
            });
        return row()
            .key(format!("session-{index}"))
            .w_full()
            .h(34.0)
            .px(8.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .fill(accent.alpha(0.12))
            .child(field)
            .child(
                row()
                    .key(format!("rename-yes-{index}"))
                    .role("button")
                    .label("确认重命名")
                    .focusable(true)
                    .h(22.0).px(8.0).radius(4.0).center_y()
                    .fill(accent.alpha(0.75))
                    .child(text("✓").font(type_::LABEL).color(Color::WHITE))
                    .on_press(move |s: &mut State| commit_rename(s, &id_commit2)),
            )
            .child(
                row()
                    .key(format!("rename-no-{index}"))
                    .role("button")
                    .label("取消重命名")
                    .focusable(true)
                    .h(22.0).px(8.0).radius(4.0).center_y()
                    .fill(t.control_off.alpha(0.6))
                    .child(text("×").font(type_::LABEL).color(t.text_secondary))
                    .on_press(|s: &mut State| {
                        s.renaming = None;
                        s.rename_edit = TextEdit::default();
                    }),
            )
            .into();
    }

    let id_sel = info.id.clone();
    let id_arm = info.id.clone();
    let id_ren = info.id.clone();
    let title_seed = if info.title.is_empty() { String::new() } else { info.title.clone() };
    let is_child = !info.parent_id.is_empty();
    let mut r = row()
        .key(format!("session-{index}"))
        .role("button")
        .label(title.clone())
        .w_full()
        .h(30.0)
        .px(if is_child { 22.0 } else { 10.0 })
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .fill(if on { if s.dark { tok::accent(0, s.dark).alpha(0.85) } else { t.hover } } else { Color::TRANSPARENT });
    if is_child {
        // subagent 徽标：↳ 派生符号——一眼区分「我开的会话」与「任务派生的子会话」。
        r = r.child(
            text("↳")
                .font(type_::LABEL)
                .color(if on { Color::WHITE.alpha(0.8) } else { t.text_secondary }),
        );
    }
    // 官方单行形态：标题左、相对时间右置——无 id 片段噪声，无副行。
    r.child(
            text(if info.running { "●" } else { "" })
                .font(type_::LABEL)
                .color(if on && s.dark { Color::WHITE } else { tok::accent(4, s.dark) })
                .w(10.0),
        )
        .child(
            text(title)
                .font(type_::BODY)
                .color(if on && s.dark { Color::WHITE } else { t.text })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(rel_time_compact(info.updated_at))
                .font(type_::LABEL)
                .color(if on && s.dark { Color::WHITE.alpha(0.65) } else { t.text_secondary.alpha(0.6) }),
        )
        .child({
            // pin 态合并指显（📌 dim=未 pin/bright=已 pin，点击翻转）——
            // pin 的会话浮于组内最前（官方 pin 语义）。
            let is_pinned = s.pinned.iter().any(|x| x == &info.id);
            let id_pin = info.id.clone();
            text("📌")
                .font(type_::LABEL)
                .color(if is_pinned {
                    tok::accent(0, s.dark)
                } else if on {
                    Color::WHITE.alpha(0.35)
                } else {
                    t.text_secondary.alpha(0.15)
                })
                .key(format!("pin-arm-{index}"))
                .role("button")
                .label(if is_pinned { "取消置顶会话" } else { "置顶会话" })
                .focusable(true)
                .on_press(move |s: &mut State| {
                    if is_pinned {
                        s.send(Cmd::UnpinSession { session_id: id_pin.clone() });
                    } else {
                        s.send(Cmd::PinSession { session_id: id_pin.clone() });
                    }
                })
        })
        .child(
            // 重命名触发器：✎ 进入行内编辑态，预填当前标题并全选（键入即替换）。
            text("✎")
                .font(type_::LABEL)
                .color(if on && s.dark { Color::WHITE.alpha(0.75) } else { t.text_secondary.alpha(if on { 0.7 } else { 0.15 }) })
                .key(format!("rename-arm-{index}"))
                .role("button")
                .label("重命名会话")
                .focusable(true)
                .on_press(move |s: &mut State| {
                    s.renaming = Some(id_ren.clone());
                    s.archive_armed = None;
                    let mut edit = TextEdit::default();
                    edit.insert(&title_seed);
                    let len = edit.text.len();
                    edit.set_selection(0, len);
                    s.rename_edit = edit;
                }),
        )
        .child(
            // 归档触发器：嵌套 pressable——rune hit-test 最深层优先，不冒泡到行选择。
            text("✕")
                .font(type_::LABEL)
                .color(if on && s.dark { Color::WHITE.alpha(0.75) } else { t.text_secondary.alpha(if on { 0.7 } else { 0.15 }) })
                .key(format!("arch-arm-{index}"))
                .role("button")
                .label("归档会话")
                .focusable(true)
                .on_press(move |s: &mut State| {
                    // 多点同钮撤回（toggle），点别行移动 armed。
                    if s.archive_armed.as_deref() == Some(id_arm.as_str()) {
                        s.archive_armed = None;
                    } else {
                        s.archive_armed = Some(id_arm.clone());
                    }
                }),
        )
        .on_press(move |s: &mut State| s.select_session(id_sel.clone()))
}

/// 审批卡片：strip（状态色）+ 原因正文 + 交互按钮。
/// 状态机：pending + waterfall 在 → 可答；answered → 已发送等待决议；
/// outcome 到 → 决议态定色。无 waterfall 的 pending（历史/竞态）：只读提示。
/// user-questions 卡片：waterfall 无 callId 无法锚定时间线行，
/// 渲染为 composer 上方的交互卡片区（host 等待回答期间 turn 暂停）。
fn question_card_view(s: &State, card: &QuestionCard) -> El {
    let t = tok::theme(s.dark);
    let accent = tok::accent(5, s.dark);
    let warn = tok::accent(3, s.dark);
    let err = tok::accent(2, s.dark);

    let mut body = col().w_full().px(10.0).py(6.0).gap(10.0);
    for (qi, q) in card.questions.iter().enumerate() {
        let mut qb = col().w_full().gap(4.0);
        // 题面：header chip（host 约定 ≤12 字符）+ 问题正文。
        let mut head = row().w_full().gap(6.0).center_y();
        if let Some(h) = &q.header {
            head = head.child(
                row()
                    .px(6.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(accent.alpha(0.18))
                    .child(text(h.clone()).font(type_::LABEL).color(accent)),
            );
        }
        if q.multi_select {
            head = head.child(text("（可多选）").font(type_::LABEL).color(t.text_secondary));
        }
        qb = qb.child(head);
        qb = qb.child(text(q.question.clone()).font(type_::BODY.lh(19.0)).color(t.text).selectable(true).w_full().wrap());
        if let Some(d) = &q.detail {
            qb = qb.child(text(d.clone()).font(type_::LABEL.lh(16.0)).color(t.text_secondary).selectable(true).w_full().wrap());
        }
        // 选项：纵向行列表（描述换行友好），点击 toggle；选中态填充 + ✓。
        for (oi, (label, desc)) in q.options.iter().enumerate() {
            let selected = card.selections[qi].iter().any(|l| l == label);
            let eid = card.event_id.clone();
            let qid = q.id.clone();
            let lab = label.clone();
            let mark = if selected { "✓ " } else { "" };
            let mut rowtext = format!("{mark}{label}");
            if let Some(d) = desc {
                rowtext.push_str(&format!(" — {d}"));
            }
            let opt = row()
                .key(format!("qa-{}-{qi}-{oi}", card.event_id))
                .role("button")
                .label(label.clone())
                .focusable(true)
                .w_full()
                .min_h(24.0)
                .px(10.0)
                .py(3.0)
                .radius(6.0)
                .center_y()
                .fill(if selected { accent.alpha(0.35) } else { t.control_off.alpha(0.5) })
                .child(text(rowtext).font(type_::LABEL.lh(17.0)).color(if selected { t.text } else { t.text_secondary }).wrap());
            if !card.submitted {
                qb = qb.child(opt.on_press(move |s: &mut State| s.toggle_option(&eid, &qid, &lab)));
            } else {
                qb = qb.child(opt);
            }
        }
        // 自定义文本输入：所选选项之外总有 "Other" 自由文本路径（host answerSchema custom）。
        if !card.submitted {
            let eid2 = card.event_id.clone();
            let qid2 = q.id.clone();
            let input = text_input(&card.customs[qi], type_::LABEL.lh(18.0))
                .key(format!("qa-input-{}-{qi}", card.event_id))
                .label("自定义回答")
                .w_full()
                .color(t.text)
                .placeholder("补充说明或自定义回答（可选）…", t.text_secondary)
                .on_edit(move |s: &mut State| {
                    let pos = s
                        .question_cards
                        .iter()
                        .position(|c| c.event_id == eid2)
                        .and_then(|ci| {
                            s.question_cards[ci].questions.iter().position(|q| q.id == qid2).map(|qi2| (ci, qi2))
                        });
                    match pos {
                        Some((ci, qi2)) => &mut s.question_cards[ci].customs[qi2],
                        None => &mut s.orphan_edit,
                    }
                });
            qb = qb.child(input);
        } else if !card.customs[qi].text.trim().is_empty() {
            qb = qb.child(
                text(format!("自定义：{}", card.customs[qi].text.trim()))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            );
        }
        body = body.child(qb);
    }

    // 尾条：提交按钮 / 已提交状态 / 错误提示。
    let mut foot = row().w_full().px(10.0).py(6.0).gap(8.0).center_y();
    if card.submitted {
        foot = foot.child(text("已提交回答，等待生效…").font(type_::LABEL).color(t.text_secondary));
    } else {
        if let Some(e) = &card.answer_error {
            foot = foot.child(text(format!("应答失败: {e}")).font(type_::LABEL).color(err));
        }
        let ok = tok::accent(4, s.dark);
        let answerable = State::questions_answerable(card);
        let eid = card.event_id.clone();
        let mut btn = row()
            .key(format!("qa-submit-{}", card.event_id))
            .role("button")
            .label("提交回答")
            .focusable(true)
            .h(26.0)
            .px(12.0)
            .radius(6.0)
            .center_y()
            .fill(if answerable { ok.alpha(0.85) } else { t.control_off.alpha(0.5) })
            .child(text("提交回答").font(type_::LABEL).color(if answerable { Color::WHITE } else { t.text_secondary }));
        if answerable {
            btn = btn.on_press(move |s: &mut State| s.answer_questions(&eid));
        }
        foot = foot.child(btn);
        if !answerable {
            foot = foot.child(text("每题至少选择一项或填写自定义回答").font(type_::LABEL).color(t.text_secondary));
        }
    }

    let _ = s;
    col()
        .grow(1.0)
        .min_w(0.0)
        .radius(8.0)
        .fill(t.card)
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .fill(warn.alpha(0.22))
                .child(
                    text(format!("❓ 用户提问 · {} 个问题", card.questions.len()))
                        .font(type_::LABEL)
                        .color(warn),
                ),
        )
        .child(body)
        .child(foot)
        .into()
}

fn approval_card(s: &State, r: &reduce::Row, info: &ApprovalInfo) -> El {
    let t = tok::theme(s.dark);
    let warn = tok::accent(3, s.dark);
    let ok = tok::accent(4, s.dark);
    let err = tok::accent(2, s.dark);
    let wf = waterfall_for(s, info);

    let (strip, strip_color) = match &info.outcome {
        None => ("等待审批".to_string(), warn),
        Some(o) => match o.as_str() {
            "allowed-once" => ("已批准 · 允许一次".to_string(), ok),
            "rejected" => ("已拒绝".to_string(), err),
            "cancelled" => ("已取消".to_string(), t.text_secondary),
            "unavailable" => ("审批通道不可用（未批准）".to_string(), err),
            other => (format!("审批结果 {other}"), t.text_secondary),
        },
    };

    // 正文：waterfall 的 displayReason（zh 优先）优于会话事件的 reason。
    let body = wf.map(|w| w.display.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| {
        if info.reason.is_empty() { format!("工具 {} 请求越权执行", info.tool_name) } else { info.reason.clone() }
    });

    let mut card = col()
        .grow(1.0)
        .min_w(0.0)
        .radius(8.0)
        .fill(t.card)
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .fill(strip_color.alpha(0.22))
                .child(text(format!("⚠ {strip} · {}", info.tool_name)).font(type_::LABEL).color(strip_color)),
        )
        .child(
            text(body)
                .font(type_::BODY.lh(19.0))
                .color(t.text)
                .selectable(true)
                .w_full()
                .wrap()
                .px(10.0)
                .py(6.0),
        );

    // 按钮区：仅 pending 渲染；答过显状态，未答且有 waterfall 才可点。
    if info.outcome.is_none() {
        let mut actions = row().w_full().px(10.0).py(6.0).gap(8.0).center_y();
        match wf {
            Some(w) if w.answered.is_some() => {
                actions = actions.child(
                    text(if w.answered == Some(true) { "已发送批准，等待生效…" } else { "已发送拒绝，等待生效…" })
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                );
            }
            Some(w) => {
                if let Some(e) = &w.answer_error {
                    actions = actions.child(
                        text(format!("应答失败: {e}")).font(type_::LABEL).color(err),
                    );
                }
                let eid_deny = w.event_id.clone();
                let eid_allow = w.event_id.clone();
                actions = actions
                    .child(
                        row()
                            .key(format!("deny-{}", w.event_id))
                            .role("button")
                            .label("拒绝")
                            .focusable(true)
                            .h(26.0)
                            .px(12.0)
                            .radius(6.0)
                            .center_y()
                            .fill(err.alpha(0.75))
                            .child(text("拒绝").font(type_::LABEL).color(Color::WHITE))
                            .on_press(move |s: &mut State| s.answer_waterfall(&eid_deny, false)),
                    )
                    .child(
                        row()
                            .key(format!("approve-{}", w.event_id))
                            .role("button")
                            .label("允许一次")
                            .focusable(true)
                            .h(26.0)
                            .px(12.0)
                            .radius(6.0)
                            .center_y()
                            .fill(ok.alpha(0.85))
                            .child(text("允许一次").font(type_::LABEL).color(Color::WHITE))
                            .on_press(move |s: &mut State| s.answer_waterfall(&eid_allow, true)),
                    );
            }
            None => {
                actions = actions.child(
                    text("（此客户端未持有该审批的应答句柄——可能已被其他客户端回答或句柄未到达）")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                );
            }
        }
        card = card.child(actions);
    }

    row()
        .key(format!("tl-{}", r.id))
        .w_full()
        .py(3.0)
        .gap(8.0)
        .child(text("审批").font(type_::LABEL).color(warn).w(28.0))
        .child(card)
}

/// markdown 渲染样式：neutral 派生自同一套 tok::theme(true)（shell 硬编码 dark），
/// 颜色/字体与 shell 其余部分同源。纯数据构造，thread_local 缓存一份避免逐行重建。
fn md_style(dark: bool) -> MarkdownStyle {
    // dark 启动时定型（system_dark 一次性检测），每次构造代价可忽略——调用点在 memo 内。
    MarkdownStyle::neutral(dark)
}

/// 助手文本行的 markdown 渲染。行级 memo：版本 = (文本, streaming)——
/// 定稿行内容不变时跨提交零重建（rune-kit 内部还有 parse_cached/语法高亮缓存二级兜底，
/// markdown 自己的 render  memo 只覆盖非 streaming 行，行级 memo 对两者一致生效）；
/// streaming 行（open step 内，仍被同 step 重发替换）在工具执行/指示动画节拍期间
/// 内容不变同样命中，不会被 3fps tick 拖着重建。
/// 链接点击走 on_link——http/https 白名单外不开（LLM 输出是不可信输入，
/// javascript:/file: 等 scheme 必须拦截）；handler 无捕获，memo 纯数据子树性质不变。
/// memo 会把根元素 key 命名为 md-{row.id}——正好满足 markdown 文档「多个同屏时
/// 给每个 Markdown 根自己的 key」的要求，无需再手动 key。
fn assistant_md(r: &reduce::Row, streaming: bool, dark: bool) -> El {
    rune::memo::memo(
        format!("md-{}", r.id),
        (&r.text, streaming),
        || {
            let style = md_style(dark);
            Markdown::new(r.text.as_str())
                .streaming(streaming)
                .selectable(true)
                .wrap_anywhere(true)
                // 代码块复制：code_frame 包装每个 fence 卡片——头部行右侧小按钮
                // 经 Tx::copy 落剪贴板（rune 实证写入 API）。index 是文档内稳定
                // 位置键（流式只 append 后块）；lang 小字是官方同构的信息呈示。
                .code_frame(move |card, c| {
                    let th = tok::theme(dark);
                    let src_owned = c.source.to_string();
                    let header = row()
                        .w_full()
                        .px(8.0)
                        .py(2.0)
                        .center_y()
                        .child(
                            text(c.language.unwrap_or("").to_string())
                                .font(type_::LABEL)
                                .color(th.text_secondary.alpha(0.6)),
                        )
                        .child(spacer())
                        .child(
                            row()
                                .key(format!("copy-code-{}", c.index))
                                .role("button")
                                .label("复制代码")
                                .focusable(true)
                                .h(18.0)
                                .px(6.0)
                                .radius(3.0)
                                .center_y()
                                .fill(th.control_off.alpha(0.5))
                                .child(text("复制").font(type_::LABEL).color(th.text_secondary))
                                .on_press_tx(move |_s: &mut State, tx| {
                                    tx.copy(src_owned.clone());
                                }),
                        );
                    col().key(format!("code-{}", c.index)).w_full().child(header).child(card)
                })
                .on_link(|_s: &mut State, url: &str| {
                    if url.starts_with("http://") || url.starts_with("https://") {
                        open_in_browser(url);
                    } else {
                        eprintln!("[dsh-shell] 拦截非 http(s) 链接: {}", &url[..url.len().min(80)]);
                    }
                })
                .render(&style)
                .min_w(0.0)
        },
    )
}

fn timeline_row(s: &State, r: &reduce::Row, streaming: bool) -> El {
    let t = tok::theme(s.dark);
    let accent = tok::accent(0, s.dark);
    // 审批卡片是完全自定义行，提前分叉。
    if r.kind == RowKind::Approval
        && let Some(info) = r.approval.as_ref()
    {
        return approval_card(s, r, info);
    }
    // 官方形态裁决：user=右对齐蓝灰气泡（无角色签）；assistant=白底直排零填充；
    // 工具/错误/日志无签小字。label 仅作 a11y 名（视觉不渲染）。
    let (_label, color, fill) = match r.kind {
        RowKind::User => ("你", t.text, if s.dark { accent.alpha(0.13) } else { t.hover }),
        RowKind::Assistant => ("dsh", t.text, Color::TRANSPARENT),
        RowKind::Reasoning => ("思考", t.text_secondary, Color::TRANSPARENT),
        RowKind::Tool => ("工具", tok::accent(4, s.dark), Color::TRANSPARENT),
        RowKind::Error => ("错误", tok::accent(2, s.dark), Color::TRANSPARENT),
        RowKind::Boundary => ("", t.text_secondary.alpha(0.8), Color::TRANSPARENT),
        RowKind::Log => ("·", t.text_secondary.alpha(0.75), Color::TRANSPARENT),
        RowKind::Approval => unreachable!(),
    };
    if r.kind == RowKind::Boundary {
        // 官方完成徽章：居中灰小字，无分隔线（画布呼吸感）。
        // 官方完成徽章：左对齐灰小字+展开箭头（点击展开 turn 明细为后续余地）。
        let bid = r.id;
        let collapsed = s.collapsed_chat_turns.contains(&bid);
        let arrow = if collapsed { "▸" } else { "⌄" };
        return row()
            .key(format!("tl-{}", r.id))
            .role("button")
            .label(format!("{}——点击展开或收起本回合工作明细", r.text))
            .focusable(true)
            .w_full()
            .py(6.0)
            .px(4.0)
            .child(text(format!("{} {}", r.text, arrow)).font(type_::LABEL).color(t.text_secondary.alpha(0.65)))
            .on_press(move |s: &mut State| {
                if !s.collapsed_chat_turns.remove(&bid) {
                    s.collapsed_chat_turns.insert(bid);
                }
            });
    }
    let font = match r.kind {
        RowKind::Log | RowKind::Reasoning | RowKind::Tool => type_::LABEL.lh(17.0),
        _ => type_::BODY.lh(20.0),
    };
    // 助手行走 markdown 渲染（streaming 标记来自 open step 区间，见 main_area）；
    // 其余行保持纯文本。markdown 行不做 reasoning 式截断——长文由 memo+parse 缓存扛。
    let content = if r.kind == RowKind::Assistant {
        assistant_md(r, streaming, s.dark)
    } else {
        // 思维链默认截断（点击行展开全文——官方 thinking 展开等价面）。
        let expanded = r.kind == RowKind::Reasoning && s.expanded_reasoning.contains(&r.id);
        let body = if r.kind == RowKind::Reasoning && r.text.len() > 500 && !expanded {
            format!("{}…（思考链共 {} 字符——点击展开）", reduce::floor_char_boundary(&r.text, 500), r.text.len())
        } else {
            r.text.clone()
        };
        text(body).font(font).color(color).selectable(true).w_full().wrap()
    };
    // 工具行展开：点击摘要行 toggle——展开块给出 args/result 全文（32KB 上限，
    // reducer 截断注记）。等宽字体感由 LABEL 小字号+第二色 approximating
    //（rune 字体栈前尚无 mono token——round-4 范围不引新 token）。
    let expanded = s.expanded_tools.contains(&r.id);
    let is_user = r.kind == RowKind::User;
    let mut body_col = col()
        .radius(if is_user { 14.0 } else { 8.0 })
        .px(if is_user { 12.0 } else { 10.0 })
        .py(if is_user { 7.0 } else { 6.0 })
        .fill(fill)
        .child(content);
    if r.kind == RowKind::Reasoning && r.text.len() > 500 {
        let rid = r.id;
        body_col = body_col
            .key(format!("reasoning-{rid}"))
            .role("button")
            .label("思考链——点击展开或收起全文")
            .focusable(true)
            .on_press(move |s: &mut State| {
                if !s.expanded_reasoning.remove(&rid) {
                    s.expanded_reasoning.insert(rid);
                }
            });
    }
    if !is_user {
        body_col = body_col.grow(1.0).min_w(0.0);
    }
    // 消息级 Copy（官方 UX：user/assistant 行都有）——复制原文进剪贴板，
    // 与代码块复制同 Tx::copy 道。助手行与 feedback 同排；user 行独立小行。
    let copy_btn = |id: u64, body: String| {
        row()
            .key(format!("copy-msg-{id}"))
            .role("button")
            .label("复制消息")
            .focusable(true)
            .h(18.0)
            .px(5.0)
            .radius(3.0)
            .center_y()
            .child(text("📋").font(type_::LABEL).color(t.text_secondary.alpha(0.8)))
            .on_press_tx(move |_s: &mut State, tx| {
                tx.copy(body.clone());
            })
    };
    // 官方用户行 meta 在泡外右下（复制+时刻横排）——气泡本体只装内容。
    let mut user_meta: Option<rune::El> = None;
    if r.kind == RowKind::User {
        let mut urow = row().w_full().pt(2.0).gap(6.0).center_y().child(spacer());
        if let Some(ms) = r.time {
            let abs = abs_time(ms);
            if !abs.is_empty() {
                urow = urow.child(text(abs).font(type_::LABEL).color(t.text_secondary.alpha(0.55)));
            }
        }
        urow = urow.child(copy_btn(r.id, r.text.clone()));
        user_meta = Some(urow.into());
    }
    // messageFeedback thumbs：assistant 行且带 message.id 时渲染——
    // 小按钮常驻（hover 显隐在 rune 无成熟机制，常驻低成本可发现）。
    if r.kind == RowKind::Assistant
        && let Some(mid) = &r.message_id
    {
        let cur = s.feedback.get(mid).map(|(rating, _)| rating.as_str());
        let mut fb = row().gap(4.0).pt(4.0).child(copy_btn(r.id, r.text.clone()));
        // 分支钮（官方「Branch into a new conversation」等价面）：session/fork
        // atSeq=本行事件 seq——在该消息处切开派生新会话；wire schema 实证可选参。
        if let (Some(seq), Some(sel)) = (r.seq, s.selected.clone()) {
            fb = fb.child(
                row()
                    .key(format!("branch-{}", r.id))
                    .role("button")
                    .label("分支为新会话")
                    .focusable(true)
                    .h(18.0)
                    .px(5.0)
                    .radius(3.0)
                    .center_y()
                    .child(text("🌿").font(type_::LABEL).color(t.text_secondary.alpha(0.8)))
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::ForkSession { session_id: sel.clone(), at_seq: Some(seq) });
                    }),
            );
        }
        for (glyph, rating, tip) in [("👍", "positive", "好评"), ("👎", "negative", "差评")] {
            let on = cur == Some(rating);
            let mid_c = mid.clone();
            fb = fb.child(
                row()
                    .key(format!("fb-{rating}-{}", r.id))
                    .role("button")
                    .label(format!("{tip}此条回复"))
                    .focusable(true)
                    .h(20.0)
                    .px(6.0)
                    .radius(4.0)
                    .center_y()
                    .fill(if on { accent.alpha(0.5) } else { Color::TRANSPARENT })
                    .child(
                        text(glyph)
                            .font(type_::LABEL)
                            .color(if on { t.text } else { t.text_secondary.alpha(0.55) }),
                    )
                    .on_press(move |s: &mut State| s.toggle_feedback(mid_c.clone(), rating)),
            );
        }
        // per-message 用量（官方 meta 行「用量 12.2K tok」）——inputTokens 紧凑式。
        if let Some(inp) = r.usage_input {
            fb = fb.child(
                text(format!("用量 {} tok", fmt_tokens(inp)))
                    .font(type_::LABEL)
                    .color(t.text_secondary.alpha(0.55)),
            );
        }
        if let Some(ms) = r.time {
            let abs = abs_time(ms);
            if !abs.is_empty() {
                fb = fb.child(text(abs).font(type_::LABEL).color(t.text_secondary.alpha(0.55)));
            }
        }
        body_col = body_col.child(fb);
    }
    if expanded
        && let Some(ti) = &r.tool
    {
        let mono = type_::LABEL.lh(16.0);
        let mut detail = col().w_full().gap(4.0).py(4.0);
        // callId 小字标注：与 capture/日志排查关联的键。
        if !ti.call_id.is_empty() {
            detail = detail.child(
                text(format!("callId: {}", ti.call_id)).font(mono).color(t.text_secondary.alpha(0.6)).selectable(true),
            );
        }
        if let Some(fp) = extract_file_path(&ti.args_full) {
            // 官方工具卡文件引用可点（openReference）——内联预览等价面。
            let cwd = s
                .sessions
                .iter()
                .find(|x| Some(&x.id) == s.selected.as_ref())
                .map(|x| x.cwd.clone())
                .unwrap_or_default();
            let base = fp.rsplit(['/', '\\']).next().unwrap_or(&fp).to_string();
            detail = detail.child(
                row()
                    .key(format!("toolfp-{}", r.id))
                    .role("button")
                    .label(format!("预览文件 {base}"))
                    .focusable(true)
                    .h(20.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(4.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.4))
                    .help(fp.clone())
                    .child(text(format!("📄 {base}")).font(type_::LABEL).color(t.text))
                    .on_press(move |s: &mut State| {
                        s.preview = Some(load_preview(&fp, &cwd));
                    }),
            );
        }
        if !ti.args_full.trim().is_empty() && ti.args_full != "{}" {
            detail = detail.child(
                text(format!("args: {}", ti.args_full))
                    .font(mono)
                    .color(t.text_secondary)
                    .selectable(true)
                    .w_full()
                    .wrap(),
            );
        }
        match &ti.result_full {
            Some((full, is_err)) => {
                detail = detail.child(
                    text(full.clone())
                        .font(mono)
                        .color(if *is_err { tok::accent(2, s.dark) } else { t.text })
                        .selectable(true)
                        .w_full()
                        .wrap(),
                );
            }
            None => {
                detail = detail.child(text("（结果未达）").font(mono).color(t.text_secondary));
            }
        }
        body_col = body_col.child(
            col()
                .w_full()
                .pt(6.0)
                .child(el().h(1.0).w_full().fill(t.separator))
                .child(detail),
        );
    }

    // 角色签列废弃（官方无此物——气泡方位即语义）。a11y 名随行走。
    let mut rowel = if is_user {
        // 用户气泡：右对齐，max_w 帽宽——spacer 推右；meta 行泡外下方同帽宽。
        let mut bubble_wrap = col().child(el().max_w(620.0).child(body_col));
        if let Some(meta) = user_meta {
            bubble_wrap = bubble_wrap.child(el().max_w(620.0).child(meta));
        }
        row()
            .key(format!("tl-{}", r.id))
            .w_full()
            .py(3.0)
            .child(spacer())
            .child(bubble_wrap)
    } else {
        row()
            .key(format!("tl-{}", r.id))
            .w_full()
            .py(3.0)
            .child(body_col)
    };
    // 仅工具行（有展开负载的）可点 toggle；其余行无交互不装按钮语义。
    if r.tool.is_some() {
        let rid = r.id;
        rowel = rowel
            .role("button")
            .label(if expanded { "收起工具详情" } else { "展开工具详情" })
            .focusable(true)
            .on_press(move |s: &mut State| {
                if !s.expanded_tools.remove(&rid) {
                    s.expanded_tools.insert(rid);
                }
            });
    }
    rowel
}

/// 工作指示行（尾部）：相位文案 + 三拍走点动画（tick 由 poll 按 clock 推进）。
fn working_row(s: &State) -> El {
    let t = tok::theme(s.dark);
    let label = s.timeline.working.as_ref().map(|w| w.label()).unwrap_or_else(|| "正在工作".to_string());
    let dots = match s.tick % 4 {
        0 => "   ",
        1 => "·  ",
        2 => "·· ",
        _ => "···",
    };
    row()
        .key("working")
        .w_full()
        .py(3.0)
        .gap(8.0)
        .child(text("·").font(type_::LABEL).color(t.text_secondary).w(28.0))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .radius(8.0)
                .px(10.0)
                .py(6.0)
                .fill(t.control_off.alpha(0.3))
                .child(
                    text(format!("{label}{dots}"))
                        .font(type_::LABEL.lh(17.0))
                        .color(t.text_secondary),
                ),
        )
}

fn sidebar(s: &State) -> El {
    let t = tok::theme(s.dark);
    let mut list = col().w_full().px(8.0).py(6.0).gap(2.0);
    let mut visible = 0usize;
    // 搜索模式：结果集驱动行（snippet 取代 id 行——内容匹配的上下文证据）。
    // 结果集属于已提交 query；输入框被清空即退回普通列表（见 on_input_change）。
    let search_active = s.search_results.is_some() && !s.search_edit.text.trim().is_empty();
    if search_active {
        let (_, items) = s.search_results.as_ref().unwrap();
        for (row_i, (sid, snippet)) in items.iter().enumerate() {
            visible += 1;
            let title = s.sessions.iter().find(|x| &x.id == sid)
                .map(|x| if x.title.is_empty() { format!("会话 {}", &x.id[..x.id.len().min(8)]) } else { x.title.clone() })
                .unwrap_or_else(|| sid.clone());
            let on = s.selected.as_deref() == Some(sid.as_str());
            let id_sel = sid.clone();
            let snip = snippet.chars().take(120).collect::<String>();
            list = list.child(
                row()
                    .key(format!("search-{row_i}"))
                    .role("button")
                    .label(title.clone())
                    .w_full()
                    .px(10.0).py(5.0)
                    .gap(4.0)
                    .radius(6.0)
                    .center_y()
                    .fill(if on { if s.dark { tok::accent(0, s.dark).alpha(0.85) } else { t.hover } } else { Color::TRANSPARENT })
                    .child(
                        col()
                            .grow(1.0).gap(1.0).min_w(0.0)
                            .child(text(title).font(type_::BODY).color(if on && s.dark { Color::WHITE } else { t.text }).truncate())
                            .child(text(snip).font(type_::LABEL).color(if on { Color::WHITE.alpha(0.7) } else { t.text_secondary.alpha(0.8) }).truncate()),
                    )
                    .on_press(move |s: &mut State| s.select_session(id_sel.clone())),
            );
        }
    } else {
        // 最近活跃降序：api-session/activity 脉冲 + added 的 updatedAt 驱动——
        // 官方客户端同构行为，正在生成/刚用过的会话自然上浮。
        // 键保持位置序（session-{位置}）：重排=原位内容更新而非元素搬迁，无跳变。
        let mut order: Vec<usize> = (0..s.sessions.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(s.sessions[i].updated_at));
        // subagent 分组（wire 实证：api-session/added 携 parentSessionId/origin:"subagent"）——
        // 子会话紧随父会话渲染而非按活跃序散落：父子是语义单元，用户找子会话的
        // 心智模型是「那次任务派生的」而非「某个时间点活跃的」。孤儿（父缺席/
        // 已归档）降级为普通行按活跃序原位渲染——不设人工孤儿区。
        let live: std::collections::HashSet<&str> = s
            .sessions
            .iter()
            .filter(|x| !s.archived.contains(&x.id))
            .map(|x| x.id.as_str())
            .collect();
        let has_live_parent = |i: usize| {
            !s.sessions[i].parent_id.is_empty() && live.contains(s.sessions[i].parent_id.as_str())
        };
        let mut grouped: Vec<usize> = Vec::new();
        let mut placed = vec![false; s.sessions.len()];
        for &i in &order {
            if placed[i] || s.archived.contains(&s.sessions[i].id) || has_live_parent(i) {
                continue;
            }
            grouped.push(i);
            placed[i] = true;
            for &j in &order {
                if !placed[j] && !s.archived.contains(&s.sessions[j].id) && s.sessions[j].parent_id == s.sessions[i].id {
                    grouped.push(j);
                    placed[j] = true;
                }
            }
        }
        for &i in &order {
            if !placed[i] && !s.archived.contains(&s.sessions[i].id) {
                grouped.push(i);
            }
        }
        // cwd 分组（官方 workspace 树的务实等价面）：分组键=顶层会话 cwd
        // （子会话随父），组序=组内最新活跃，组内仍 updated_at 倒序。
        // 仅一组时不渲染组头（零信息噪声）；空 cwd 落「其他」组尾。
        // workspace 查找（路径归一化比较——canonical path vs session cwd 的
        // 斜杠/大小写/尾分隔差异防御；wire 实证 path 是 fs.realpath 结果）。
        let norm_path = |p: &str| -> String {
            p.replace('\\', "/").trim_end_matches('/').to_lowercase()
        };
        let ws_for = |cwd: &str| -> Option<&net::WorkspaceInfo> {
            if cwd.is_empty() {
                return None;
            }
            let n = norm_path(cwd);
            s.workspaces.iter().find(|w| !w.path.is_empty() && norm_path(&w.path) == n)
        };
        let group_key = |i: usize| -> String {
            let info = &s.sessions[i];
            if !info.parent_id.is_empty() {
                if let Some(p) = s.sessions.iter().find(|x| x.id == info.parent_id) {
                    return p.cwd.clone();
                }
            }
            info.cwd.clone()
        };
        let multi_group = {
            let mut keys = std::collections::HashSet::new();
            for &i in &grouped {
                keys.insert(group_key(i));
            }
            keys.len() > 1
        };
        let mut group_order: Vec<String> = Vec::new();
        for &i in &grouped {
            let k = group_key(i);
            if !group_order.contains(&k) {
                group_order.push(k);
            }
        }
        let mut row_i = 0usize;
        // 📌 置顶专节（pin 的核心价值是快速可达——埋进低位 cwd 组等于没 pin，
        // row-93 实证教训）。pinned 数组序即权威次序（most-recent-first）。
        let pinned_rows: Vec<usize> = s
            .pinned
            .iter()
            .filter_map(|pid| s.sessions.iter().position(|x| &x.id == pid))
            .collect();
        if !pinned_rows.is_empty() {
            list = list.child(
                row()
                    .key("pinned-hdr")
                    .w_full()
                    .h(24.0)
                    .px(8.0)
                    .center_y()
                    .child(text(format!("📌 已置顶（{}）", pinned_rows.len())).font(type_::LABEL).color(t.text_secondary)),
            );
            for i in pinned_rows {
                visible += 1;
                list = list.child(session_row(s, &s.sessions[i], row_i));
                row_i += 1;
            }
        }
        for gk in &group_order {
            let mut members: Vec<usize> = grouped
                .iter()
                .copied()
                .filter(|&i| group_key(i) == *gk && !s.pinned.iter().any(|x| x == &s.sessions[i].id))
                .collect();
            // workspace 成员序（手工序权威——insertSessionBefore/新会话 prepend
            // 的宿主语义）；子会话继承父 rank 保邻接，未入列者 MAX 沉底。
            if let Some(ws) = ws_for(gk) {
                members.sort_by_key(|&i| {
                    let info = &s.sessions[i];
                    ws.session_ids
                        .iter()
                        .position(|x| x == &info.id)
                        .or_else(|| {
                            if info.parent_id.is_empty() {
                                None
                            } else {
                                ws.session_ids.iter().position(|x| x == &info.parent_id)
                            }
                        })
                        .unwrap_or(usize::MAX)
                });
            }
            // 单组不渲染组头——折叠态必须一并失效（否则成员全隐且无展开路径）。
            let collapsed = multi_group && s.collapsed_groups.contains(gk);
            if multi_group {
                let label = if gk.is_empty() {
                    "其他".to_string()
                } else if let Some(ws) = ws_for(gk) {
                    // workspace 注册标题（用户可 rename——官方 workspace 树形态）。
                    // default-workspace 自动标题按官方 workspaceDisplayTitle 规则
                    // 本地化显示（types 实证：自动标题在 UI 层读作本地化默认名）。
                    if ws.title == "default-workspace" {
                        "默认工作区".to_string()
                    } else {
                        ws.title.clone()
                    }
                } else {
                    let norm = gk.replace('\\', "/");
                    norm.rsplit('/').find(|x| !x.is_empty()).unwrap_or(&norm).to_string()
                };
                let arrow = if collapsed { "▸" } else { "▾" };
                let gk_c = gk.clone();
                // workspace 组头的行内重命名（✎ 钮触发——官方 workspace 管理
                // 等价面）。编辑态整行替换为输入框+✓/×（会话重命名同构）。
                let ws_hit = ws_for(gk).map(|w| (w.id.clone(), w.title.clone()));
                if let Some((ws_id, _)) = &ws_hit
                    && s.renaming_ws.as_deref() == Some(ws_id.as_str())
                {
                    let id_commit = ws_id.clone();
                    let id_commit2 = ws_id.clone();
                    let field = text_input(&s.rename_edit, type_::BODY)
                        .key(format!("wsrename-input-{gk}"))
                        .label("重命名工作区")
                        .grow(1.0)
                        .color(t.text)
                        .on_edit(|s: &mut State| &mut s.rename_edit)
                        .on_submit(move |s: &mut State, _tx| {
                            commit_ws_rename(s, &id_commit);
                        });
                    list = list.child(
                        row()
                            .key(format!("group-{gk}"))
                            .w_full()
                            .h(24.0)
                            .px(8.0)
                            .gap(4.0)
                            .center_y()
                            .child(field)
                            .child(
                                row()
                                    .key(format!("wsrename-yes-{gk}"))
                                    .role("button")
                                    .label("确认重命名工作区")
                                    .focusable(true)
                                    .h(20.0).px(6.0).radius(3.0).center_y()
                                    .fill(tok::accent(0, s.dark).alpha(0.75))
                                    .child(text("✓").font(type_::LABEL).color(Color::WHITE))
                                    .on_press(move |s: &mut State| commit_ws_rename(s, &id_commit2)),
                            )
                            .child(
                                row()
                                    .key(format!("wsrename-no-{gk}"))
                                    .role("button")
                                    .label("取消重命名工作区")
                                    .focusable(true)
                                    .h(20.0).px(6.0).radius(3.0).center_y()
                                    .fill(t.control_off.alpha(0.6))
                                    .child(text("×").font(type_::LABEL).color(t.text_secondary))
                                    .on_press(|s: &mut State| {
                                        s.renaming_ws = None;
                                        s.rename_edit = TextEdit::default();
                                    }),
                            ),
                    );
                } else {
                    let mut hdr = row()
                        .key(format!("group-{gk}"))
                        .role("button")
                        .label(format!("{label}（{arrow} {count} 个会话）", count = members.len()))
                        .focusable(true)
                        .w_full()
                        .h(24.0)
                        .px(8.0)
                        .gap(6.0)
                        .radius(4.0)
                        .center_y()
                        .child(
                        text(if ws_hit.is_some() {
                            format!("{arrow} 📁 {label}")
                        } else {
                            format!("{arrow} {label}")
                        })
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                    );
                    // workspace 注册组才给 ✎——cwd 回落组无注册实体可改名。
                    if let Some((ws_id, ws_title)) = &ws_hit {
                        let ws_id2 = ws_id.clone();
                        let seed = ws_title.clone();
                        hdr = hdr.child(
                            row()
                                .key(format!("wsrename-arm-{gk}"))
                                .role("button")
                                .label("重命名工作区")
                                .focusable(true)
                                .h(16.0).px(3.0).radius(3.0).center_y()
                                .child(text("✎").font(type_::LABEL).color(t.text_secondary.alpha(0.6)))
                                .on_press(move |s: &mut State| {
                                    s.renaming_ws = Some(ws_id2.clone());
                                    let mut edit = TextEdit::default();
                                    edit.insert(&seed);
                                    let len = edit.text.len();
                                    edit.set_selection(0, len);
                                    s.rename_edit = edit;
                                }),
                        );
                    } else if !gk.is_empty() {
                        // 未注册 cwd 组：＋ 注册为工作区（官方 Add workspace 的
                        // 上下文等价面——create-or-resolve 幂等，upsert 回声即转正）。
                        let path = gk.clone();
                        hdr = hdr.child(
                            row()
                                .key(format!("wscreate-{gk}"))
                                .role("button")
                                .label("注册为工作区")
                                .focusable(true)
                                .h(16.0).px(3.0).radius(3.0).center_y()
                                .child(text("＋").font(type_::LABEL).color(t.text_secondary.alpha(0.6)))
                                .on_press(move |s: &mut State| {
                                    s.send(Cmd::CreateWorkspace { path: path.clone() });
                                }),
                        );
                    }
                    list = list.child(
                        hdr.child(spacer())
                            .child(text(format!("{}", members.len())).font(type_::LABEL).color(t.text_secondary.alpha(0.5)))
                            .on_press(move |s: &mut State| {
                                if !s.collapsed_groups.remove(&gk_c) {
                                    s.collapsed_groups.insert(gk_c.clone());
                                }
                            }),
                    );
                }
            }
            if !collapsed {
                // 官方组内封顶：默认显 5 条，余者收进「展开其余 N 个会话」链——
                // 大组（92 会话的 rune 组）不再压占整个侧栏视口。
                let cap = 5;
                let expanded = s.expanded_groups.contains(gk);
                let show = if expanded { members.len() } else { members.len().min(cap) };
                for i in members.iter().take(show) {
                    visible += 1;
                    list = list.child(session_row(s, &s.sessions[*i], row_i));
                    row_i += 1;
                }
                if members.len() > show {
                    let rest = members.len() - show;
                    let gk_e: String = gk.clone();
                    list = list.child(
                        row()
                            .key(format!("expand-{gk}"))
                            .role("button")
                            .label(format!("展开其余 {rest} 个会话"))
                            .focusable(true)
                            .w_full()
                            .h(24.0)
                            .px(22.0)
                            .center_y()
                            .child(text(format!("展开其余 {rest} 个会话")).font(type_::LABEL).color(t.text_secondary.alpha(0.7)))
                            .on_press(move |s: &mut State| {
                                s.expanded_groups.insert(gk_e.clone());
                            }),
                    );
                }
            }
        }
    }
    if visible == 0 {
        list = list.child(
            text(if !s.sessions.is_empty() {
                "全部已归档"
            } else if matches!(s.conn, Conn::Ready(_)) {
                "没有会话"
            } else {
                "加载中…"
            })
                .font(type_::LABEL)
                .color(t.text_secondary)
                .px(4.0)
                .py(6.0),
        );
    }
    // 归档箱（官方 archived 管理等价面）：底部折叠节——标题来自本地留档
    // 缓存（wire 实证 echo 只有 id）；未知标题回退 id 片段仍可直接恢复。
    // 固定底栏渲染（滚动容器外）——stick_bottom 修复后视口聚顶，
    // 箱留在滚区里会被推出视口；固定底栏保证始终可达。
    let mut bin = col().w_full().px(8.0).py(4.0).gap(2.0);
    if !s.archived.is_empty() {
        let count = s.archived.len();
        let arrow = if s.archive_bin_open { "▾" } else { "▸" };
        bin = bin.child(
            row()
                .key("archive-bin")
                .role("button")
                .label(format!("已归档（{arrow} {count} 个会话）"))
                .focusable(true)
                .w_full()
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .radius(4.0)
                .center_y()
                .child(text(format!("{arrow} 已归档")).font(type_::LABEL).color(t.text_secondary))
                .child(spacer())
                .child(text(format!("{count}")).font(type_::LABEL).color(t.text_secondary.alpha(0.5)))
                .on_press(|s: &mut State| s.archive_bin_open = !s.archive_bin_open),
        );
        if s.archive_bin_open {
            for id in s.archived.iter() {
                let (title, _) = s.archive_meta.get(id).cloned().unwrap_or_default();
                let label = if title.is_empty() {
                    format!("会话 {}", &id[..id.len().min(12)])
                } else {
                    title
                };
                let id_restore = id.clone();
                bin = bin.child(
                    row()
                        .key(format!("archived-{id}"))
                        .w_full()
                        .h(28.0)
                        .px(10.0)
                        .gap(6.0)
                        .radius(4.0)
                        .center_y()
                        .child(
                            text(label)
                                .font(type_::LABEL)
                                .color(t.text_secondary)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(
                            row()
                                .key(format!("restore-{id}"))
                                .role("button")
                                .label("恢复归档会话")
                                .focusable(true)
                                .h(20.0)
                                .px(6.0)
                                .radius(4.0)
                                .center_y()
                                .fill(t.control_off.alpha(0.5))
                                .child(text("恢复").font(type_::LABEL).color(tok::accent(0, s.dark)))
                                .on_press(move |s: &mut State| {
                                    s.send(Cmd::UnarchiveSession { session_id: id_restore.clone() });
                                }),
                        ),
                );
            }
        }
    }
    col()
        .w(230.0)
        .h_full()
        .fill(t.card)
        .child(
            // 官方品牌头：deepseek HARNESS 字标（HARNESS 小胶囊后缀）。
            row()
                .w_full()
                .h(40.0)
                .px(12.0)
                .gap(5.0)
                .center_y()
                .child(text("deepseek").font(type_::TITLE).color(t.text))
                .child(
                    row()
                        .px(4.0)
                        .h(14.0)
                        .radius(3.0)
                        .center_y()
                        .fill(t.text)
                        .child(text("HARNESS").font(type_::SECTION).color(t.card)),
                )
                .child(spacer())
                .child(
                    // 刷新降格为图标钮（官方无此物但功能保留——重拉会话列表）。
                    row()
                        .key("refresh")
                        .role("button")
                        .label("刷新")
                        .focusable(true)
                        .h(22.0)
                        .px(5.0)
                        .radius(4.0)
                        .center_y()
                        .child(text("⟳").font(type_::BODY).color(t.text_secondary))
                        .on_press(|s: &mut State| s.send(Cmd::RefreshSessions)),
                ),
        )
        .child(
            // 官方 nav 行组：插件/自动化任务/更多——壳位（功能页后续立）。
            col()
                .w_full()
                .px(10.0)
                .pb(4.0)
                .gap(1.0)
                .child(nav_row("nav-plugins", "插件", "✦", t, s.dark))
                .child(nav_row("nav-tasks", "自动化任务", "◷", t, s.dark))
                .child(nav_row("nav-more", "更多", "⋯", t, s.dark)),
        )
        .child(
            // 官方新会话大钮：全宽浅色圆角，+号居中——侧栏第一行动作。
            row()
                .w_full()
                .px(10.0)
                .pb(4.0)
                .child(
                    row()
                        .key("new-session")
                        .role("button")
                        .label("新会话")
                        .focusable(true)
                        .w_full()
                        .h(32.0)
                        .radius(8.0)
                        .center()
                        .fill(t.hover)
                        .child(text("+ 新会话").font(type_::BODY).color(t.text))
                        .on_press(|s: &mut State| {
                            let cwd = s.new_session_cwd.text.trim().to_string();
                            s.send(Cmd::CreateSession { cwd });
                        }),
                ),
        )
        .child(
            if s.cwd_input_open {

            // 新会话工作目录：单行输入，空 = host 默认。编码助手的基本面——
            // 会话指向哪个项目目录决定 agent 能看见什么。
            row()
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .child(
                    text("cwd")
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .key("cwd-collapse")
                        .role("button")
                        .label("收起目录输入")
                        .focusable(true)
                        .on_press(|s: &mut State| s.cwd_input_open = false),
                )
                .child(
                    text_input(&s.new_session_cwd, type_::LABEL)
                        .key("new-session-cwd")
                        .label("新会话工作目录")
                        .single_line()
                        .grow(1.0)
                        .color(t.text)
                        .placeholder("新会话目录（空=默认）", t.text_secondary.alpha(0.6))
                        .on_edit(|s: &mut State| &mut s.new_session_cwd),
                )
                .child(
                    // 原生目录选择器（rune file_dialog——Windows IFileOpenDialog）。
                    row()
                        .key("cwd-browse")
                        .role("button")
                        .label("浏览工作目录")
                        .focusable(true)
                        .h(22.0)
                        .px(6.0)
                        .radius(4.0)
                        .center_y()
                        .child(text("📁").font(type_::LABEL))
                        .on_press_tx(|_s: &mut State, tx| {
                            let options = rune::FileDialogOptions { title: "选择工作目录".into(), ..Default::default() };
                            tx.open_folder(options, |s: &mut State, result, _| {
                                if let Ok(Some(path)) = result {
                                    let mut edit = TextEdit::default();
                                    edit.insert(&path.display().to_string());
                                    s.new_session_cwd = edit;
                                }
                            });
                        }),
                )
            } else {
                // 收起态：纤细开关行（官方侧栏无 cwd 常驻输入——功能经此展开）。
                row()
                    .w_full()
                    .h(18.0)
                    .px(10.0)
                    .child(
                        row()
                            .key("cwd-toggle")
                            .role("button")
                            .label("指定新会话工作目录")
                            .focusable(true)
                            .px(4.0)
                            .h(16.0)
                            .radius(3.0)
                            .center_y()
                            .child(text("▸ 指定目录").font(type_::LABEL).color(t.text_secondary.alpha(0.6)))
                            .on_press(|s: &mut State| s.cwd_input_open = true),
                    )
            }
        )
        .child(
            // 全文搜索：Enter 提交 RPC（session/search 搜内容非只标题——
            // 找「哪个会话讨论过 X」）；清空输入即退出结果模式。
            row()
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .child(text("⌕").font(type_::LABEL).color(t.text_secondary))
                .child(
                    text_input(&s.search_edit, type_::LABEL)
                        .key("session-search")
                        .label("搜索会话内容")
                        .single_line()
                        .grow(1.0)
                        .color(t.text)
                        .placeholder("搜索会话内容，Enter…", t.text_secondary.alpha(0.6))
                        .on_edit(|s: &mut State| &mut s.search_edit)
                        .on_input_change(|s: &mut State, _tx| {
                            // 清空即退出结果模式（普通列表回归）；非空编辑保留旧结果
                            // 直到新提交——避免逐键清屏的闪烁感。
                            if s.search_edit.text.trim().is_empty() {
                                s.search_results = None;
                            }
                        })
                        .on_submit(|s: &mut State, _tx| {
                            let q = s.search_edit.text.trim().to_string();
                            if !q.is_empty() {
                                s.send(Cmd::SearchSessions { query: q });
                            }
                        }),
                ),
        )
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(
            col()
                .key("session-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        )
        .child(bin)
        .child(
            // 官方底部用户卡片：头像位（首字圆）+用户名——余额入 settings 账号节。
            // 未拉到（查询失败静默）不渲染——卡片是锦上添花不是骨位。
            if s.account_name.is_empty() {
                el().w(0.0).h(0.0)
            } else {
                let initial = s.account_name.chars().next().unwrap_or('?').to_string();
                col()
                    .w_full()
                    .child(el().w_full().h(1.0).fill(t.separator))
                    .child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .w(26.0)
                            .h(26.0)
                            .radius(13.0)
                            .center()
                            .fill(tok::accent(0, s.dark).alpha(0.7))
                            .child(text(initial).font(type_::LABEL).color(Color::WHITE)),
                    )
                    .child(
                        col()
                            .gap(1.0)
                            .min_w(0.0)
                            .child(text(s.account_name.clone()).font(type_::LABEL).color(t.text).truncate())
                            .child(text(format!("¥{}", s.account_balance)).font(type_::LABEL).color(t.text_secondary.alpha(0.7))),
                    )
                    )
            },
        )
}

fn main_area(s: &State, layers: &mut Vec<El>) -> El {
    let t = tok::theme(s.dark);
    let title = if !s.timeline.title.is_empty() {
        s.timeline.title.clone()
    } else if let Some(id) = &s.selected {
        format!("会话 {}", &id[..id.len().min(12)])
    } else {
        "未选择会话".to_string()
    };
    // 选中会话的 cwd（emit/list 双源汇总于 sessions 表）——标题栏右侧小字，
    // 一眼确认 agent 在哪个项目目录里干活。
    let mut rows_el = col().w_full().px(12.0).py(10.0).gap(4.0);

    // 顶部「加载更早」行：hasMore 时常驻（手动兜底），加载中禁用态。
    if s.timeline.has_more {
        let label = if s.page_loading { "加载更早消息中…" } else { "↑ 加载更早消息" };
        let mut r = row()
            .key("load-older")
            .role("button")
            .label(label)
            .focusable(true)
            .w_full()
            .h(28.0)
            .radius(6.0)
            .center()
            .fill(t.control_off.alpha(0.5))
            .child(text(label).font(type_::LABEL).color(t.text_secondary));
        if !s.page_loading {
            r = r.on_press(|s: &mut State| s.load_older());
        }
        rows_el = rows_el.child(r);
    }

    // open step 区间内的行仍在流式增长（同 step 重发整段替换）——markdown 开
    // streaming 渲染，未闭合的强调/代码/表格尾巴按「即将成为的样子」画。
    let open = s.timeline.open_rows();
    // 折叠隐藏集：边界收尾语义——回合成员是其前的连续行；
    // 折叠时只隐 Tool/Reasoning 工作行（消息保持可见，官方 collapse chain 语义）。
    let mut chat_hidden: std::collections::HashSet<u64> = std::collections::HashSet::new();
    {
        let mut bucket: Vec<(u64, RowKind)> = Vec::new();
        for r in &s.timeline.rows {
            if r.kind == RowKind::Boundary {
                if s.collapsed_chat_turns.contains(&r.id) {
                    for (id, kind) in &bucket {
                        if matches!(kind, RowKind::Tool | RowKind::Reasoning) {
                            chat_hidden.insert(*id);
                        }
                    }
                }
                bucket.clear();
            } else {
                bucket.push((r.id, r.kind));
            }
        }
    }
    for (i, r) in s.timeline.rows.iter().enumerate() {
        if chat_hidden.contains(&r.id) {
            continue;
        }
        let streaming = open.is_some_and(|(start, end)| i >= start && i < end);
        rows_el = rows_el.child(timeline_row(s, r, streaming));
    }
    // 工作指示行：tail 派生行（不占 reducer 行——它不是历史的一部分）。
    if s.timeline.working.is_some() {
        rows_el = rows_el.child(working_row(s));
    }
    if s.timeline.rows.is_empty() && s.selected.is_some() {
        // 官方空会话是居中问候 hero（非技术噪声）——大字号居中。
        rows_el = rows_el.child(
            col()
                .w_full()
                .pt(120.0)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .center()
                        .child(
                            text("有什么可以帮您？")
                                .font(rune::tok::TextStyle { size: 24.0, weight: 500.0, ..type_::BODY })
                                .color(t.text),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center()
                        .child(
                            text("在下方输入框发消息，/ 调用指令，@ 引用文件或会话")
                                .font(type_::BODY)
                                .color(t.text_secondary),
                        ),
                ),
        );
    } else if s.timeline.rows.is_empty() {
        rows_el = rows_el.child(
            text("选择左侧会话，或点「+ 新会话」开始")
            .font(type_::BODY)
            .color(t.text_secondary)
            .py(8.0),
        );
    }

    // 轨迹账本 v1（官方 TrajectoryTable 的紧凑等价面）：行集派生自
    // timeline rows——seq+绝对时间+种类签+单行摘要；工具行带工具名。
    // 与对话视图同源同序，零额外 wire 成本。
    let mut traj_rows = col().w_full().px(14.0).py(6.0).gap(2.0);
    // 隐藏集：折叠回合的成员行——边界行收尾语义，成员是其之前的连续非边界行。
    let mut hidden: std::collections::HashSet<u64> = std::collections::HashSet::new();
    {
        let mut bucket: Vec<u64> = Vec::new();
        for r in &s.timeline.rows {
            if r.kind == RowKind::Boundary {
                if s.collapsed_turns.contains(&r.id) {
                    hidden.extend(bucket.iter().copied());
                }
                bucket.clear();
            } else {
                bucket.push(r.id);
            }
        }
    }
    for r in &s.timeline.rows {
        if hidden.contains(&r.id) {
            continue;
        }
        let (kind_label, kind_color) = match r.kind {
            RowKind::User => ("用户", tok::accent(0, s.dark)),
            RowKind::Assistant => ("助手", t.text_secondary),
            RowKind::Tool => ("工具", tok::accent(1, s.dark)),
            RowKind::Error => ("错误", tok::accent(2, s.dark)),
            RowKind::Reasoning => ("推理", t.text_secondary.alpha(0.6)),
            RowKind::Boundary => ("边界", t.text_secondary.alpha(0.5)),
            RowKind::Approval => ("审批", tok::accent(1, s.dark)),
            RowKind::Log => ("日志", t.text_secondary.alpha(0.5)),
        };
        let when = r.time.map(abs_time).unwrap_or_default();
        let seq_label = r.seq.map(|q| format!("#{q}")).unwrap_or_default();
        let mut summary = r.text.lines().next().unwrap_or("").trim().to_string();
        if summary.len() > 160 {
            summary = summary.chars().take(160).collect::<String>() + "…";
        }
        if r.kind == RowKind::Boundary {
            // 回合组头（v2 层级第一步）：边界行不再平铺——粗体摘要+顶距+底线，
            // 成员行视觉拱卫其下（官方 TrajectoryTurnHeader 的紧凑等价面）。
            let bid = r.id;
            let collapsed = s.collapsed_turns.contains(&bid);
            let arrow = if collapsed { "▸" } else { "▾" };
            traj_rows = traj_rows.child(
                col()
                    .w_full()
                    .pt(8.0)
                    .child(
                        row()
                            .key(format!("traj-turn-{bid}"))
                            .role("button")
                            .label(format!("{arrow} {summary}"))
                            .focusable(true)
                            .w_full()
                            .h(24.0)
                            .gap(8.0)
                            .center_y()
                            .child(text(arrow).font(type_::LABEL).color(t.text_secondary).w(14.0))
                            .child(text(when).font(type_::LABEL).color(t.text_secondary.alpha(0.6)).w(64.0))
                            .child(text(summary.clone()).font(type_::LABEL).color(t.text).truncate().grow(1.0).min_w(0.0))
                            .on_press(move |s: &mut State| {
                                if !s.collapsed_turns.remove(&bid) {
                                    s.collapsed_turns.insert(bid);
                                }
                            }),
                    )
                    .child(el().w_full().h(1.0).fill(t.separator)),
            );
            continue;
        }
        let rid = r.id;
        let expanded = s.expanded_traj_rows.contains(&rid);
        let body_text = if expanded { r.text.clone() } else { summary };
        let mut member = row()
            .key(format!("traj-row-{rid}"))
            .role("button")
            .label("轨迹行——点击展开或收起全文")
            .focusable(true)
            .w_full()
            .pl(12.0)
            .gap(8.0)
            .center_y()
            .child(text(seq_label).font(type_::LABEL).color(t.text_secondary.alpha(0.5)).w(52.0))
            .child(text(when).font(type_::LABEL).color(t.text_secondary.alpha(0.6)).w(64.0))
            .child(
                row()
                    .px(5.0)
                    .py(1.0)
                    .radius(3.0)
                    .fill(kind_color.alpha(0.14))
                    .child(text(kind_label).font(type_::LABEL).color(kind_color)),
            );
        member = if expanded {
            member.child(text(body_text).font(type_::LABEL).color(t.text).w_full().wrap().selectable(true))
        } else {
            member.h(22.0).child(text(body_text).font(type_::LABEL).color(t.text).truncate().grow(1.0).min_w(0.0))
        };
        traj_rows = traj_rows.child(member.on_press(move |s: &mut State| {
            if !s.expanded_traj_rows.remove(&rid) {
                s.expanded_traj_rows.insert(rid);
            }
        }));
    }
    // 时间线投影（TrajectoryTimeline 紧凑等价面）：回合时长横条——
    // 段序=边界序，段宽∝时长，悬停标签=回合序+毫秒。
    let bounds: Vec<(u64, u64)> = s.timeline.rows.iter()
        .filter(|r| r.kind == RowKind::Boundary)
        .filter_map(|r| r.time.map(|t| (r.id, t)))
        .collect();
    if bounds.len() >= 2 {
        let mut segs: Vec<(u64, u64, bool)> = Vec::new();
        for w in bounds.windows(2) {
            let dur = w[1].1.saturating_sub(w[0].1);
            segs.push((w[1].0, dur, false));
        }
        let total: u64 = segs.iter().map(|s| s.1).sum::<u64>().max(1);
        let mut bar = row().w_full().h(14.0).pb(8.0).gap(1.0);
        for (i, (bid, dur, err)) in segs.iter().enumerate() {
            let flex = (*dur).max(1) as f32 / total as f32;
            let bid = *bid;
            bar = bar.child(
                row()
                    .key(format!("traj-span-{bid}"))
                    .role("button")
                    .label(format!("回合 {}——用时 {}ms", i + 1, dur))
                    .focusable(true)
                    .grow(flex * 100.0)
                    .min_w(6.0)
                    .h(10.0)
                    .radius(2.0)
                    .fill(if *err { tok::accent(2, s.dark) } else { tok::accent(0, s.dark).alpha(0.55) })
                    .on_press(move |s: &mut State| {
                        if !s.collapsed_turns.remove(&bid) {
                            s.collapsed_turns.insert(bid);
                        }
                    }),
            );
        }
        traj_rows = traj_rows.child(bar);
    }

    if s.timeline.rows.is_empty() {
        traj_rows = traj_rows.child(
            text(if s.selected.is_none() { "选择会话查看执行轨迹" } else { "本会话尚无执行记录" })
                .font(type_::BODY)
                .color(t.text_secondary)
                .py(8.0),
        );
    }
    let traj_off = Rc::clone(&s.scroll_off);
    let traj_max = Rc::clone(&s.scroll_max);
    let trajectory = col()
        .key("trajectory-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .on_scroll_offset(move |pos: rune::ScrollPos| {
            traj_off.set(pos.offset[1]);
            traj_max.set(pos.max[1]);
        })
        .child(traj_rows);

    // 自动化任务页 v1（官方 nav 目的地全页）：roster 行表——
    // label+kind+status 色签+progress/detail；空态引导。返回钮退出。
    let mut jobs_body = col().w_full().px(18.0).py(10.0).gap(6.0);
    jobs_body = jobs_body.child(
        row()
            .w_full()
            .h(30.0)
            .center_y()
            .child(text("自动化任务").font(type_::BODY).color(t.text))
            .child(spacer())
            .child(
                row()
                    .key("jobs-close")
                    .role("button")
                    .label("返回会话")
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.5))
                    .child(text("← 返回").font(type_::LABEL).color(t.text_secondary))
                    .on_press(|s: &mut State| s.view_jobs = false),
            ),
    );
    if s.jobs.is_empty() {
        jobs_body = jobs_body.child(
            text("暂无自动化任务——在 composer 用 / 指令或让 Agent 创建定时任务后在此管理")
                .font(type_::BODY)
                .color(t.text_secondary)
                .py(12.0),
        );
    } else {
        for j in &s.jobs {
            let st_color = match j.status.as_str() {
                "running" => tok::accent(0, s.dark),
                "failed" | "error" => tok::accent(2, s.dark),
                _ => t.text_secondary,
            };
            let mut line = format!("{}", j.label);
            if line.is_empty() {
                line = j.id.clone();
            }
            jobs_body = jobs_body.child(
                row()
                    .w_full()
                    .h(30.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .radius(6.0)
                    .fill(t.control_off.alpha(0.25))
                    .child(text(line).font(type_::BODY).color(t.text).truncate().grow(1.0).min_w(0.0))
                    .child(text(j.kind.clone()).font(type_::LABEL).color(t.text_secondary.alpha(0.7)))
                    .child(
                        row()
                            .px(5.0)
                            .py(1.0)
                            .radius(3.0)
                            .fill(st_color.alpha(0.14))
                            .child(text(j.status.clone()).font(type_::LABEL).color(st_color)),
                    )
                    .child(text(j.progress.clone().unwrap_or_default()).font(type_::LABEL).color(t.text_secondary.alpha(0.7))),
            );
        }
    }
    let jobs_page = col()
        .key("jobs-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(jobs_body);

    // 插件页 v1（官方 nav 目的地整页）：兼容层状态卡+设置入口——
    // inventory 是纯客户端面（cordis web runtime，架构性无 wire），
    // 本页诚实呈现可管理面而非伪造列表。
    let mut plugins_body = col().w_full().px(18.0).py(10.0).gap(8.0);
    plugins_body = plugins_body.child(
        row()
            .w_full()
            .h(30.0)
            .center_y()
            .child(text("插件").font(type_::BODY).color(t.text))
            .child(spacer())
            .child(
                row()
                    .key("plugins-close")
                    .role("button")
                    .label("返回会话")
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.5))
                    .child(text("← 返回").font(type_::LABEL).color(t.text_secondary))
                    .on_press(|s: &mut State| s.view_plugins = false),
            ),
    );
    plugins_body = plugins_body.child(
        col()
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(6.0)
            .radius(8.0)
            .fill(t.control_off.alpha(0.25))
            .child(text("React 兼容层").font(type_::BODY).color(t.text))
            .child(
                text(if s.compat_enabled {
                    "已启用——React 插件宿主按需拉起（仅在插件渲染时驻留进程）"
                } else {
                    "已关闭——宿主进程零占用；React 插件将不可渲染"
                })
                .font(type_::BODY)
                .color(t.text_secondary),
            )
            .child(
                row()
                    .key("plugins-open-settings")
                    .role("button")
                    .label("打开插件设置")
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(tok::accent(0, s.dark).alpha(0.15))
                    .child(text("管理设置").font(type_::LABEL).color(tok::accent(0, s.dark)))
                    .on_press(|s: &mut State| {
                        s.settings_nav = "内置插件".to_string();
                        s.settings_open = true;
                    }),
            ),
    );
    let plugins_page = col()
        .key("plugins-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(plugins_body);

    let off = Rc::clone(&s.scroll_off);
    let max = Rc::clone(&s.scroll_max);
    let timeline = col()
        .key("timeline-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .on_scroll_offset(move |pos: rune::ScrollPos| {
            off.set(pos.offset[1]);
            max.set(pos.max[1]);
        })
        .child(if s.selected.is_none() {
            // 主页 hero（官方空会话欢迎态）：居中大字问候——
            // 视觉重心正中，下方 composer 即输入入口（hero restraint 原则：工具应用开门见山）。
            col()
                .w_full()
                .h_full()
                .center()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center()
                        .child(
                            text("deepseek")
                                .font(rune::tok::TextStyle { size: 28.0, weight: 600.0, ..type_::TITLE })
                                .color(t.text.alpha(0.85)),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center()
                        .child(
                            text("有什么可以帮您？")
                                .font(rune::tok::TextStyle { size: 16.0, ..type_::BODY })
                                .color(t.text_secondary),
                        ),
                )
        } else {
            rows_el
        });

    let field = text_input(&s.input, type_::BODY.lh(22.0))
        .key("composer")
        .label("输入消息")
        .w_full()
        .color(t.text)
        // 官方双态占位符（勘察实证）：home/blank=「描述构建目标」，
        // 已启动会话=「Message or run a task」——按 blank 态切换。
        .placeholder(
            if s.selected.as_ref().is_some_and(|id| {
                s.sessions.iter().find(|x| &x.id == id).is_some_and(|x| x.blank)
            }) {
                "描述你想构建的目标，/ 调用指令，@ 文件或对话"
            } else {
                "发消息或创建任务，/ 调用指令，@ 文件或对话"
            },
            t.text_secondary,
        )
        .on_edit(|s: &mut State| &mut s.input)
        .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _tx| match ev.key {
            rune::Key::Up => history_key(s, true),
            rune::Key::Down => history_key(s, false),
            _ => false,
        })
        .on_input_paste(|s: &mut State, content: &rune::ClipboardContent, _tx| {
            // 图片粘贴捕获：截图进 prompt 是编码助手高频（wire 实证 image 块 base64 内联）。
            // 返回 true = 消费（图片不作为文本插入）；纯文本粘贴走默认路径。
            if let Some(img) = content.image() {
                let png: std::sync::Arc<[u8]> = img.png().into();
                let pixels = decode_thumb(&png).unwrap_or_else(rune::Pixels::new);
                s.pending_images.push(PendingImage { png, size: img.size(), pixels });
                return true;
            }
            false
        })
        .on_input_change(|s: &mut State, _tx| {
            // 键入即退出召回（编辑中的历史条目不再受 ↑↓ 走位绑架）。
            s.history_nav = None;
            // @ 文件提及：尾随 token 变化即查（host 本地 RPC 代价低；
            // 键入乱序由响应 query 回显丢弃——见 NetEvent::FileRefs）。
            let token = active_at_token(&s.input.text);
            match &token {
                Some(t) if *t != s.at_token => {
                    s.at_token = t.clone();
                    s.at_candidates.clear();
                    if let Some(id) = s.selected.clone() {
                        s.send(Cmd::FileRefs { session_id: id, query: t[1..].to_string() });
                    }
                }
                None if !s.at_token.is_empty() => {
                    s.at_token.clear();
                    s.at_candidates.clear();
                }
                _ => {}
            }
            // 斜杠前缀懒触发命令目录拉取（去重：每会话一次，失败不重扰）。
            if s.input.text.starts_with('/')
                && let Some(id) = s.selected.clone()
                && !s.catalog_requested.contains(&id)
            {
                s.catalog_requested.insert(id.clone());
                s.send(Cmd::FetchCommands { session_id: id.clone() });
                s.send(Cmd::FetchSkills { session_id: id });
            }
        })
        .on_submit(|s: &mut State, _tx| s.submit_prompt());

    // 中断按钮：working 相位（turn 进行中）渲染在发送旁——红色实心方块语义=停止。
    // 无脑可点：host 对 idle cancel 幂等 accepted（wire-facts），无需 running 预判。
    let stop_btn = if s.timeline.working.is_some() && s.selected.is_some() {
        let err = tok::accent(2, s.dark);
        row()
            .key("cancel-turn")
            .role("button")
            .label("中断生成")
            .focusable(true)
            .h(28.0)
            .px(10.0)
            .radius(6.0)
            .center_y()
            .fill(err.alpha(0.75))
            .child(text("■ 中断").font(type_::LABEL).color(Color::WHITE))
            .on_press(|s: &mut State| {
                if let Some(session_id) = s.selected.clone() {
                    s.send(Cmd::CancelSession { session_id });
                }
            })
    } else {
        row().key("cancel-turn-absent").w(0.0).h(0.0)
    };

    // 斜杠命令建议：输入 `/前缀`（未含空格）且有目录缓存时——过滤行渲染于
    // composer 上方，点击补全命令名进输入框。发现性设计：空前缀列出全部。
    // @ 文件提及候选行：host 排序结果直渲——目录带 / 尾标可钻取
    //（选中目录回填 @dir/ 仍是活动 token，补全自然续进——零额外状态机）。
    let mut at_suggestions = col().w_full().px(12.0).py(2.0).gap(2.0);
    let mut has_at = false;
    // session 候选（官方「@ files or sessions」合流面）：本地列表过滤——
    // query=token 去 @ 前缀；标题/	id 片段匹配，最多 3 个（文件候选为主，
    // 会话引用是低频高价值操作）。自身会话排除（引用自己无意义）。
    let session_matches: Vec<(String, String)> = if !s.at_token.is_empty() {
        let q = s.at_token.trim_start_matches('@').to_lowercase();
        let mut v: Vec<(String, String)> = s
            .sessions
            .iter()
            .filter(|x| Some(&x.id) != s.selected.as_ref())
            .filter(|x| !s.archived.contains(&x.id))
            .filter(|x| {
                q.is_empty()
                    || x.title.to_lowercase().contains(&q)
                    || x.id.to_lowercase().contains(&q)
            })
            .take(3)
            .map(|x| {
                let label = if x.title.is_empty() { format!("会话 {}", &x.id[..x.id.len().min(8)]) } else { x.title.clone() };
                (x.id.clone(), label)
            })
            .collect();
        v.sort_by(|a, b| a.1.len().cmp(&b.1.len()));
        v
    } else {
        Vec::new()
    };
    if !s.at_token.is_empty() && s.at_candidates.is_empty() && session_matches.is_empty() {
        // 两侧皆空不渲染——保持现状静默。
    }
    if !s.at_token.is_empty() && !s.at_candidates.is_empty() {
        for (path, is_dir) in s.at_candidates.iter().take(6) {
            has_at = true;
            let mention = format_mention(path, *is_dir);
            let icon = if *is_dir { "📁" } else { "📄" };
            let label_text = format!("{icon} {path}");
            at_suggestions = at_suggestions.child(
                row()
                    .key(format!("at-sug-{path}"))
                    .role("button")
                    .label(format!("引用 {path}"))
                    .focusable(true)
                    .w_full()
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(tok::accent(0, s.dark).alpha(0.08))
                    .child(text(label_text).font(type_::LABEL).color(t.text_secondary).truncate())
                    .on_press(move |s: &mut State| {
                        // 回填：token 整体置换为格式化 mention + 尾随空格（token 是末尾
                        // 子串——字节切片安全：边界即字符边界）。目录 mention 以 / 结尾
                        // 不加空格——保持活动 token 续钻（query 变 dir/ 触发下一级查询）。
                        let is_dir_pick = mention.ends_with('/');
                        let keep = s.input.text.len() - s.at_token.len();
                        let suffix = if is_dir_pick { "" } else { " " };
                        let new_text = format!("{}{}{}", &s.input.text[..keep], mention, suffix);
                        let mut edit = TextEdit::default();
                        edit.insert(&new_text);
                        s.input = edit;
                        if is_dir_pick {
                            // 目录钻取：mention 即新活动 token——立即查下一级，
                            // 不等用户再敲一个字符（官方客户端同行为）。
                            s.at_token = mention.clone();
                            s.at_candidates.clear();
                            if let Some(id) = s.selected.clone() {
                                s.send(Cmd::FileRefs { session_id: id, query: mention[1..].to_string() });
                            }
                        } else {
                            s.at_token.clear();
                            s.at_candidates.clear();
                        }
                    }),
            );
        }
    }
    // session 候选行（💬 图标区分文件）——选中插入 mention 编码文本，
    // host 侧 parseSessionReferenceText 自动提取（wire 实证无需专道）。
    if !s.at_token.is_empty() {
        for (sid, label) in session_matches.iter() {
            has_at = true;
            let mention = format_session_ref_mention(sid, label);
            let label_c = label.clone();
            at_suggestions = at_suggestions.child(
                row()
                    .key(format!("at-sess-{sid}"))
                    .role("button")
                    .label(format!("引用会话 {label}"))
                    .focusable(true)
                    .w_full()
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(tok::accent(4, s.dark).alpha(0.10))
                    .child(
                        text(format!("💬 {label_c}"))
                            .font(type_::LABEL)
                            .color(t.text_secondary)
                            .truncate(),
                    )
                    .on_press(move |s: &mut State| {
                        // 与文件回填同械：token 整体置换为 mention + 尾随空格。
                        let keep = s.input.text.len() - s.at_token.len();
                        let new_text = format!("{}{} ", &s.input.text[..keep], mention);
                        let mut edit = TextEdit::default();
                        edit.insert(&new_text);
                        s.input = edit;
                        s.at_token.clear();
                        s.at_candidates.clear();
                    }),
            );
        }
    }

    let mut cmd_suggestions = col().w_full().px(12.0).py(2.0).gap(2.0);
    let mut has_suggestions = false;
    {
        let input_text = s.input.text.trim_start_matches('/');
        let slash_mode = s.input.text.starts_with('/') && !input_text.contains(' ') && !input_text.contains('\n');
        if slash_mode
            && let Some(id) = s.selected.as_deref()
            && let Some(catalog) = s.command_catalogs.get(id)
        {
            let prefix = input_text.to_lowercase();
            for (name, desc) in catalog.iter().filter(|(n, _)| prefix.is_empty() || n.to_lowercase().starts_with(&prefix)).take(6) {
                has_suggestions = true;
                let completion = format!("/{name} ");
                let label_text = format!("/{name} — {desc}");
                cmd_suggestions = cmd_suggestions.child(
                    row()
                        .key(format!("cmd-sug-{name}"))
                        .role("button")
                        .label(format!("补全 /{name}"))
                        .focusable(true)
                        .w_full()
                        .h(24.0)
                        .px(8.0)
                        .radius(4.0)
                        .center_y()
                        .fill(tok::accent(0, s.dark).alpha(0.08))
                        .child(text(label_text).font(type_::LABEL).color(t.text_secondary).truncate())
                        .on_press(move |s: &mut State| {
                            // 整体置换 TextEdit（与历史召回同模式）——光标自然落末尾。
                            let mut edit = TextEdit::default();
                            edit.insert(&completion);
                            s.input = edit;
                        }),
                );
            }
        }
        // subagent 子会话屏蔽 skill 候选（上游 input-trigger return [] 实证——
        // 子会话 skill 不可引）。parent_id 非空即子会话。
        let is_subagent = s.selected.as_deref()
            .and_then(|id| s.sessions.iter().find(|x| x.id == id))
            .map(|x| !x.parent_id.is_empty())
            .unwrap_or(false);
        if slash_mode
            && !is_subagent
            && let Some(id) = s.selected.as_deref()
            && let Some(skills) = s.skill_catalogs.get(id)
        {
            let prefix = input_text.trim_start_matches('/').to_lowercase();
            for (name, desc) in skills.iter().filter(|(n, _)| prefix.is_empty() || n.to_lowercase().starts_with(&prefix)).take(4) {
                has_suggestions = true;
                let completion = format!("/{name} ");
                let label_text = format!("/{name} — skill · {desc}");
                cmd_suggestions = cmd_suggestions.child(
                    row()
                        .key(format!("skill-sug-{name}"))
                        .role("button")
                        .label(format!("补全 skill /{name}"))
                        .focusable(true)
                        .w_full()
                        .h(24.0)
                        .px(8.0)
                        .radius(4.0)
                        .center_y()
                        .fill(tok::accent(0, s.dark).alpha(0.08))
                        .child(text(label_text).font(type_::LABEL).color(t.text_secondary).truncate())
                        .on_press(move |s: &mut State| {
                            let mut edit = TextEdit::default();
                            edit.insert(&completion);
                            s.input = edit;
                        }),
                );
            }
        }

    }

    // 官方 composer 形态：圆角卡片（border+fill），输入区置顶，
    // 底部内嵌工具行（+附件/权限/预设/编辑器 … spacer … 中断/圆形发送）。
    let composer = col()
        .w_full()
        .px(12.0)
        .pb(6.0)
        .pt(2.0)
        .child(
            row()
                .w_full()
                .center()
                .child(
            col()
                .w_full()
                .max_w(760.0)
                .radius(14.0)
                .fill(t.card)
                .border(1.0, t.card_border)
                .px(12.0)
                .py(8.0)
                .child(field)
                .child(
                    row()
                        .w_full()
                        .pt(6.0)
                        .gap(6.0)
                        .center_y()
        .child(
            // 文件附件：原生多选 picker → 字节入内存（20MB/文件防卫——host admission
            // 还有自己的批量上限，超限错误经 PromptResult 落时间线）。
            row()
                .key("attach-file")
                .role("button")
                .label("添加文件附件")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .w(24.0)
                .center()
                .child(text("+").font(type_::TITLE).color(t.text_secondary))
                .on_press_tx(|_s: &mut State, tx| {
                    let options = rune::FileDialogOptions { title: "添加文件附件".into(), ..Default::default() };
                    tx.open_files(options, |s: &mut State, result, _| {
                        if let Ok(Some(paths)) = result {
                            for path in paths {
                                attach_pending(s, &path);
                            }
                        }
                    });
                }),
        )
        .child({
            // Standard mode chip——官方 composer 无此物（预设管理在设置域）。
            // 仅 blank 会话渲染（启动后锁死本就 inert——隐藏更贴官方形态）。
            let preset_visible = s
                .sessions
                .iter()
                .find(|x| Some(&x.id) == s.selected.as_ref())
                .map(|x| x.blank)
                .unwrap_or(true);
            // 当前值：timeline.agent_preset（事件基线）；None = roster 默认项或 standard。
            let cur_id = s.timeline.agent_preset.clone().unwrap_or_default();
            let display = if cur_id.is_empty() {
                s.agent_presets.iter().find(|p| p.3).map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() }).unwrap_or_else(|| "Standard mode".to_string())
            } else {
                s.agent_presets.iter().find(|p| p.0 == cur_id).map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() }).unwrap_or(cur_id.clone())
            };
            if !preset_visible {
                el().w(0.0).h(0.0)
            } else {
            row()
                .key("preset-chip")
                .role("button")
                .label(format!("agent 预设，当前 {display}"))
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(3.0)
                .radius(4.0)
                .center_y()
                .fill(if s.preset_menu_open { t.hover } else { Color::TRANSPARENT })
                .help("agent 预设——仅未启动会话可切换（host 启动后锁死）")
                .child(text(format!("✦ {display}")).font(type_::LABEL).color(t.text))
                .on_press(|s: &mut State| {
                    // host 语义（agent-preset/locked 实证）：会话启动后预设锁死——
                    // 非 blank 会话菜单不开，chip 退化为纯信息展示。
                    let started = s
                        .sessions
                        .iter()
                        .find(|x| Some(&x.id) == s.selected.as_ref())
                        .map(|x| !x.blank)
                        .unwrap_or(true);
                    if started {
                        return;
                    }
                    s.preset_menu_open = !s.preset_menu_open;
                    if s.preset_menu_open && !s.agent_presets_fetched {
                        s.agent_presets_fetched = true;
                        s.send(Cmd::FetchAgentPresets);
                    }
                })
            }
        })
        .child({
            // access-mode chip——官方 composer 权限选择器等价面。
            // 机器值 → Title Case 显示（上游 displayPresetName 规则）；无基线前显示默认档。
            let machine = s.timeline.permission_preset().unwrap_or("workspace-write");
            let label = machine.split('-').map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }).collect::<Vec<_>>().join(" ");
            let glyph = if machine == "danger-full-access" { "⚠" } else { "🛡" };
            row()
                .key("perm-chip")
                .role("button")
                .label(format!("权限模式，当前 {label}"))
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(3.0)
                .radius(4.0)
                .center_y()
                .fill(if s.perm_menu_open { t.hover } else { Color::TRANSPARENT })
                .help("切换权限模式")
                .child(text(format!("{glyph} {label} ⌄")).font(type_::LABEL).color(t.text))
                .on_press(|s: &mut State| s.perm_menu_open = !s.perm_menu_open)
        })
        .child({
            // Open in File Explorer（官方会话头 Ctrl+Shift+O 等价面）——
            // 会话 cwd 已在 SessionInfo；空 cwd 禁用态渲染。
            let cwd = s
                .sessions
                .iter()
                .find(|x| Some(&x.id) == s.selected.as_ref())
                .map(|x| x.cwd.clone())
                .unwrap_or_default();
            let has_cwd = !cwd.is_empty();
        let cwd_empty = cwd.is_empty();
            row()
                .key("open-explorer")
                .role("button")
                .label("在文件管理器中打开工作目录")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .fill(Color::TRANSPARENT)
                .help(if has_cwd { cwd.clone() } else { "会话工作目录未知".to_string() })
                .child(text(if s.editor_menu_open { "📂⚑" } else { "📂▾" }).font(type_::LABEL).color(if has_cwd { t.text } else { t.text_secondary.alpha(0.4) }))
                .on_press(move |s: &mut State| {
                    if !cwd_empty {
                        s.editor_menu_open = !s.editor_menu_open;
                    }
                })
        })
        .child(stop_btn)
        .child(spacer())
        .child(model_select(s, layers))
        .child({
                    // reasoning effort chip——当前模型 catalog 带 efforts 才显形；
                    // 显示当前档（timeline.model_effort 或默认档或「Default」）。
                    let cur_spec = s.timeline.model_spec.clone().or_else(|| s.catalog.as_ref().and_then(|c| c.default_spec.clone())).unwrap_or_default();
                    let mut model_display: Option<String> = None;
                    let efforts: Vec<(String, String)> = s.catalog.as_ref().map(|c| {
                        for g in &c.groups {
                            for m in &g.models {
                                if cur_spec == format!("{}/{}", g.id, m.id) {
                                    model_display = Some(m.name.clone());
                                    return m.efforts.clone();
                                }
                            }
                        }
                        Vec::new()
                    }).unwrap_or_default();
                    if efforts.is_empty() || s.selected.is_none() {
                        el().w(0.0).h(0.0)
                    } else {
                        let default_eff = s.catalog.as_ref().and_then(|c| {
                            for g in &c.groups {
                                for m in &g.models {
                                    if cur_spec == format!("{}/{}", g.id, m.id) {
                                        return m.default_effort.clone();
                                    }
                                }
                            }
                            None
                        });
                        let cur_eff = s.timeline.model_effort.clone().or(default_eff);
                        let label = cur_eff.as_deref().and_then(|id| efforts.iter().find(|e| e.0 == id).map(|e| e.1.clone())).unwrap_or_else(|| "Default".into());
                        row()
                            .key("effort-chip")
                            .role("button")
                            .label(format!("推理强度，当前 {label}"))
                            .focusable(true)
                            .h(24.0)
                            .px(6.0)
                            .radius(4.0)
                            .center_y()
                            .fill(if s.effort_menu_open { t.control_off.alpha(0.9) } else { t.control_off.alpha(0.35) })
                            .help(format!("切换推理强度——{}", model_display.as_deref().unwrap_or("当前模型")))
                            .child(text(label).font(type_::LABEL).color(t.text))
                            .on_press(|s: &mut State| s.effort_menu_open = !s.effort_menu_open)
                            .into()
                    }
                })
        .child(
            // 圆形发送钮（官方实心蓝圆+白↑）：正方形+半径减半即圆。
            row()
                .key("send")
                .role("button")
                .label("发送")
                .focusable(true)
                .w(30.0)
                .h(30.0)
                .radius(15.0)
                .center()
                .fill(tok::accent(0, s.dark))
                .child(text("↑").font(type_::TITLE).color(Color::WHITE))
                .on_press(|s: &mut State| s.submit_prompt()),
        )
                ),
                ),
        );

    let pending_approvals = s
        .waterfalls
        .iter()
        .filter(|w| w.answered.is_none())
        .count();
    // 会话指标段（官方底部 chip 族：tokens/cache-hit/context%——数据本就在
    // reducer 投影里，此前完全未暴露）。仅活跃会话有时间线数据时追加。
    let mut metrics = String::new();
    // 单时间线架构：s.timeline 即选中会话投影（切换即 clear 重建）。
    if s.selected.is_some() {
        let tl = &s.timeline;
        let (inp, out) = tl.token_usage();
        if inp > 0 || out > 0 {
            let (turns, steps) = tl.turn_step_counts();
            if turns > 0 {
                metrics += &format!("{turns} 转 {steps} 步");
                // tok/s（官方首枚 chip 组件「54 tok/s」）：最近完成 turn 的速率。
                if let Some(rate) = tl.tok_rate() {
                    metrics += &format!(" · {:.0} tok/s", rate);
                }
            }
            metrics += &format!(" · 入{}/出{}", fmt_tokens(inp), fmt_tokens(out));
            let hit = tl.cache_hit_rate();
            if hit > 0.0 {
                metrics += &format!(" · 缓存 {:.0}%", hit * 100.0);
            }
            if tl.context_window > 0 {
                metrics += &format!(" · 上下文 {:.0}%", tl.latest_input() as f64 / tl.context_window as f64 * 100.0);
            }
        }
    }
    // 头部只留连接态与行动信号——端口/事件计数等开发噪声不入壳面；
    // 指标族独立为时间线下方居中 chip 行（官方 54 tok/s · 入/出 · 缓存形态）。
    let status = format!(
        "{}{}{}",
        conn_label(s),
        if pending_approvals > 0 { format!(" · {pending_approvals} 待审批") } else { String::new() },
        if s.smoke { " · smoke" } else { "" },
    );

    // user-questions 卡片区：当前会话的进行中卡片（waterfall 无 callId，
    // 不锚定时间线行——composer 上方独立区域，eventId 键控生命周期）。
    let mut qa_area = col().w_full().px(12.0).py(6.0).gap(6.0);
    let mut has_qa = false;
    for card in &s.question_cards {
        if card.session_id == s.selected.as_deref().unwrap_or("") {
            has_qa = true;
            qa_area = qa_area.child(question_card_view(s, card));
        }
    }

    // 任务清单条：todo/write 全量重写的当前状态——常驻条而非时间线行（与 inbox 同哲学）。
    // 状态符号：☑ completed（淡）/ ◐ in_progress（accent 高亮）/ ☐ pending。
    let mut todo_area = col().w_full().px(12.0).py(4.0).gap(2.0);
    let mut todo_done = 0usize;
    for (content, status) in &s.timeline.todos {
        let (icon, alpha) = match status.as_str() {
            "completed" => { todo_done += 1; ("☑", 0.45) }
            "in_progress" => ("◐", 1.0),
            _ => ("☐", 0.8),
        };
        let one_line = content.lines().next().unwrap_or("");
        todo_area = todo_area.child(
            row()
                .key(format!("todo-{content}"))
                .w_full()
                .h(20.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .child(text(icon).font(type_::LABEL).color(if status == "in_progress" { tok::accent(0, s.dark) } else { t.text_secondary.alpha(alpha) }))
                .child(text(one_line).font(type_::LABEL).color(t.text_secondary.alpha(alpha)).truncate()),
        );
    }
    if !s.timeline.todos.is_empty() {
        let header = format!("任务清单 {}/{}", todo_done, s.timeline.todos.len());
        todo_area = col().w_full().px(12.0).pt(4.0).child(
            text(header).font(type_::LABEL).color(t.text_secondary.alpha(0.6)),
        ).child(todo_area);
    }

    // 后台任务条带：job/list roster 驱动——bash job/subagent 的 ambient 状态。
    // running/stopping 可 ✕ kill（job.kill RPC）；终态行展示 detail 原因。
    let mut jobs_area = col().w_full().px(12.0).py(4.0).gap(2.0);
    for job in &s.jobs {
        let (icon, live) = match job.status.as_str() {
            "running" => ("▶", true),
            "stopping" => ("⏸", true),
            "completed" => ("✓", false),
            "failed" => ("✗", false),
            _ => ("⊘", false),
        };
        let alpha = if live { 1.0 } else { 0.55 };
        let mut line = format!("{} · {}", job.kind, job.label);
        if let Some(p) = &job.progress {
            line.push_str(&format!(" · {p}"));
        }
        if !live && let Some(d) = &job.detail {
            line.push_str(&format!(" · {d}"));
        }
        let job_id = job.id.clone();
        let sid = s.selected.clone().unwrap_or_default();
        let mut r = row()
            .key(format!("job-{}", job.id))
            .w_full()
            .h(20.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .child(
                text(icon)
                    .font(type_::LABEL)
                    .color(if live { tok::accent(0, s.dark) } else { t.text_secondary.alpha(alpha) }),
            )
            .child(text(line).font(type_::LABEL).color(t.text_secondary.alpha(alpha)).truncate());
        // 展开/收起 chevron：点击切换 job/follow 输出观察（kill 并列不嵌套——行本身非按钮）。
        let chevron = if s.job_expanded.as_deref() == Some(job.id.as_str()) { "▾" } else { "▸" };
        let exp_job = job.id.clone();
        let exp_sid = s.selected.clone().unwrap_or_default();
        let expanding = s.job_expanded.as_deref() != Some(job.id.as_str());
        r = r.child(
            row()
                .key(format!("jobexp-{}", job.id))
                .role("button")
                .label(format!("{}输出", if expanding { "展开" } else { "收起" }))
                .focusable(true)
                .h(18.0)
                .px(4.0)
                .radius(4.0)
                .center_y()
                .child(text(chevron).font(type_::LABEL).color(t.text_secondary))
                .on_press(move |s: &mut State| {
                    if expanding {
                        s.job_expanded = Some(exp_job.clone());
                        s.job_output.clear();
                        s.job_output_lossy = false;
                        if !exp_sid.is_empty() {
                            s.send(net::Cmd::FollowJob { session_id: exp_sid.clone(), job_id: exp_job.clone() });
                        }
                    } else {
                        s.job_expanded = None;
                        s.send(net::Cmd::UnfollowJob);
                    }
                }),
        );
        if live {
            r = r.child(
                row()
                    .key(format!("jobkill-{}", job.id))
                    .role("button")
                    .label(format!("取消任务 {}", job.label))
                    .focusable(true)
                    .h(18.0)
                    .px(5.0)
                    .radius(4.0)
                    .center_y()
                    .child(text("✕").font(type_::LABEL).color(t.text_secondary))
                    .on_press(move |s: &mut State| {
                        if !sid.is_empty() {
                            s.send(net::Cmd::KillJob { session_id: sid.clone(), job_id: job_id.clone() });
                        }
                    }),
            );
        }
        jobs_area = jobs_area.child(r);
        // 输出扩展区：展开的忙内任务输出尾（8KB 有界滚动）；lossy 标头注 retention 丢头。
        if s.job_expanded.as_deref() == Some(job.id.as_str()) {
            let tail: String = s.job_output.lines().rev().take(10).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("
");
            let body = if tail.is_empty() { "（尚无输出）".to_string() } else { tail };
            let body = if s.job_output_lossy { format!("…
{body}") } else { body };
            jobs_area = jobs_area.child(
                el().key(format!("jobout-{}", job.id))
                    .w_full()
                    .px(14.0)
                    .py(3.0)
                    .child(text(body).font(type_::LABEL).color(t.text_secondary.alpha(0.85))),
            );
        }
    }
    let jobs_strip = if s.jobs.is_empty() {
        None
    } else {
        let running = s.jobs.iter().filter(|j| j.status == "running" || j.status == "stopping").count();
        let header = if running > 0 { format!("后台任务 {running} 运行中 / 共 {}", s.jobs.len()) } else { format!("后台任务 {}", s.jobs.len()) };
        Some(
            col().w_full().px(12.0).pt(4.0)
                .child(text(header).font(type_::LABEL).color(t.text_secondary.alpha(0.6)))
                .child(jobs_area),
        )
    };

    // 交付物条带：present 工具声明的产出文件——点击行 OS 默认打开。
    // 与 jobs 同哲学：当前状态而非时间线行（不落行重复信息）。
    let deliver_strip = if s.timeline.deliverables.is_empty() {
        None
    } else {
        let cwd = s.sessions.iter().find(|x| Some(x.id.as_str()) == s.selected.as_deref()).map(|x| x.cwd.clone()).unwrap_or_default();
        let mut rows = row().w_full().px(12.0).py(4.0).gap(8.0).center_y().wrap();
        for (i, (path, desc)) in s.timeline.deliverables.iter().enumerate() {
            let base = path.replace('\\', "/");
            let base = base.rsplit('/').next().unwrap_or(&base).to_string();
            let path_c = path.clone();
            let cwd_c = cwd.clone();
            let tip = if desc.is_empty() { path.clone() } else { format!("{path}
{desc}") };
            rows = rows.child(
                row()
                    .key(format!("dlvr-{i}"))
                    .role("button")
                    .label(format!("打开交付物 {base}"))
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .gap(4.0)
                    .radius(5.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.4))
                    .help(tip)
                    .child(text(format!("📦 {base}")).font(type_::LABEL).color(t.text))
                    .on_press(move |s: &mut State| {
                            // 内联预览优先（官方右侧栏资源预览等价面）；explorer 兜底二进制/大文件。
                            s.preview = Some(load_preview(&path_c, &cwd_c));
                        }),
            );
        }
        Some(
            col().w_full().px(0.0).pt(2.0)
                .child(text(format!("交付物 {}", s.timeline.deliverables.len())).font(type_::LABEL).color(t.text_secondary.alpha(0.6)).px(12.0))
                .child(rows),
        )
    };

    let mut pending_strip: Option<El> = None;
    // 待发送图片条：粘贴捕获的缩略图 + ✕ 移除——发送后随 composer 清空。
    if !s.pending_images.is_empty() || !s.pending_files.is_empty() {
        let mut strip = row().w_full().px(12.0).py(4.0).gap(8.0).center_y();
        for (i, (name, bytes)) in s.pending_files.iter().enumerate() {
            let kb = bytes.len() as f64 / 1024.0;
            strip = strip.child(
                row()
                    .key(format!("pfile-{i}"))
                    .center_y()
                    .gap(4.0)
                    .child(text(format!("📄 {name}")).font(type_::LABEL).color(t.text_secondary).help(format!("{name} · {kb:.0} KB")))
                    .child(
                        row()
                            .key(format!("pfile-x-{i}"))
                            .role("button")
                            .label(format!("移除文件 {name}"))
                            .focusable(true)
                            .h(20.0)
                            .px(5.0)
                            .radius(4.0)
                            .center_y()
                            .child(text("✕").font(type_::LABEL).color(t.text_secondary))
                            .on_press(move |s: &mut State| {
                                if i < s.pending_files.len() {
                                    s.pending_files.remove(i);
                                }
                            }),
                    ),
            );
        }
        for (i, pi) in s.pending_images.iter().enumerate() {
            let mut thumb = el().size(40.0, 40.0).radius(5.0).clip_rounded(5.0).fill(t.separator.alpha(0.3));
            if pi.pixels.size() != (0, 0) {
                thumb = thumb.pixels(&pi.pixels);
            }
            strip = strip.child(
                row()
                    .key(format!("pimg-{i}"))
                    .center_y()
                    .gap(4.0)
                    .child(thumb.help(format!("{}×{} · {:.0} KB", pi.size.0, pi.size.1, pi.png.len() as f64 / 1024.0)))
                    .child(
                        row()
                            .key(format!("pimg-x-{i}"))
                            .role("button")
                            .label(format!("移除图片 {}", i + 1))
                            .focusable(true)
                            .h(20.0)
                            .px(5.0)
                            .radius(4.0)
                            .center_y()
                            .child(text("✕").font(type_::LABEL).color(t.text_secondary))
                            .on_press(move |s: &mut State| {
                                if i < s.pending_images.len() {
                                    s.pending_images.remove(i);
                                }
                            }),
                    ),
            );
        }
        strip = strip.child(
            text(format!("{} 张图片待发送", s.pending_images.len())).font(type_::LABEL).color(t.text_secondary),
        );
        pending_strip = Some(strip);
    }

    // 排队输入区：inbox 投影非空时一行一项（⏳ 预览 + ✕ 移除）。
    // next-step 在前（step 间隙即消费）——箱位语义只影响排序，remove 按 itemId 寻址。
    let queued: Vec<&(String, String)> = s.timeline.inbox_next_step.iter().chain(s.timeline.inbox_next_turn.iter()).collect();
    let mut queue_area = col().w_full().px(12.0).py(4.0).gap(3.0);
    for (item_id, preview) in &queued {
        let one_line = preview.lines().next().unwrap_or("");
        let preview_text = if one_line.chars().count() > 60 { format!("{}…", one_line.chars().take(60).collect::<String>()) } else { one_line.to_string() };
        let id = item_id.clone();
        // 编辑态：行内替换为输入行（与重命名同模式）——Enter 提交走 updateQueue edit，
        // 权威回写靠 splice 回声（host 落日志后折回），不做乐观更新。
        if s.queue_editing.as_deref() == Some(item_id.as_str()) {
            let id_commit = item_id.clone();
            let edit_field = text_input(&s.queue_edit, type_::BODY)
                .key(format!("queue-edit-{item_id}"))
                .label("编辑排队输入")
                .grow(1.0)
                .color(t.text)
                .on_edit(|s: &mut State| &mut s.queue_edit)
                .on_submit(move |s: &mut State, _tx| {
                    let text = s.queue_edit.text.trim().to_string();
                    if !text.is_empty()
                        && let Some(session_id) = s.selected.clone()
                    {
                        s.send(Cmd::EditQueued { session_id, item_id: id_commit.clone(), text });
                    }
                    s.queue_editing = None;
                });
            let id_cancel = item_id.clone();
            queue_area = queue_area.child(
                row()
                    .key(format!("queued-{item_id}"))
                    .w_full()
                    .h(30.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .radius(5.0)
                    .fill(tok::accent(0, s.dark).alpha(0.14))
                    .child(edit_field)
                    .child(
                        row()
                            .key(format!("queue-edit-confirm-{item_id}"))
                            .role("button")
                            .label("确认编辑")
                            .focusable(true)
                            .h(20.0)
                            .px(6.0)
                            .center_y()
                            .radius(4.0)
                            .child(text("✓").font(type_::LABEL).color(tok::accent(4, s.dark)))
                            .on_press({
                                let id_ok = item_id.clone();
                                move |s: &mut State| {
                                    // 与 on_submit 同语义——鼠标可达确认路径
                                    // （Enter 是唯一键盘通道，UIA/鼠标用户依赖此钮）。
                                    let text = s.queue_edit.text.trim().to_string();
                                    if !text.is_empty()
                                        && let Some(session_id) = s.selected.clone()
                                    {
                                        s.send(Cmd::EditQueued { session_id, item_id: id_ok.clone(), text });
                                    }
                                    s.queue_editing = None;
                                }
                            }),
                    )
                    .child(
                        row()
                            .key(format!("queue-edit-cancel-{item_id}"))
                            .role("button")
                            .label("取消编辑")
                            .focusable(true)
                            .h(20.0)
                            .px(6.0)
                            .center_y()
                            .radius(4.0)
                            .child(text("×").font(type_::LABEL).color(t.text_secondary))
                            .on_press(move |s: &mut State| {
                                if s.queue_editing.as_deref() == Some(id_cancel.as_str()) {
                                    s.queue_editing = None;
                                }
                            }),
                    ),
            );
            continue;
        }
        let id_edit = item_id.clone();
        let full_text = preview.clone();
        queue_area = queue_area.child(
            row()
                .key(format!("queued-{item_id}"))
                .w_full()
                .h(26.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(5.0)
                .fill(tok::accent(0, s.dark).alpha(0.10))
                .child(text("⏳").font(type_::LABEL))
                .child(text(preview_text).font(type_::LABEL).color(t.text_secondary).truncate())
                .child(spacer())
                .child(
                    row()
                        .key(format!("queued-edit-{item_id}"))
                        .role("button")
                        .label("编辑排队输入")
                        .focusable(true)
                        .h(20.0)
                        .px(6.0)
                        .center_y()
                        .radius(4.0)
                        .child(text("✎").font(type_::LABEL).color(t.text_secondary))
                        .on_press(move |s: &mut State| {
                            // 预填全文（reducer 存的就是未截断全文）进入编辑态。
                            let mut edit = TextEdit::default();
                            edit.insert(&full_text);
                            s.queue_edit = edit;
                            s.queue_editing = Some(id_edit.clone());
                        }),
                )
                .child(
                    row()
                        .key(format!("queued-x-{item_id}"))
                        .role("button")
                        .label("移除排队")
                        .focusable(true)
                        .h(20.0)
                        .px(6.0)
                        .center_y()
                        .radius(4.0)
                        .fill(tok::accent(2, s.dark).alpha(0.55))
                        .child(text("✕").font(type_::LABEL).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            if let Some(session_id) = s.selected.clone() {
                                s.send(Cmd::RemoveQueued { session_id, item_id: id.clone() });
                            }
                        }),
                ),
        );
    }

    // 会话层级面包屑（官方 Session hierarchy 导航等价面）：subagent 子会话
    // 打开时头部渲染父会话回跳 chip；顶层会话无渲染零噪声。
    let parent_crumb: Option<(String, String)> = s
        .selected
        .as_deref()
        .and_then(|id| s.sessions.iter().find(|i| i.id == id))
        .filter(|i| !i.parent_id.is_empty())
        .and_then(|i| {
            s.sessions
                .iter()
                .find(|p| p.id == i.parent_id)
                .map(|p| (p.id.clone(), if p.title.is_empty() { format!("会话 {}", &p.id[..p.id.len().min(8)]) } else { p.title.clone() }))
        });
    let mut header = row()
        .w_full()
        .h(44.0)
        .px(14.0)
        .gap(10.0)
        .center_y();
    if let Some((pid, ptitle)) = parent_crumb {
        header = header.child(
            row()
                .key("parent-crumb")
                .role("button")
                .label(format!("返回父会话 {ptitle}"))
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(3.0)
                .radius(4.0)
                .center_y()
                .fill(t.control_off.alpha(0.4))
                .child(text(format!("← {ptitle}")).font(type_::LABEL).color(t.text_secondary))
                .on_press(move |s: &mut State| s.select_session(pid.clone())),
        );
    }
    header = header.child(text(title).font(type_::TITLE).color(t.text).truncate());
    // 标准模式 badge（官方 header 第二元素）——agent preset 的显影。
    let preset_name = s
        .timeline
        .agent_preset
        .clone()
        .and_then(|id| s.agent_presets.iter().find(|p| p.0 == id).map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() }))
        .unwrap_or_else(|| "标准模式".to_string());
    header = header.child(
        row()
            .px(6.0)
            .h(18.0)
            .radius(4.0)
            .center_y()
            .fill(t.hover)
            .child(text(format!("◈ {preset_name}")).font(type_::LABEL).color(t.text_secondary)),
    );

    let mut root = col()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .child(
            header
                .child(spacer())

                .child(
                    row()
                        .key("settings-gear")
                        .role("button")
                        .label("设置")
                        .focusable(true)
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(if s.settings_open { tok::accent(0, s.dark).alpha(0.25) } else { Color::TRANSPARENT })
                        .child(text("⚙").font(type_::BODY).color(t.text_secondary))
                        .on_press(|s: &mut State| s.settings_open = !s.settings_open),
                )
                .child(text(status).font(type_::LABEL).color(t.text_secondary)),
        )
        .child(
            // 官方 tab 条：对话（活跃）| 轨迹（壳位——trajectory 浏览器待立）。
            row()
                .w_full()
                .h(30.0)
                .px(14.0)
                .gap(14.0)
                .center_y()
                .child(
                    row()
                        .key("tab-chat")
                        .role("button")
                        .label("对话")
                        .focusable(true)
                        .px(4.0)
                        .center_y()
                        .child(
                            col()
                                .gap(2.0)
                                .child(text("对话").font(type_::BODY).color(if s.view_trajectory { t.text_secondary } else { t.text }))
                                .child(el().w_full().h(2.0).fill(if s.view_trajectory { Color::TRANSPARENT } else { tok::accent(0, s.dark) })),
                        )
                        .on_press(|s: &mut State| s.view_trajectory = false),
                )
                .child(
                    row()
                        .key("tab-trajectory")
                        .role("button")
                        .label("轨迹")
                        .focusable(true)
                        .px(4.0)
                        .center_y()
                        .child(
                            col()
                                .gap(2.0)
                                .child(text("轨迹").font(type_::BODY).color(if s.view_trajectory { t.text } else { t.text_secondary }))
                                .child(el().w_full().h(2.0).fill(if s.view_trajectory { tok::accent(0, s.dark) } else { Color::TRANSPARENT })),
                        )
                        .on_press(|s: &mut State| s.view_trajectory = true),
                ),
        )
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(if s.view_jobs {
            jobs_page
        } else if s.view_plugins {
            plugins_page
        } else if s.view_trajectory {
            trajectory
        } else {
            timeline
        });
    if has_qa {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(qa_area);
    }
    if !s.timeline.todos.is_empty() {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(todo_area);
    }
    if let Some(strip) = deliver_strip {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(strip);
    }
    if let Some(strip) = jobs_strip {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(strip);
    }
    if !queued.is_empty() {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(queue_area);
    }
    if let Some(strip) = pending_strip {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(strip);
    }
    if has_suggestions {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(cmd_suggestions);
    }
    if has_at {
        root = root.child(el().h(1.0).w_full().fill(t.separator)).child(at_suggestions);
    }
    // 设置面板：overlay 层模态（backdrop 点击关闭）——React 兼容层开关 + 按需打开。
    if s.settings_open {
        settings_panel(s, layers);
    }
    // 文件预览 overlay——open 状态由内部 s.preview 决定（无 preview 时 render 空层）。
    preview_dialog(s, layers);
    // danger-full-access 风险门 Dialog（上游 confirm.title 语义）。
    perm_risk_dialog(s, layers);
    // effort 菜单——当前模型 efforts 集；选择 = 同 provider/model 重发 selectModel 带 effort。
    if s.effort_menu_open && s.selected.is_some() {
        let cur_spec = s.timeline.model_spec.clone().or_else(|| s.catalog.as_ref().and_then(|c| c.default_spec.clone())).unwrap_or_default();
        let mut found: Option<(String, String, Vec<(String, String)>, Option<String>)> = None;
        if let Some(c) = &s.catalog {
            for g in &c.groups {
                for m in &g.models {
                    if cur_spec == format!("{}/{}", g.id, m.id) {
                        found = Some((g.id.clone(), m.id.clone(), m.efforts.clone(), m.default_effort.clone()));
                    }
                }
            }
        }
        if let Some((prov, mid, efforts, default_eff)) = found {
            let cur_eff = s.timeline.model_effort.clone().or(default_eff);
            let mut menu_row = row().w_full().px(12.0).pb(4.0).gap(6.0).center_y();
            for (eid, ename) in efforts {
                let on = cur_eff.as_deref() == Some(eid.as_str());
                let sid = s.selected.clone().unwrap_or_default();
                let prov_c = prov.clone();
                let mid_c = mid.clone();
                menu_row = menu_row.child(
                    row()
                        .key(format!("effort-opt-{eid}"))
                        .role("button")
                        .label(format!("{ename}（推理强度）"))
                        .focusable(true)
                        .h(24.0)
                        .px(8.0)
                        .radius(4.0)
                        .center_y()
                        .fill(if on { tok::accent(0, s.dark).alpha(0.5) } else { t.control_off.alpha(0.4) })
                        .child(text(ename + if on { " ✓" } else { "" }).font(type_::LABEL).color(t.text))
                        .on_press(move |s: &mut State| {
                            s.effort_menu_open = false;
                            if !on && !sid.is_empty() {
                                s.send(Cmd::SelectModel {
                                    session_id: sid.clone(),
                                    provider: prov_c.clone(),
                                    model: mid_c.clone(),
                                    effort: Some(eid.clone()),
                                });
                            }
                        }),
                );
            }
            root = root.child(el().w_full().child(menu_row));
        }
    }
    // Standard mode 菜单——roster 驱动（懒拉取已在 chip on_press 触发）。
    if s.preset_menu_open && s.selected.is_some() && {
        let started = s.sessions.iter().find(|x| Some(&x.id) == s.selected.as_ref()).map(|x| !x.blank).unwrap_or(true);
        !started
    } {
        let cur = s.timeline.agent_preset.clone().unwrap_or_default();
        if s.agent_presets.is_empty() {
            root = root.child(el().w_full().child(row().px(12.0).pb(4.0).child(text("预设目录加载中…").font(type_::LABEL).color(t.text_secondary))));
        } else {
            let mut menu_col = col().w_full().px(12.0).pb(4.0).gap(4.0);
            for (pid, pname, pdesc, is_default) in s.agent_presets.clone() {
                let on = cur == pid || (cur.is_empty() && is_default);
                let sid = s.selected.clone().unwrap_or_default();
                let label = if pname.is_empty() { pid.clone() } else { pname.clone() };
                let mut rowb = row()
                    .key(format!("preset-opt-{pid}"))
                    .role("button")
                    .label(format!("{label}（agent 预设）"))
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .gap(6.0)
                    .radius(4.0)
                    .center_y()
                    .fill(if on { tok::accent(0, s.dark).alpha(0.5) } else { t.control_off.alpha(0.4) })
                    .child(text(label + if on { " ✓" } else { "" } + if is_default { "（默认）" } else { "" }).font(type_::LABEL).color(t.text));
                if !pdesc.is_empty() {
                    rowb = rowb.child(text(pdesc).font(type_::LABEL).color(t.text_secondary.alpha(0.7)).truncate());
                }
                menu_col = menu_col.child(rowb.on_press(move |s: &mut State| {
                    s.preset_menu_open = false;
                    if !on && !sid.is_empty() {
                        s.send(Cmd::SelectAgentPreset { session_id: sid.clone(), preset: pid.clone() });
                    }
                }));
            }
            root = root.child(el().w_full().child(menu_col));
        }
    }
    // access-mode 菜单——chip 上方内联三档（上游菜单语义；
    // danger-full-access 上游有额外风险门，v1 用警告色标注， gap 已录审计）。
    if s.editor_menu_open && s.selected.is_some() {
        // 编辑器打开菜单（官方 More ways to open 等价面：File Explorer/
        // Cursor/VS Code/Git Bash 实证四族——Android Studio 受众过窄略）。
        // 检测每次开菜单重算（轻量 PATH/定路径探测，启动期零成本）。
        let cwd = s
            .sessions
            .iter()
            .find(|x| Some(&x.id) == s.selected.as_ref())
            .map(|x| x.cwd.clone())
            .unwrap_or_default();
        let cwd_spawn = cwd.clone();
        let scan_path = |names: &[&str]| -> bool {
            if let Ok(path_var) = std::env::var("PATH") {
                for dir in path_var.split(';').filter(|d| !d.is_empty()) {
                    for n in names {
                        if std::path::Path::new(dir).join(n).exists() {
                            return true;
                        }
                    }
                }
            }
            false
        };
        let has_code = scan_path(&["code.cmd", "code.exe", "code"]);
        let cursor_local = std::env::var("LOCALAPPDATA")
            .map(|l| format!("{}\\Programs\\cursor\\Cursor.exe", l))
            .unwrap_or_default();
        let has_cursor = scan_path(&["cursor.cmd", "cursor.exe"])
            || std::path::Path::new(&cursor_local).exists();
        let gitbash = "C:\\Program Files\\Git\\git-bash.exe";
        let has_gitbash = std::path::Path::new(gitbash).exists();

        let mut menu_row = row().w_full().px(12.0).pb(4.0).gap(6.0).center_y();
        // （值，标签，启动方式）——启动方式闭包内联分发。
        let mut entries: Vec<(&str, &str)> = vec![("explorer", "文件资源管理器")];
        if has_code {
            entries.push(("code", "VS Code"));
        }
        if has_cursor {
            entries.push(("cursor", "Cursor"));
        }
        if has_gitbash {
            entries.push(("gitbash", "Git Bash"));
        }
        for (kind, label) in entries {
            let cwd_one = cwd_spawn.clone();
            let kind_s = kind.to_string();
            menu_row = menu_row.child(
                row()
                    .key(format!("editor-opt-{kind}"))
                    .role("button")
                    .label(format!("在{label}中打开"))
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(t.control_off.alpha(0.4))
                    .child(text(label).font(type_::LABEL).color(t.text))
                    .on_press(move |s: &mut State| {
                        s.editor_menu_open = false;
                        if cwd_one.is_empty() {
                            return;
                        }
                        #[cfg(windows)]
                        {
                            let native = cwd_one.replace('/', "\\");
                            let spawned = match kind_s.as_str() {
                                "explorer" => std::process::Command::new("explorer.exe").arg(&native).spawn().is_ok(),
                                // .cmd shim 需经 cmd 解释——/c 直执。
                                "code" => std::process::Command::new("cmd").args(["/c", "code", &native]).spawn().is_ok(),
                                "cursor" => std::process::Command::new("cmd").args(["/c", "cursor", &native]).spawn().is_ok(),
                                // git-bash 以工作目录启动——current_dir 即生效。
                                "gitbash" => std::process::Command::new("C:\\Program Files\\Git\\git-bash.exe")
                                    .current_dir(&native)
                                    .spawn()
                                    .is_ok(),
                                _ => false,
                            };
                            if !spawned {
                                // 检测过但启动失败的罕见边缘——菜单按检测结果渲染，
                                // 此处仅日志（State 无 flash 机制，不为此单点发明）。
                                eprintln!("[editor] spawn {kind_s} failed");
                            }
                        }
                    }),
            );
        }
        root = root.child(el().w_full().child(menu_row));
    }

    if s.perm_menu_open && s.selected.is_some() {
        let cur = s.timeline.permission_preset().unwrap_or("workspace-write").to_string();
        let mut menu_row = row().w_full().px(12.0).pb(4.0).gap(6.0).center_y();
        for (value, label, danger) in [
            ("read-only", "Read Only", false),
            ("workspace-write", "Workspace Write", false),
            ("danger-full-access", "Full access", true),
        ] {
            let on = cur == value;
            let line = format!("/permission {value}");
            let sid = s.selected.clone().unwrap_or_default();
            menu_row = menu_row.child(
                row()
                    .key(format!("perm-opt-{value}"))
                    .role("button")
                    .label(format!("{label}（权限模式）"))
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(4.0)
                    .center_y()
                    .fill(if on { tok::accent(0, s.dark).alpha(0.5) } else { t.control_off.alpha(0.4) })
                    .child(
                        text((if danger { "⚠ " } else { "" }).to_string() + label + if on { " ✓" } else { "" })
                            .font(type_::LABEL)
                            .color(if danger { tok::accent(2, s.dark) } else { t.text }),
                    )
                    .on_press(move |s: &mut State| {
                        s.perm_menu_open = false;
                        if !on && !sid.is_empty() {
                            if danger {
                                // 上游风险门语义（confirm.title "Enable Full access?" 实证）：
                                // danger-full-access 需显式确认——挂起等 Dialog 裁决。
                                s.perm_risk_pending = Some(line.clone());
                            } else {
                                // 与 composer 输入 /permission xxx + Enter 完全同径（RunCommand 直执）。
                                s.send(Cmd::RunCommand { session_id: sid.clone(), line: line.clone() });
                            }
                        }
                    }),
            );
        }
        root = root.child(el().w_full().child(menu_row));
    }
    // 指标 chip 行：官方在 composer 下方居中（⏱ 轮步/tok · 用量 · 上下文簇）。
    // jobs 全页时 composer/指标隐去（官方 nav 目的地是整页语义）。
    let mut root_final = if s.view_jobs || s.view_plugins {
        root
    } else {
        root.child(el().h(1.0).w_full().fill(t.separator)).child(composer)
    };
    if !metrics.is_empty() {
        root_final = root_final.child(
            row()
                .w_full()
                .h(22.0)
                .center()
                .child(text(metrics.clone()).font(type_::LABEL).color(t.text_secondary.alpha(0.75))),
        );
    }
    root_final
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = tok::theme(s.dark);
    // overlay 层模式（rune-kit root）：Select 的下拉 listbox 是模态 overlay，
    // build 时收集进 layers，root 把层叠在 base 之上。
    let mut layers = Vec::new();
    // 键鼠分屏行：侧栏可经 Ctrl+Alt+B 收起（官方 Collapse sidebar 等价面——
    // 宽 timeline 优先场景）。
    let mut split = row().w_full().grow(1.0).min_h(0.0);
    if !s.sidebar_hidden {
        split = split.child(sidebar(s)).child(el().w(1.0).h_full().fill(t.separator));
    }
    split = split.child(main_area(s, &mut layers));
    let base = col()
        .w_full()
        .h_full()
        .fill(t.bg)
        // 拖拽附件（官方同形 UX）：文件拖入窗口任意处即入 pending_files——
        // 与 📎 picker 同 attach_pending 路径（20MB 防卫+host admission 兜底）。
        // 根容器挂载：innermost-first 语义下无更深接受者，全部落点归此。
        .on_drop_files(|s: &mut State, paths, _tx| {
            for path in paths {
                attach_pending(s, path);
            }
        })
        .child(split)
        .on_key_preview(|s: &mut State, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            if tx.key_repeat() {
                return false;
            }
            match shortcut_of(ev) {
                Some(Shortcut::NewSession) => {
                    let cwd = s.new_session_cwd.text.trim().to_string();
                    s.send(Cmd::CreateSession { cwd });
                    true
                }
                Some(Shortcut::ToggleSidebar) => {
                    s.sidebar_hidden = !s.sidebar_hidden;
                    true
                }
                Some(Shortcut::FocusSearch) => {
                    if s.sidebar_hidden {
                        s.sidebar_hidden = false;
                    }
                    tx.focus("session-search", false);
                    true
                }
                Some(Shortcut::ToggleSettings) => {
                    s.settings_open = !s.settings_open;
                    true
                }
                Some(Shortcut::OpenExplorer) => {
                    let cwd = s
                        .sessions
                        .iter()
                        .find(|x| Some(&x.id) == s.selected.as_ref())
                        .map(|x| x.cwd.clone())
                        .unwrap_or_default();
                    if cwd.is_empty() {
                        return false;
                    }
                    #[cfg(windows)]
                    {
                        let native = cwd.replace('/', "\\");
                        let _ = std::process::Command::new("explorer.exe").arg(&native).spawn();
                    }
                    true
                }
                None => false,
            }
        });
    rune_kit::root(base, layers)
}

/// 设置面板（rune-kit Dialog 模态）：React 兼容层开关 + 按需打开入口。
/// 设计要点（用户决策 2026-11-30）：不用 Tauri——host 的 web profile 本身已 serve
/// 官方 React web GUI，兼容层 = 系统浏览器打开 token URL，零额外进程；
/// 按需加载——只有点击「在浏览器中打开」才产生浏览器进程，不用则零内存占用。
fn settings_panel(s: &State, layers: &mut Vec<El>) {
    let t = tok::theme(s.dark);
    let kit = Kit::neutral(s.dark);
    let toggle_label = if s.compat_enabled { "● 已启用" } else { "○ 已关闭" };
    let toggle_color = if s.compat_enabled { tok::accent(0, s.dark) } else { t.text_secondary };
    let can_open = s.compat_enabled && s.web_url.is_some();
    let status_text = if s.web_url.is_none() {
        "host 未就绪——连接后可打开".to_string()
    } else if !s.compat_enabled {
        "已关闭——React 插件（client plugins）依赖 web GUI 表面运行，关闭时这些插件的功能可能报错或不生效".to_string()
    } else if s.compat_opened_once {
        "本次已在浏览器打开过——页面独立存活，可重复点击".to_string()
    } else {
        "未打开——按需加载：不打开则零内存占用".to_string()
    };
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .key("compat-toggle")
                .role("button")
                .label("切换 React 兼容层")
                .focusable(true)
                .w_full()
                .h(30.0)
                .center_y()
                .gap(8.0)
                .radius(6.0)
                .child(text(toggle_label).font(type_::BODY).color(toggle_color))
                .child(text("React 兼容层（web GUI 表面）").font(type_::BODY).color(t.text))
                .on_press(|s: &mut State| {
                    s.compat_enabled = !s.compat_enabled;
                    save_settings(s);
                }),
        )
        .child(
            text("React 插件（client plugins）是运行在官方 web GUI 内的 React 组件；本客户端为原生渲染，插件界面需在浏览器表面打开。按需加载：只有点击打开才启动浏览器，不打开零占用；若从未打开，依赖该表面的插件功能可能报错或不生效。")
                .font(type_::LABEL.lh(18.0))
                .color(t.text_secondary),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(
                    row()
                        .key("compat-open")
                        .role("button")
                        .label("在浏览器中打开 React 兼容层")
                        .focusable(can_open)
                        .h(30.0)
                        .px(12.0)
                        .radius(6.0)
                        .center_y()
                        .fill(if can_open { tok::accent(0, s.dark).alpha(0.75) } else { t.separator.alpha(0.4) })
                        .child(text("在浏览器中打开").font(type_::LABEL).color(if can_open { Color::WHITE } else { t.text_secondary }))
                        .on_press(move |s: &mut State| {
                            if !s.compat_enabled {
                                return;
                            }
                            if let Some(url) = s.web_url.clone() {
                                s.compat_opened_once = true;
                                open_in_browser(&url);
                            }
                        }),
                )
                .child(text(status_text).font(type_::LABEL).color(t.text_secondary).truncate()),
        );
    // 官方设置模态形态：左 nav 五节+右内容区（~760px 宽卡）。
    let nav_items = [
        ("account", "账号与余额", "◉"),
        ("general", "通用设置", "⚙"),
        ("models", "模型", "◈"),
        ("plugins", "内置插件", "✦"),
        ("presets", "Agent 预设", "▣"),
    ];
    let mut nav = col().w(150.0).h_full().gap(2.0).py(4.0);
    for (id, label, glyph) in nav_items {
        let active = s.settings_nav == label;
        let label_owned = label.to_string();
        nav = nav.child(
            row()
                .key(format!("snav-{id}"))
                .role("button")
                .label(label)
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .fill(if active { t.hover } else { Color::TRANSPARENT })
                .child(text(glyph).font(type_::LABEL).color(if active { t.text } else { t.text_secondary }).w(16.0))
                .child(text(label).font(type_::BODY).color(if active { t.text } else { t.text_secondary }))
                .on_press(move |s: &mut State| s.settings_nav = label_owned.clone()),
        );
    }
    // 内容区按节分发：通用=React 兼容层本体；模型/预设=catalog 只读陈列；账号/插件=壳位。
    let content: El = match s.settings_nav.as_str() {
        "模型" => {
            let mut c = col().w_full().gap(6.0);
            if let Some(cat) = &s.catalog {
                for g in &cat.groups {
                    c = c.child(text(g.name.clone()).font(type_::LABEL).color(t.text_secondary));
                    for mdl in &g.models {
                        c = c.child(
                            row()
                                .w_full()
                                .h(24.0)
                                .px(8.0)
                                .center_y()
                                .child(text(if mdl.name.is_empty() { mdl.id.clone() } else { mdl.name.clone() }).font(type_::BODY).color(t.text)),
                        );
                    }
                }
            } else {
                c = c.child(text("模型目录加载中…").font(type_::BODY).color(t.text_secondary));
            }
            c.into()
        }
        "Agent 预设" => {
            let mut c = col().w_full().gap(4.0);
            if s.agent_presets.is_empty() {
                c = c.child(text("预设目录未拉取——在 blank 会话 composer 打开预设菜单即拉取").font(type_::BODY).color(t.text_secondary));
            }
            for (id, name, desc, is_default) in &s.agent_presets {
                c = c.child(
                    col()
                        .w_full()
                        .px(8.0)
                        .py(4.0)
                        .child(
                            text(format!("{}{}", if name.is_empty() { id.clone() } else { name.clone() }, if *is_default { "（默认）" } else { "" }))
                                .font(type_::BODY)
                                .color(t.text),
                        )
                        .child(text(desc.lines().next().unwrap_or("")).font(type_::LABEL).color(t.text_secondary).truncate()),
                );
            }
            c.into()
        }
        "账号与余额" => {
            let mut c = col().w_full().gap(8.0);
            if s.account_name.is_empty() {
                c = c.child(text("账号信息加载中…").font(type_::BODY).color(t.text_secondary));
            } else {
                c = c
                    .child(
                        row()
                            .w_full()
                            .h(30.0)
                            .gap(8.0)
                            .center_y()
                            .child(
                                row()
                                    .w(30.0)
                                    .h(30.0)
                                    .radius(15.0)
                                    .center()
                                    .fill(tok::accent(0, s.dark).alpha(0.7))
                                    .child(text(s.account_name.chars().next().unwrap_or('?').to_string()).font(type_::LABEL).color(Color::WHITE)),
                            )
                            .child(
                                col()
                                    .gap(1.0)
                                    .child(text(s.account_name.clone()).font(type_::BODY).color(t.text))
                                    .child(text(s.account_contact.clone()).font(type_::LABEL).color(t.text_secondary)),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .h(24.0)
                            .center_y()
                            .child(text("可用余额").font(type_::BODY).color(t.text_secondary).w(110.0))
                            .child(text(format!("¥{}", s.account_balance)).font(type_::BODY).color(t.text)),
                    );
            }
            c.into()
        }
        "内置插件" => {
            col()
                .w_full()
                .gap(6.0)
                .child(text("React 兼容层状态").font(type_::BODY).color(t.text))
                .child(
                    text(if s.compat_enabled {
                        "已启用——React 插件宿主按需拉起（插件渲染时）"
                    } else {
                        "已关闭——宿主进程零占用"
                    })
                    .font(type_::BODY)
                    .color(t.text_secondary),
                )
                .child(text("开关在「通用设置」节").font(type_::LABEL).color(t.text_secondary.alpha(0.6)))
                .into()
        }
        _ => body.into(),
    };
    let shell = row()
        .w_full()
        .h(420.0)
        .gap(10.0)
        .child(nav)
        .child(el().w(1.0).h_full().fill(t.separator))
        .child(col().grow(1.0).min_w(0.0).h_full().py(4.0).px(6.0).child(content));
    Dialog::new("settings-dialog", "设置")
        .open(s.settings_open)
        .fit()
        .width(720.0)
        .close_label("关闭设置")
        .on_close(|s: &mut State| s.settings_open = false)
        .child(shell)
        .build(&kit, layers);
}

/// 模型选择下拉（rune-kit Select）：catalog 未到/无会话时降级为空占位。
/// 选项值 = "provider/model" 组合串（唯一且能拆回 selectModel 的两半实参），
/// 按 provider 组分组显示。当前值 = 会话投影（timeline.model_spec）或 catalog default。
/// 文件预览 overlay：官方右侧栏资源预览的内联等价（Dialog 模态复用设置面板模式）。
/// 文本走 markdown 围栏（语法高亮零成本）；错误/二进制给引导文案。
/// danger-full-access 风险门：上游 confirm.title "Enable Full access?" 的等价确认。
/// 确认 = 执行挂起的 /permission 命令；取消 = 丢弃。
fn perm_risk_dialog(s: &State, layers: &mut Vec<El>) {
    let t = tok::theme(s.dark);
    let kit = Kit::neutral(s.dark);
    let Some(line) = &s.perm_risk_pending else {
        Dialog::new("perm-risk-dialog", "启用完全权限？").open(false).build(&kit, layers);
        return;
    };
    let line_c = line.clone();
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text("完全权限（Full access）会减少确认步骤，允许直接执行更多操作——包括写工作区外的文件与执行外部命令。仅在信任当前任务时启用。")
                .font(type_::BODY)
                .color(t.text)
                .w_full()
                .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    row()
                        .key("perm-risk-confirm")
                        .role("button")
                        .label("确认启用完全权限")
                        .focusable(true)
                        .h(26.0)
                        .px(10.0)
                        .radius(5.0)
                        .center_y()
                        .fill(tok::accent(2, s.dark).alpha(0.6))
                        .child(text("确认启用").font(type_::LABEL).color(t.text))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::RunCommand { session_id: sid, line: line_c.clone() });
                            }
                            s.perm_risk_pending = None;
                        }),
                )
                .child(
                    row()
                        .key("perm-risk-cancel")
                        .role("button")
                        .label("取消权限切换")
                        .focusable(true)
                        .h(26.0)
                        .px(10.0)
                        .radius(5.0)
                        .center_y()
                        .fill(t.control_off.alpha(0.5))
                        .child(text("取消").font(type_::LABEL).color(t.text))
                        .on_press(|s: &mut State| s.perm_risk_pending = None),
                ),
        );
    Dialog::new("perm-risk-dialog", "启用完全权限？")
        .open(true)
        .fit()
        .width(420.0)
        .close_label("关闭风险确认")
        .on_close(|s: &mut State| s.perm_risk_pending = None)
        .child(body)
        .build(&kit, layers);
}

fn preview_dialog(s: &State, layers: &mut Vec<El>) {
    let t = tok::theme(s.dark);
    let kit = Kit::neutral(s.dark);
    let Some((path, content, truncated)) = &s.preview else {
        Dialog::new("preview-dialog", "文件预览").open(false).build(&kit, layers);
        return;
    };
    let body_content = match content {
        Ok(body_text) => {
            let lang = ext_lang(path);
            let fence = format!("```{lang}
{body_text}
```");
            let style = md_style(s.dark);
            let rendered = Markdown::new(fence.as_str())
                .selectable(true)
                .wrap_anywhere(true)
                .render(&style)
                .min_w(0.0);
            let mut c = col().w_full().child(rendered);
            if *truncated {
                c = c.child(text("—— 512KB 截断，完整内容请在文件夹中打开 ——").font(type_::LABEL).color(tok::accent(3, s.dark)));
            }
            c
        }
        Err(msg) => col().w_full().child(text(msg.clone()).font(type_::BODY).color(tok::accent(2, s.dark))),
    };
    let path_c = path.clone();
    let body = col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(text(path.clone()).font(type_::LABEL).color(t.text_secondary).truncate())
                .child(spacer())
                .child(
                    row()
                        .key("preview-explorer")
                        .role("button")
                        .label("在文件夹中显示")
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(4.0)
                        .center_y()
                        .fill(t.control_off.alpha(0.5))
                        .child(text("在文件夹中显示").font(type_::LABEL).color(t.text))
                        .on_press(move |_s: &mut State| {
                            #[cfg(windows)]
                            {
                                // /select 需反斜杠——selective 化只在此处，不入路径库。
                                let native = path_c.replace('/', "\\");
                                let _ = std::process::Command::new("explorer.exe").arg("/select,").arg(&native).spawn();
                            }
                        }),
                ),
        )
        .child(el().w_full().h(420.0).scroll(rune::ScrollSpec::default()).child(body_content));
    Dialog::new("preview-dialog", "文件预览")
        .open(true)
        .fit()
        .width(680.0)
        .close_label("关闭预览")
        .on_close(|s: &mut State| s.preview = None)
        .child(body)
        .build(&kit, layers);
}

fn model_select(s: &State, layers: &mut Vec<El>) -> El {
    let Some(cat) = &s.catalog else {
        return el().w(0.0).h(0.0).into();
    };
    // 官方 trigger 形态：显示模型名（MiniMax-M2.7）而非 provider/model 机内 spec。
    // 选项串 = 显示名（重名缀组名消歧）；choose 时反查 spec——spec 仍是内部唯一真值。
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut display_of: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for g in &cat.groups {
        for m in &g.models {
            let spec = format!("{}/{}", g.id, m.id);
            let base = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
            // 同名冲突：缀 provider 组名消歧（minimax-cn 与 stepfun 可能同名模型）。
            let clash = cat.groups.iter().any(|g2| g2.id != g.id && g2.models.iter().any(|m2| (if m2.name.is_empty() { &m2.id } else { &m2.name }) == &base));
            let display = if clash { format!("{base}（{}）", g.name) } else { base };
            display_of.insert(spec, display.clone());
            pairs.push((g.name.clone(), display));
        }
    }
    if pairs.is_empty() {
        return el().w(0.0).h(0.0).into();
    }
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(g, o)| (g.as_str(), o.as_str())).collect();
    let current_spec = s.timeline.model_spec.as_deref().or(cat.default_spec.as_deref());
    let current = current_spec.and_then(|sp| display_of.get(sp).map(|x| x.as_str()));
    let kit = Kit::neutral(s.dark);
    let has_session = s.selected.is_some();
    Select::grouped("model-select", &refs)
        .placeholder("选择模型")
        .width(210.0)
        .menu_width(280.0)
        .current(current)
        .open(s.model_open)
        .disabled(!has_session)
        .on_toggle(|s: &mut State| s.model_open = !s.model_open)
        .on_close(|s: &mut State| s.model_open = false)
        .on_choose(|s: &mut State, v: &str, _tx| {
            s.model_open = false;
            let Some(session_id) = s.selected.clone() else { return };
            // 显示名反查 spec（与上方 display_of 同规则重建——catalog 是唯一真源）。
            let mut found: Option<(String, String)> = None;
            if let Some(cat) = &s.catalog {
                'outer: for g in &cat.groups {
                    for m in &g.models {
                        let base = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
                        let clash = cat.groups.iter().any(|g2| g2.id != g.id && g2.models.iter().any(|m2| (if m2.name.is_empty() { &m2.id } else { &m2.name }) == &base));
                        let display = if clash { format!("{base}（{}）", g.name) } else { base };
                        if display == v {
                            found = Some((g.id.clone(), m.id.clone()));
                            break 'outer;
                        }
                    }
                }
            }
            let Some((provider, model)) = found else { return };
            s.send(Cmd::SelectModel {
                session_id,
                provider,
                model,
                effort: None,
            });
        })
        .build(&kit, layers)
        .into()
}

/// 回放 smoke 捕获的真实帧（%TEMP%/dsh-shell-capture.jsonl 里 follow 流的 item），
/// 让 headless 快照渲染出与 live 完全一致的时间线，供端到端核对。
fn replay_scene(s: &mut State) {
    s.conn = Conn::Ready(65278);
    s.sessions = vec![
        SessionInfo { id: "session-82fa844f-dc88-45b5-a135-78a9eb08ffd3".into(), title: "Count from 1 to 30".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
        SessionInfo { id: "session-207516fa-99f6-44da-9b09-50c9d2864eb4".into(), title: "Ocean essay writing request".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
    ];
    s.selected = Some("session-82fa844f-dc88-45b5-a135-78a9eb08ffd3".into());
    let path = std::env::temp_dir().join("dsh-shell-capture.jsonl");
    let Ok(text) = std::fs::read_to_string(&path) else {
        s.timeline.push(RowKind::Error, format!("无 capture 文件: {}", path.display()));
        return;
    };
    for line in text.lines() {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if frame.get("type").and_then(serde_json::Value::as_str) != Some("item") {
            continue;
        }
        // 与 net 层同一解包助手：内外层形状都容忍。
        let inner = net::payload(&frame);
        // 流甄别按内容而非 streamId：round-4 加了 workspace/follow 后流编号漂移
        //（s1=$events、s2=workspace、s3=session 是典型序但依赖建流时序），
        // 会话时间线帧的判别特征是 payload type ∈ {snapshot, event}。
        let ty = inner.get("type").and_then(serde_json::Value::as_str).unwrap_or("");
        if ty != "snapshot" && ty != "event" {
            continue;
        }
        s.timeline.fold(&inner);
    }
}

/// demo 场景：fold 合成事件走真实 reducer 路径，覆盖 round-2 全部视觉要素——
/// 用户/助手/思考/工具合并行、待决+已决审批卡片、工作指示行。
fn demo_scene(s: &mut State) {
    use serde_json::json;
    s.conn = Conn::Ready(57760);
    s.sessions = vec![
        SessionInfo { id: "01JZX4A1demo0001".into(), title: "重构 wire 客户端".into(), running: true, blank: false, cwd: "C:/projects/dsh-desktop".into(), updated_at: 300 , parent_id: String::new() },
        SessionInfo { id: "01JZX4A1demo0sub".into(), title: "探索代码库结构".into(), running: false, blank: false, cwd: String::new(), updated_at: 350, parent_id: "01JZX4A1demo0001".into() },
        SessionInfo { id: "01JZX4A1demo0002".into(), title: "Rust 里怎么写状态机".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
        SessionInfo { id: "01JZX4A1demo0003".into(), title: String::new(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
        SessionInfo { id: "01JZX4A1demo0004".into(), title: "老标题：布线整理".into(), running: false, blank: false, cwd: String::new(), updated_at: 400 , parent_id: String::new() },
    ];
    s.selected = Some("01JZX4A1demo0001".into());
    let ev = |ety: &str, data: serde_json::Value| {
        json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
    };
    s.timeline.fold(&json!({
        "type": "snapshot", "header": {"version": 4}, "cursor": 4, "hasMore": true,
        "projections": {"values": {"title": "重构 wire 客户端"}},
        "records": [
            {"type":"event","event":{"type":"turn/start","seq":0,"time":0,"data":{"turn":1}}},
            {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                "content":[{"type":"text","text":"帮我把这个 RPC 客户端改成复用连接"}],
                "source":{"kind":"user","rpcId":"r1"},"role":"user"}}},
        ],
    }));
    s.timeline.fold(&ev("assistant/message", json!({
        "turn": 1, "step": 1,
        "message": {"role": "assistant", "id": "demo-msg-1", "content": [
            {"type": "reasoning", "text": "用户想要复用连接。先看看 http.rs 里现在怎么写的……"},
            {"type": "text", "text": "好的。当前 `rpc` 每次新建 TCP 连接，开销在 loopback 上大约 1-2ms。\n\n建议改成 keep-alive 复用："},
            {"type": "tool-call", "id": "call-demo-1", "name": "read", "arguments": "{\"file_path\":\"src/http.rs\"}"},
        ]},
    })));
    // 已决审批（历史）：展示决议态。
    s.timeline.fold(&ev("approval/asked", json!({
        "id": "appr-demo-old", "toolName": "pwsh", "callId": "call-demo-old",
        "reason": "escalate sandbox to danger-full-access: 读取系统时钟",
    })));
    s.timeline.fold(&ev("approval/decided", json!({"id": "appr-demo-old", "outcome": "allowed-once"})));
    // 工具结果并入调用行（实证主路径）。
    s.timeline.fold(&ev("tool/result", json!({
        "turn": 1, "step": 1,
        "message": {"role": "tool", "toolCallId": "call-demo-1",
            "content": [{"type": "text", "text": "use std::net::TcpStream;
use std::io::{Read, Write};

/// 每次调用新建连接的朴素实现。
pub fn get(port: u16, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((\"127.0.0.1\", port))?;
    let req = format!(\"GET {} HTTP/1.0\r\n\r\n\", path);
    stream.write_all(req.as_bytes())?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf)?;
    Ok(buf)
}"}], "isError": false},
    })));
    s.timeline.fold(&ev("step/end", json!({"turn": 1, "step": 1})));
    // 待决审批（live 交互）：seed 对应 waterfall 句柄，按钮可点。
    s.timeline.fold(&ev("turn/start", json!({"turn": 2})));
    s.timeline.fold(&ev("user/message", json!({
        "content": [{"type": "text", "text": "用 pwsh 跑一下 Get-Date"}],
        "source": {"kind": "user", "rpcId": "r2"}, "role": "user",
    })));
    s.timeline.fold(&ev("step/start", json!({"turn": 2, "step": 1})));
    s.timeline.fold(&ev("assistant/message", json!({
        "turn": 2, "step": 1,
        "message": {"role": "assistant", "content": [
            {"type": "tool-call", "id": "call-demo-2", "name": "pwsh", "arguments": "{\"command\":\"Get-Date\",\"sandbox_permissions\":\"danger-full-access\"}"},
        ]},
    })));
    s.timeline.fold(&ev("approval/asked", json!({
        "id": "appr-demo-live", "toolName": "pwsh", "callId": "call-demo-2",
        "reason": "escalate sandbox to danger-full-access: 需要提升权限执行 shell 命令",
    })));
    s.waterfalls.push(Waterfall {
        event_id: "demo-event-1".into(),
        session_id: "01JZX4A1demo0001".into(),
        call_id: Some("call-demo-2".into()),
        display: "允许本次操作使用 danger-full-access 权限：需要提升权限执行 shell 命令 Get-Date".into(),
        answered: None,
        answer_error: None,
    });
    // 工作指示保持在 Tool 相位：assistant 已交付 tool-call，审批未决、工具未执行——
    // 这正是 live 审批等待时的真实相位（step/end 未到，working 不清除）。
    // 归档视觉要素：demo0003 已在归档集（sidebar 过滤证据——它不应出现）；
    // demo0002 armed（行内二段确认态：「归档？ [归档] [×]」）。
    s.archived.insert("01JZX4A1demo0003".into());
    s.archive_armed = Some("01JZX4A1demo0002".into());
    // 展开视觉实证：read 工具行预置展开——args/result 全文块应可见。
    if let Some(id) = s.timeline.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "call-demo-1")).map(|r| r.id) {
        s.expanded_tools.insert(id);
    }
    // 上下文压缩视觉实证：summary 落信息行（start/end 机械静默）。
    s.timeline.fold(&ev("compaction/summary", json!({
        "compactionId": "cmp-demo", "shadowedTokenCount": 45000,
        "summary": [{"type": "text", "text": "用户要求重构 wire 客户端的连接管理为 keep-alive 复用"}],
    })));
    // 任务清单视觉实证：三态混合（completed 淡 / in_progress accent / pending）。
    s.timeline.fold(&ev("todo/write", json!({"todos": [
        {"content": "复用连接改造设计", "status": "completed"},
        {"content": "实现 keep-alive 连接池", "status": "in_progress"},
        {"content": "补回归测试", "status": "pending"},
    ]})));
    // 命令反馈视觉实证：/permission 查询的 run+done 生命周期（run 静默、done 成行）。
    s.timeline.fold(&ev("command/run", json!({"commandId": "cmd-demo-1", "name": "permission", "args": "", "source": {"kind": "user"}})));
    s.timeline.fold(&ev("command/done", json!({"commandId": "cmd-demo-1", "kind": "success", "text": "current preset workspace-write (available: read-only, workspace-write, danger-full-access)"})));
    // 排队视觉实证：生成中追加的两条 prompt——走真实 splice 折叠路径（非直接塞字段）。
    s.timeline.fold(&ev("agent/inbox/spliced", json!({
        "target": "next-turn", "start": 0, "inserted": [
            {"id": "q-demo-1", "content": [{"type": "text", "text": "顺便把 ultrafly 的用法也总结一下"}]},
    ]})));
    s.timeline.fold(&ev("agent/inbox/spliced", json!({
        "target": "next-turn", "start": 1, "inserted": [
            {"id": "q-demo-2", "content": [{"type": "text", "text": "再把结果写到 C:/temp/out.md 里"}]},
    ]})));
    // 设置面板视觉实证：开启态 + 兼容层已启用 + web_url 就绪——
    // toggle/提示文案/打开按钮三要素应全部可见。
    s.settings_open = false; // 已验证入库——常开阻碍同场景其他条带的 UIA 验证（模态霸占 a11y 树）
    s.compat_enabled = true;
    s.web_url = Some("http://127.0.0.1:57760/?token=demo-token".into());
    // 排队编辑态视觉实证：q-demo-1 行内编辑中（预填全文改了一半）。
    // 文件附件视觉实证：两条待发送文件行（名称 + ✕ 移除）。
    // messageFeedback 视觉实证：demo-msg-1 已评 positive——thumbs 行渲染 + on 态填充。
    s.feedback.insert("demo-msg-1".into(), ("positive".into(), "v7".into()));
    // deliverables 视觉实证：三条交付物（含重复 path 去重语义 + 长描述 tooltip）。
    s.timeline.fold(&ev("deliverables/presented", serde_json::json!({
        "turn": 1, "callId": "c-demo",
        "files": [
            {"path": "src/http.rs", "description": "keep-alive 连接池实现"},
            {"path": "docs/migration.md"},
            {"path": "src/pool.rs", "description": "池化核心：余热复用 + 并发上限"},
        ],
    })));
    s.pending_files.push(("main.rs".into(), vec![0u8; 42_000].into()));
    s.pending_files.push(("design.pdf".into(), vec![0u8; 1_280_000].into()));
    // 任务输出展开视觉实证：bash-1 展开 + 多行输出尾（lossy 省略头注）。
    s.job_expanded = Some("bash-1".into());
    s.job_output = "test auth login ... ok
test auth refresh ... ok
test wire mux ... ok
".repeat(2);
    s.job_output_lossy = true;
    // @ 文件提及候选视觉实证：活动 token + 混合候选（文件/目录）。
    s.at_token = "@car".into();
    for (path, is_dir) in [("rune/Cargo.toml", false), ("rune/Cargo.lock", false), ("rune/crates", true)] {
        s.at_candidates.push((path.into(), is_dir));
    }
    // 后台任务条带视觉实证：三态混合（running 带进度+✕ / completed / failed 带原因）。
    for (id, kind, label, status, progress, detail) in [
        ("bash-1", "bash", "npm test", "running", Some("3/10"), None),
        ("subagent-2", "subagent", "explore repo", "completed", None, Some("exit code: 0")),
        ("bash-3", "bash", "cargo build", "failed", None, Some("exit code: 101")),
    ] {
        s.jobs.push(net::JobInfo {
            id: id.into(),
            kind: kind.into(),
            label: label.into(),
            status: status.into(),
            progress: progress.map(str::to_string),
            detail: detail.map(str::to_string),
        });
    }
    // 图片附件视觉实证：两张待发送缩略图 + 移除按钮（1×1 红点/蓝点程序生成像素）。
    for rgb in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
        let px = rune::Pixels::new();
        px.set(1, 1, rgb.to_vec());
        s.pending_images.push(PendingImage {
            png: vec![137u8, 80, 78, 71].into(),
            size: (1, 1),
            pixels: px,
        });
    }
    s.queue_editing = Some("q-demo-1".into());
    let mut qe_edit = TextEdit::default();
    qe_edit.insert("顺便把 ultrafly 的用法也总结一下，并对比替代方案");
    s.queue_edit = qe_edit;
    let mut cwd_edit = TextEdit::default();
    cwd_edit.insert("C:/projects/other-repo");
    s.new_session_cwd = cwd_edit;
    // 搜索视觉实证：已提交 "复用连接" 的结果态——demo0001 命中带 snippet，
    // 不在会话表的陌生 id 也要兜底渲染（搜索能命中已归档/未列表化的会话）。
    let mut qe = TextEdit::default();
    qe.insert("复用连接");
    s.search_edit = qe;
    s.search_results = Some(("复用连接".into(), vec![
        ("01JZX4A1demo0001".into(), "…建议改成 keep-alive 复用：当前 rpc 每次新建 TCP 连接…".into()),
        ("session-stranger-9x".into(), "…这个连接复用问题在另一个项目也出现过…".into()),
    ]));
    // 斜杠命令建议视觉实证：composer 输入 "/p" + 目录缓存——过滤行应只留 permission/plan。
    s.command_catalogs.insert("01JZX4A1demo0001".into(), vec![
        ("compact".into(), "Compact the session context".into()),
        ("export".into(), "Export the session".into()),
        ("feedback".into(), "Send feedback".into()),
        ("goal".into(), "Set or show the session goal".into()),
        ("permission".into(), "Switch the permission preset (sandbox mode + approval policy)".into()),
        ("plan".into(), "Toggle plan mode".into()),
    ]);
    let mut ce = TextEdit::default();
    ce.insert("/p");
    s.input = ce;
    // 重命名编辑态视觉实证：demo0004 预置编辑中（键入一半的新标题）。
    s.renaming = Some("01JZX4A1demo0004".into());
    let mut edit = TextEdit::default();
    edit.insert("布线整理与文档收尾");
    s.rename_edit = edit;
}

/// markdown 场景：fold 合成事件走真实 reducer 路径，覆盖 round-3 的 markdown 渲染要素——
/// 标题/加粗/行内代码/有序无序列表/表格/引用/链接、带中文注释的 rust 代码块（语法高亮）、
/// 50KB+ 长文（memo+parse 缓存的性能 sanity）、以及 open step 内 streaming 行的
/// 未闭合标记尾巴（** 不收尾，streaming 渲染不画裸星号）。
/// 末尾 tool-call 块让 working 停在 Tool 相位：frames dump 期间 3fps tick 持续触发
/// view 重建——行级 memo 命中则帧耗平稳（性能断言的观察口）。
fn markdown_scene(s: &mut State) {
    use serde_json::json;
    s.conn = Conn::Ready(57760);
    s.sessions = vec![
        SessionInfo { id: "01JZX4A1md000001".into(), title: "keep-alive 改造方案".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
        SessionInfo { id: "01JZX4A1md000002".into(), title: "海洋长文".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() },
    ];
    s.selected = Some("01JZX4A1md000001".into());
    let ev = |ety: &str, data: serde_json::Value| {
        json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
    };

    // ── turn 1：50KB+ 长文（定稿，step/end 已闭）——memo/parse 缓存的性能压测负载。
    let chunk = "深海覆盖了地球表面三分之二以上的面积，然而人类真正探索过的部分不足百分之五。**马里亚纳海沟** 的最深处接近一万一千米，足以淹没整座珠穆朗玛峰。在那样的压力与黑暗中，生命依然找到了自己的方式：化能合成细菌围绕热液喷口形成群落，端足类、盲虾与狮子鱼在其中穿行，`hydrothermal vent` 周围的温度梯度跨越数百度。\n\n海洋并不遥远。我们呼吸的氧气大约有一半来自海洋中的浮游植物——一片看不见的森林，漂流在光里。海洋调节着空气的温度，储存热量再缓慢释放，这就是为什么沿海城市比内陆城市更温和。当我们谈论气候的时候，很大程度上就是在谈论海洋。\n\n";
    let mut long = String::new();
    let mut sec = 0;
    while long.len() < 52_000 {
        if sec % 5 == 0 {
            long.push_str(&format!("## 第 {} 节 深海速写\n\n", sec / 5 + 1));
        }
        long.push_str(chunk);
        sec += 1;
    }
    s.timeline.fold(&json!({
        "type": "snapshot", "header": {"version": 4}, "cursor": 4, "hasMore": false,
        "projections": {"values": {"title": "keep-alive 改造方案"}},
        "records": [
            {"type":"event","event":{"type":"turn/start","seq":0,"time":0,"data":{"turn":1}}},
            {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                "content":[{"type":"text","text":"把海洋那篇展开写成长文"}],
                "source":{"kind":"user","rpcId":"r1"},"role":"user"}}},
        ],
    }));
    s.timeline.fold(&ev("assistant/message", json!({
        "turn": 1, "step": 1,
        "message": {"role": "assistant", "content": [
            {"type": "text", "text": long},
        ]},
    })));
    s.timeline.fold(&ev("step/end", json!({"turn": 1, "step": 1})));

    // ── turn 2：紧凑的富 markdown 答案（定稿）——标题/加粗/行内代码/两类列表/表格/引用/链接。
    s.timeline.fold(&ev("turn/start", json!({"turn": 2})));
    s.timeline.fold(&ev("user/message", json!({
        "content": [{"type": "text", "text": "用 markdown 总结一下 keep-alive 的改造方案，带表格"}],
        "source": {"kind": "user", "rpcId": "r2"}, "role": "user",
    })));
    let rich = r#"## 方案概览

把 `rpc` 客户端改成 **keep-alive 复用**，核心收益：

- 握手开销归零：loopback 上每次省 `1-2ms`
- 内核连接表压力下降一个数量级
- 实现集中在 `pool.rs`，**不影响**上层调用方

### 实施步骤

1. 新增 `Pool` 结构管理空闲连接
2. `send` 路径改为先取后还
3. 空闲超时 30s 后台回收

| 指标 | 现状 | 复用后 |
|:-----|-----:|-------:|
| p50 延迟 | 2.1ms | 0.3ms |
| p99 延迟 | 9.8ms | 1.2ms |
| 连接数/秒 | 1200 | 3 |

> 注意：复用连接必须处理半开状态，否则会读到对端 RST。

细节参考 [deepseek 文档](https://api-docs.deepseek.com/) 与 `rfc9110`。"#;
    s.timeline.fold(&ev("step/start", json!({"turn": 2, "step": 1})));
    s.timeline.fold(&ev("assistant/message", json!({
        "turn": 2, "step": 1,
        "message": {"role": "assistant", "content": [
            {"type": "text", "text": rich},
        ]},
    })));
    s.timeline.fold(&ev("step/end", json!({"turn": 2, "step": 1})));

    // ── turn 3：streaming 中的回答（无 step/end，open step）——带中文注释的 rust 代码块
    // （语法高亮）+ 未闭合加粗尾巴；tool-call 块让 working 停在 Tool 相位（3fps tick）。
    s.timeline.fold(&ev("turn/start", json!({"turn": 3})));
    s.timeline.fold(&ev("user/message", json!({
        "content": [{"type": "text", "text": "连接池本身怎么实现？写个 rust 例子"}],
        "source": {"kind": "user", "rpcId": "r3"}, "role": "user",
    })));
    s.timeline.fold(&ev("step/start", json!({"turn": 3, "step": 1})));
    let streaming_text = r#"先看连接池的骨架实现：

```rust
// 复用连接：keep-alive 连接池。这是一行故意写得特别特别长的中文注释，用来验证超出卡片宽度的代码行在默认配置下会软换行而不是溢出卡片边缘或者横向滚动
pub struct Pool {
    idle: Vec<Conn>,  // 空闲连接队列，后进先出
}

impl Pool {
    /// 取一条连接：优先复用空闲连接，没有再新建
    pub fn get(&mut self) -> Conn {
        // 命中空闲则零握手成本；否则走 dial 新建
        self.idle.pop().unwrap_or_else(Conn::dial)
    }
}
```

连接池的瓶颈在**空闲回收**策略：太深则占用 fd，太浅则失去复用意义。推荐配合 `tokio::time::interval` 做惰性回收，**正在展开"#;
    s.timeline.fold(&ev("assistant/message", json!({
        "turn": 3, "step": 1,
        "message": {"role": "assistant", "content": [
            {"type": "text", "text": streaming_text},
            {"type": "tool-call", "id": "call-md-1", "name": "read", "arguments": "{\"file_path\":\"src/pool.rs\"}"},
        ]},
    })));
    // 故意不折 step/end：open step 保持打开，文本行即 streaming 行。
}

/// modelsel 场景：seed catalog（实证形状：3 groups + default）+ model_open=true，
/// headless 快照渲染出开着的 listbox overlay——验证 root/layers 接线与分组选项形状。
fn modelsel_scene(s: &mut State) {
    use serde_json::json;
    s.conn = Conn::Ready(57760);
    s.sessions = vec![SessionInfo { id: "01JZX4A1ms000001".into(), title: "模型选择验证".into(), running: false, blank: false, cwd: String::new(), updated_at: 100 , parent_id: String::new() }];
    s.selected = Some("01JZX4A1ms000001".into());
    s.catalog = Some(net::CatalogInfo {
        default_spec: Some("stepfun/step-5-preview".into()),
        groups: vec![
            net::CatalogGroup {
                id: "stepfun".into(),
                name: "StepFun".into(),
                models: vec![
                    net::CatalogModel { id: "step-5-preview".into(), name: "Step 5 Preview".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "step-5".into(), name: "Step 5".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "deepseek-official".into(),
                name: "DeepSeek 官方".into(),
                models: vec![
                    net::CatalogModel { id: "deepseek-chat".into(), name: "DeepSeek Chat".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "deepseek-reasoner".into(), name: "DeepSeek Reasoner".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "deepseek-account".into(),
                name: "DeepSeek 账户".into(),
                models: vec![net::CatalogModel { id: "deepseek-v4-pro".into(), name: "DeepSeek V4 Pro".into(), efforts: vec![], default_effort: None }],
            },
        ],
    });
    s.model_open = true;
    // 会话投影有当前值：trigger 应显示它而非 default。
    s.timeline.fold(&json!({
        "type": "snapshot", "header": {"version": 4}, "cursor": 1, "hasMore": false,
        "projections": {"values": {
            "title": "模型选择验证",
            "modelSelection": {"lastUsed": null, "next": {"provider": "deepseek-official", "model": "deepseek-chat"}}
        }},
        "records": [
            {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                "content":[{"type":"text","text":"你好"}],
                "source":{"kind":"user","rpcId":"r1"},"role":"user"}}},
        ],
    }));
}

fn main() {
    env_logger_init();
let spec = AppSpec::<State> {
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[("demo", demo_scene), ("replay", replay_scene), ("markdown", markdown_scene), ("modelsel", modelsel_scene)],
        ..AppSpec::new("dsh — DeepSeek Harness", (1100.0, 760.0), State::new, view)
    };
    let app = App::new(spec);
    // storybook 属内部开发仪器：仅 --playground 显式求取时接线——
    // 日常壳面不应挂着 stories 计数与 Playground 节（官方 GUI 无此物）。
    let app = if std::env::args().any(|a| a == "--playground" || a.starts_with("--playground=")) {
        app.playground(rune::Playground::new())
    } else {
        app
    };
    app
        .on_close(|s: &mut State, _tx| {
            // 共享槽取走 host 并杀子进程树（幂等——net 的 smoke 退出可能已先杀）。
            if let Some(host) = s.host.take() {
                net::kill_shared_host(&host);
            }
            s.send(Cmd::Shutdown);
        })
        .run();
}

fn env_logger_init() {
    eprintln!(
        "[dsh-shell] starting{}",
        if smoke_enabled() { " (smoke mode)" } else { "" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyev(key: rune::Key, shift: bool, cmd: bool, alt: bool, ctrl: bool) -> rune::KeyEvent {
        rune::KeyEvent { key, mods: rune::Mods { shift, cmd, alt, ctrl, logo: false } }
    }

    #[test]
    fn session_ref_uri_matches_host_encoding() {
        // 权威对照：node Buffer.from(JSON.stringify('session-abc-123'),'utf8').toString('base64url')
        // = "InNlc3Npb24tYWJjLTEyMyI"（dsh-session-reference 包实证算法）。
        assert_eq!(
            encode_session_ref_uri("session-abc-123"),
            "dsh-session:InNlc3Npb24tYWJjLTEyMyI"
        );
        // mention 全形 + 标签转义（] 与 \ 反斜杠转义）。
        assert_eq!(
            format_session_ref_mention("session-abc-123", "标题]x"),
            "@[标题\\]x](dsh-session:InNlc3Npb24tYWJjLTEyMyI)"
        );
    }

    #[test]
    fn shortcut_chords_match_official_set() {
        // Ctrl+Alt+N/B/K 与 Ctrl+Shift+O、Ctrl+Alt+, ——is_command 对 Windows
        // 的 Command(char) 与 ctrl-text 双形兼容。
        let n = keyev(rune::Key::Command('n'), false, true, true, true);
        assert!(matches!(shortcut_of(&n), Some(Shortcut::NewSession)));
        let b = keyev(rune::Key::Command('b'), false, true, true, true);
        assert!(matches!(shortcut_of(&b), Some(Shortcut::ToggleSidebar)));
        let k = keyev(rune::Key::Command('k'), false, true, true, true);
        assert!(matches!(shortcut_of(&k), Some(Shortcut::FocusSearch)));
        let comma = keyev(rune::Key::Command(','), false, true, true, true);
        assert!(matches!(shortcut_of(&comma), Some(Shortcut::ToggleSettings)));
        let o = keyev(rune::Key::Command('o'), true, true, false, true);
        assert!(matches!(shortcut_of(&o), Some(Shortcut::OpenExplorer)));
    }

    #[test]
    fn shortcut_rejects_wrong_mods() {
        // 无 alt 的 Ctrl+N 不是新会话（避免误占浏览器惯用键）；裸键不触发。
        let plain_n = keyev(rune::Key::Command('n'), false, true, false, true);
        assert!(shortcut_of(&plain_n).is_none());
        let text_n = keyev(rune::Key::Text("n".into()), false, false, false, false);
        assert!(shortcut_of(&text_n).is_none());
        // Ctrl+Alt+Shift+N 不触发（修饰键精确匹配防串扰）。
        let shifted = keyev(rune::Key::Command('n'), true, true, true, true);
        assert!(shortcut_of(&shifted).is_none());
        // Ctrl+Shift+O 带 alt 不触发 explorer（无此官方键）。
        let alt_o = keyev(rune::Key::Command('o'), true, true, true, true);
        assert!(shortcut_of(&alt_o).is_none());
    }

    fn state_with_history(items: &[&str]) -> State {
        let mut s = State::new();
        for it in items {
            s.history.push_back(it.to_string());
        }
        s
    }

    #[test]
    fn history_recall_requires_empty_input() {
        let mut s = state_with_history(&["first", "second"]);
        // 非空输入框：↑ 不劫持（光标导航权保留）。
        s.input.insert("draft-in-progress");
        assert!(!history_key(&mut s, true));
        assert_eq!(s.input.text, "draft-in-progress");
        assert!(s.history_nav.is_none());
    }

    #[test]
    fn history_walk_and_draft_restore() {
        let mut s = state_with_history(&["first", "second"]);
        // 空输入 ↑：进召回最新条。
        assert!(history_key(&mut s, true));
        assert_eq!(s.input.text, "second");
        assert_eq!(s.history_nav, Some(1));
        // 再 ↑：走位到旧条。
        assert!(history_key(&mut s, true));
        assert_eq!(s.input.text, "first");
        assert_eq!(s.history_nav, Some(0));
        // 顶端 ↑：停住不穿出。
        assert!(history_key(&mut s, true));
        assert_eq!(s.input.text, "first");
        // ↓ 走回新条。
        assert!(history_key(&mut s, false));
        assert_eq!(s.input.text, "second");
        // ↓ 越过最新：恢复草稿（空）退出召回。
        assert!(history_key(&mut s, false));
        assert!(s.history_nav.is_none());
        assert_eq!(s.input.text, "");
    }

    #[test]
    fn submit_pushes_history_dedup_and_caps() {
        let mut s = State::new();
        // 构造伪选中（submit 走 send 前入历史——send 无 net 端空转安全）。
        s.selected = Some("fake".into());
        s.input.insert("alpha");
        s.submit_prompt();
        s.input.insert("alpha");
        s.submit_prompt();
        s.input.insert("beta");
        s.submit_prompt();
        // 连续重复去重：alpha 只入一次。
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history.back().map(String::as_str), Some("beta"));
        // 上限滚动。
        for i in 0..120 {
            s.input.insert(&format!("p{i}"));
            s.submit_prompt();
        }
        assert!(s.history.len() <= 100);
    }
}

