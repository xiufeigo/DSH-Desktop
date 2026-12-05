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

mod browser_engine;
mod composer;
mod files_panel;
mod header;
mod i18n;
mod icons;
mod net;
mod pages;
mod right_sidebar;
mod settings_view;
mod sidebar;
mod terminal_art;
mod terminal_panel;
mod theme;
mod timeline;
mod tools;
mod trajectory;

use crate::theme::{dsw, dsw_kit, hexrgb, type_s14, type_s16, type_xs13, type_xxs12};
use net::{Cmd, CommandOutcome, NetEvent, SessionInfo};
use serde_json::json;
use dsh_session::reduce;
use dsh_session::reduce::{ApprovalInfo, RowKind, Timeline};
use rune::tok::{self, type_};
use rune::{
    App, AppSpec, Cursor, Cx, Drag, El, Phase, SwipeEdge, TextEdit, Tx, Waker, col, el,
    icon, row, spacer, text, text_input,
};
use rune_kit::{Dialog, Markdown, Menu, MenuItem, Placement};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Conn {
    Booting,
    Ready(u16),
    /// host 在但 mux 死亡，net 层自动重连中（重连后 follow 快照权威重同步）。
    Reconnecting(u16),
    Failed(String),
}

/// 一个进行中的 waterfall 审批请求（$events 流下行帧的 UI 侧投影）。
/// 交互回答需要 eventId + clientId（后者留在 net 层）；卡片展示数据全在这里。
#[derive(Debug, Clone)]
pub(crate) struct Waterfall {
    pub(crate) event_id: String,
    /// waterfall 帧的 agentId——实证等于 session id。
    pub(crate) session_id: String,
    pub(crate) call_id: Option<String>,
    /// 卡片正文：displayReason.zh → displayReason.en → reason（实证三键链）。
    pub(crate) display: String,
    /// 我们已发送的回答：Some(true)=批准 / Some(false)=拒绝；None=未答。
    pub(crate) answered: Option<bool>,
    /// 应答 RPC 失败时的原因（按钮恢复可用，卡片提示）。
    pub(crate) answer_error: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct QuestionIntent {
    pub(crate) kind: String,
    pub(crate) approve: String,
    #[allow(dead_code)]
    pub(crate) call_id: Option<String>,
}

/// user-questions waterfall 的单个问题（host dsh-user-questions questionSchema 形状）。
#[derive(Debug, Clone)]
pub(crate) struct Question {
    pub(crate) id: String,
    pub(crate) question: String,
    pub(crate) header: Option<String>,
    pub(crate) detail: Option<String>,
    /// (label, description?) 选项对；空数组 = 纯文本回答题。
    pub(crate) options: Vec<(String, Option<String>)>,
    pub(crate) multi_select: bool,
    pub(crate) intent: Option<QuestionIntent>,
}

#[derive(Debug)]
pub(crate) struct QuestionCard {
    pub(crate) event_id: String,
    /// waterfall 帧的 agentId（同审批，实证等于 session id）。
    pub(crate) session_id: String,
    pub(crate) questions: Vec<Question>,
    /// 与 questions 同索引的作答状态：已选 label 集。
    pub(crate) selections: Vec<Vec<String>>,
    /// 与 questions 同索引的自定义文本输入（"Other" 自由文本路径）。
    pub(crate) customs: Vec<TextEdit>,
    /// 用户显式点“跳过”的题目下标，允许无选无填通过校验。
    pub(crate) skipped: Vec<bool>,
    pub(crate) current_index: usize,
    pub(crate) minimized: bool,
    pub(crate) submitted: bool,
    pub(crate) answer_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UploadStatus {
    PendingLocal,
    Uploading,
    Ready(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) struct PendingUpload {
    pub(crate) local_id: u64,
    pub(crate) name: String,
    pub(crate) bytes: std::sync::Arc<[u8]>,
    pub(crate) status: UploadStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewTab {
    Conversation,
    Trajectory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatsPopover {
    Time,
    Usage,
    Context,
    MeterQuota,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelMenuPane {
    Root,
    Model,
    Effort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CmdPopupKind {
    Model,
    Permission,
}

#[derive(Clone, Debug)]
pub(crate) struct CmdPopupSelect {
    pub(crate) kind: CmdPopupKind,
    pub(crate) search: TextEdit,
    pub(crate) highlight: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceGroupBy {
    Workspace,
    WorkspaceTree,
    Flat,
}

impl WorkspaceGroupBy {
    fn parse(v: &str) -> Self {
        match v {
            "workspace-tree" => Self::WorkspaceTree,
            "flat" => Self::Flat,
            _ => Self::Workspace,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::WorkspaceTree => "workspace-tree",
            Self::Flat => "flat",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionOrderBy {
    Manual,
    Updated,
}

impl SessionOrderBy {
    fn parse(v: &str) -> Self {
        match v {
            "manual" => Self::Manual,
            _ => Self::Updated,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Updated => "updated",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchivedFilter {
    Default,
    Show,
    Only,
}

impl ArchivedFilter {
    fn parse(v: &str) -> Self {
        match v {
            "show" => Self::Show,
            "only" => Self::Only,
            _ => Self::Default,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Show => "show",
            Self::Only => "only",
        }
    }
}

pub(crate) struct State {
    pub(crate) input: TextEdit,
    pub(crate) conn: Conn,
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) selected: Option<String>,
    pub(crate) timeline: Timeline,
    global_events: u64,
    host: Option<net::SharedHost>,
    smoke: bool,
    ui_rx: mpsc::Receiver<NetEvent>,
    ui_tx: mpsc::Sender<NetEvent>,
    cmd_tx: mpsc::Sender<Cmd>,
    cmd_rx: Option<mpsc::Receiver<Cmd>>,
    /// 进行中的 waterfall（eventId 索引扫描即可，同时挂起的审批个位数）。
    pub(crate) waterfalls: Vec<Waterfall>,
    /// 进行中的 user-questions 卡片（同 waterfall 生命周期：连接死即作废）。
    pub(crate) question_cards: Vec<QuestionCard>,
    /// 已移除卡片的编辑孤儿接收槽（on_edit 必须返回 &mut TextEdit，无处可写时落这里）。
    pub(crate) orphan_edit: TextEdit,
    pub(crate) orphan_zoom_pan: rune_kit::zoom_pan::ZoomPan,
    /// smoke 自动应答：approve=true / deny=false（DSH_SHELL_SMOKE_ANSWER）。
    smoke_answer: Option<bool>,
    /// 工作指示动画节拍（poll 按 clock 推进）。
    pub(crate) tick: u64,
    /// 时间线滚动位置（on_scroll_offset 只能写 live/Cell，poll 读它驱动分页）。
    pub(crate) scroll_off: Rc<Cell<f32>>,
    /// 内容滚动上限：0 表示内容未溢出——此时不自动分页（避免无意义全量加载）。
    pub(crate) scroll_max: Rc<Cell<f32>>,
    /// 分页状态机：loading 防重入，anchor 用于 prepend 后保持视口，exhausted 防空页死循环。
    pub(crate) page_loading: bool,
    page_anchor: Option<u64>,
    page_exhausted: bool,
    /// smoke 自动翻页剩余次数（DSH_SHELL_SMOKE_PAGE=<n>）：snapshot hasMore 时自动
    /// 触发 load_older，端到端验证翻页链路；0 = 不自动。
    smoke_pages_left: u8,
    /// modelCatalog 的 UI 投影：mux 连通后到达（重连重查覆盖）。
    pub(crate) catalog: Option<net::CatalogInfo>,
    /// 模型选择下拉的开合与两级 pane（官方 root/model/effort drill 菜单）。
    pub(crate) model_open: bool,
    pub(crate) model_menu_pane: ModelMenuPane,
    /// 模型 pane 的搜索框（choices > 4 时官方显示）。
    pub(crate) model_search_edit: TextEdit,
    /// 归档会话全集（workspace/follow baseline / archive 响应同语义替换）。
    pub(crate) archived: std::collections::BTreeSet<String>,
    /// 行内二段确认的待归档会话 id（一点 ✕ armed，二点确认执行）。
    pub(crate) archive_armed: Option<String>,
    /// 展开的工具行 id 集（row.id 键控——重同步换行 id 自然失效收起，语义正确）。
    pub(crate) expanded_tools: std::collections::BTreeSet<u64>,
    /// verbose 模式下显式手动折叠的工具/思考/压缩行 id 集。
    pub(crate) collapsed_tools: std::collections::BTreeSet<u64>,
    /// messageFeedback 归属态：messageId → (rating, version)——uuid 全局唯一，
    /// 跨会话不串（无需按会话分桶）；version 是乐观并发键（改评/撤销必带）。
    pub(crate) feedback: std::collections::HashMap<String, (String, String)>,
    /// 重命名中的 workspace id（组头行内编辑态）——与会话重命名复用
    /// rename_edit 文本模型（二者互斥：同一时刻只开一个编辑态）。
    pub(crate) renaming_ws: Option<String>,
    /// 重命名中的会话 id（行内编辑态）；rename_edit 是其文本模型。
    pub(crate) renaming: Option<String>,
    pub(crate) rename_edit: TextEdit,
    /// 「+ 新会话」的工作目录输入（空 = host 默认 cwd）。
    pub(crate) new_session_cwd: TextEdit,
    /// 侧栏折叠态（Ctrl+B / Ctrl+Alt+B——官方 56px icon rail / 264..=420px 宽栏双态）。
    pub(crate) sidebar_collapsed: bool,
    /// 宽侧栏宽度（官方 264..=420px 可拖拽，默认 280px，持久化）。
    pub(crate) sidebar_width: f32,
    sidebar_drag_start_w: f32,
    sidebar_dragging: bool,
    pub(crate) last_clock: f64,
    pub(crate) search_debounce_due: Option<f64>,
    pub(crate) account_menu_open: bool,
    pub(crate) app_menu_open: bool,
    pub(crate) edit_menu_open: bool,
    pub(crate) edit_focus_return: Option<String>,
    pub(crate) about_dialog_open: bool,
    pub(crate) sidebar_more_menu_open: bool,
    /// Workspaces header 的展开式搜索（官方默认只露 magnifier，点击才展开输入条）。
    pub(crate) workspace_search_open: bool,
    /// 当前打开「…」菜单的会话行（官方 row action menu）。
    pub(crate) session_menu_open: Option<String>,
    /// 当前打开「…」菜单的 workspace 行（官方 row action menu）。
    pub(crate) workspace_menu_open: Option<String>,
    /// Workspaces header 的视图选项菜单。
    pub(crate) view_options_open: bool,
    /// 会话列表分组/排序/归档筛选（上游 dsh.workspace.view 持久化等价面）。
    pub(crate) group_by: WorkspaceGroupBy,
    pub(crate) order_by: SessionOrderBy,
    pub(crate) archived_filter: ArchivedFilter,
    /// 待确认删除的 workspace（id,title）——官方 destructive Modal 确认语义。
    pub(crate) delete_workspace: Option<(String, String)>,
    /// 删除 RPC 进行中（上游 Dialog 的 pending 文案/禁用态）。
    pub(crate) delete_workspace_pending: bool,
    /// 最近一次删除失败（保留 Dialog 并展示错误）。
    pub(crate) delete_workspace_error: Option<String>,
    /// hero 首条 prompt：session/create 受理后随 SessionCreated 补发（官方 home composer 语义）。
    pending_launch_prompt: Option<(String, Vec<(String, String, String)>, Vec<(String, String)>, String)>,
    /// composer `+` 菜单开合。
    pub(crate) plus_menu_open: bool,
    /// `/model` / `/permission` 触发的交互式 `PopupSelect` 面板。
    pub(crate) cmd_popup: Option<CmdPopupSelect>,
    /// 搜索请求在途骨架屏开关与 hasMore 标记。
    pub(crate) search_loading: bool,
    pub(crate) search_has_more: bool,
    /// 窗口文件拖拽悬浮（渲染全屏 DropOverlay）。
    pub(crate) file_drop_hover: bool,
    /// 窄屏（<1024px）下的手动展开记忆。
    pub(crate) narrow_sidebar_expanded: bool,
    /// 排队消息超过 1 条时的折叠状态。
    pub(crate) queue_collapsed: bool,
    /// 可拖拽主内容宽度（None = 自适应 0.64×col 在 680..920；Some(w) = 用户拖拽值，>=640，无 920 上限）。
    pub(crate) content_width: f32,
    pub(crate) content_width_user: Option<f32>,
    pub(crate) content_drag_start_w: f32,
    /// 手动排序顺序（持久化）。
    pub(crate) manual_session_order: Vec<String>,
    pub(crate) manual_workspace_order: Vec<String>,
    /// workspace 注册表镜像（workspace/follow 全集上行——net 层维护增量）。
    /// 侧栏分组标题/成员序的权威来源；空=host 无注册 workspace（纯 cwd 回落）。
    pub(crate) workspaces: Vec<net::WorkspaceInfo>,
    /// workspace/follow baseline 是否已到达；未到达时不能把当前会话误判成 Ungrouped。
    workspaces_ready: bool,
    /// 收起的 cwd 分组（官方 workspace 树折叠等价面——分组键是 cwd 本体）。
    pub(crate) collapsed_groups: std::collections::HashSet<String>,
    /// 用户显式展开的非当前 workspace；当前 workspace 默认展开，其余默认收起（官方树形态）。
    pub(crate) open_groups: std::collections::HashSet<String>,
    /// 归档元数据缓存：id → (title, updated_at)。
    archive_meta: std::collections::HashMap<String, (String, u64)>,
    /// pin 集合（最新 pin 在前——workspace echo/baseline 数组序即排序键）。
    pub(crate) pinned: Vec<String>,
    /// 会话搜索输入框模型；非空且已提交时 search_results 承载结果集。
    pub(crate) search_edit: TextEdit,
    /// 搜索结果 (sessionId, snippet)——Some 时 sidebar 切结果模式；
    /// query 回显做过期守卫（旧查询后到丢弃）。
    pub(crate) search_results: Option<(String, Vec<(String, String)>)>,
    /// composer 历史：已发 prompt（新→旧 push 尾，上限 100 滚动）。
    pub(crate) history: std::collections::VecDeque<String>,
    /// 召回导航位：None = 未在召回；Some(i) = history[i] 正在输入框。
    pub(crate) history_nav: Option<usize>,
    /// 召回开始时输入框的草稿（Down 越过最新条恢复——shell 语义）。
    pub(crate) history_draft: String,
    /// React 兼容层（web GUI 表面）的 token URL——boot/重生时由 net 更新；
    /// None = host 未就绪。按需加载语义：仅用户点击才开浏览器，否则零占用。
    pub(crate) web_url: Option<String>,
    /// 设置面板开关（⚙ 触发，overlay 模态）。
    pub(crate) settings_open: bool,
    /// 文件预览 overlay：(路径, 内容或错误文案, 截断标记)——交付物/文件引用点击的内联预览。
    pub(crate) preview: Option<(String, Result<String, String>, bool)>,
    /// access-mode 菜单开合——composer 权限 chip 的下拉。
    pub(crate) perm_menu_open: bool,
    /// Standard mode 菜单开合 + agent 预设目录缓存（懒拉取）：(id, name, description, isDefault)。
    pub(crate) preset_menu_open: bool,
    /// danger-full-access 风险门挂起态：Some(line) = 待确认的 /permission 命令。
    pub(crate) perm_risk_pending: Option<String>,
    pub(crate) perm_risk_ack: bool,
    pub(crate) perm_catalog: Option<net::PermissionCatalog>,
    pub(crate) staged_agent_preset: Option<String>,
    pub(crate) staged_model: Option<(String, String, Option<String>)>,
    pub(crate) agent_presets: Vec<net::AgentPresetInfo>,
    pub(crate) agent_presets_fetched: bool,
    /// 兼容层总开关（持久化 %APPDATA%/dsh-shell/settings.json）。
    pub(crate) compat_enabled: bool,
    /// 本次运行内是否开过浏览器（状态行显示用，不持久化）。
    pub(crate) compat_opened_once: bool,
    /// 当前会话的后台任务花名册（job/list 整集替换帧驱动；空=隐藏条带）。
    pub(crate) jobs: Vec<net::JobInfo>,
    /// 展开观察中的任务 id（None=全部收起——v1 单任务展开）。
    pub(crate) job_expanded: Option<String>,
    /// 任务输出累积尾部（有界滚动——8KB 截头保尾；lossy=retention 丢头标记）。
    pub(crate) job_output: String,
    pub(crate) job_output_lossy: bool,
    pub(crate) job_kill_armed: Option<(String, f64)>,
    pub(crate) cleared_job_ids: std::collections::BTreeSet<String>,
    pub(crate) jobs_settled_open: Option<bool>,
    /// @ 文件提及：活动 token 文本（含 @，用于过期判定——空串=无活动 token）。
    pub(crate) at_token: String,
    /// 候选结果（path, is_dir）——仅在 at_token 非空时有意义。
    pub(crate) at_candidates: Vec<(String, bool)>,
    pub(crate) session_ref_candidates: Vec<net::SessionRefCandidate>,
    pub(crate) trigger_highlight: usize,
    /// 按会话记忆的 tab：Conversation | Trajectory。
    pub(crate) session_tabs: std::collections::HashMap<String, ViewTab>,
    /// 轨迹视图折叠的回合键集合。
    pub(crate) collapsed_turns: std::collections::HashSet<u64>,
    /// 自动化任务页（官方 nav 目的地）：true 时主区换为 schedule 全页视图。
    pub(crate) view_schedules: bool,
    /// 插件页（官方 nav 目的地）：true 时主区换为插件全页视图。
    pub(crate) view_plugins: bool,
    /// chat 视图折叠的回合集合。
    pub(crate) collapsed_chat_turns: std::collections::HashSet<u64>,
    /// chat 视图手动展开的已完结过程抽屉。
    pub(crate) expanded_chat_turns: std::collections::HashSet<u64>,
    pub(crate) wrapped_code_blocks: std::collections::BTreeSet<(u64, usize)>,
    pub(crate) copied_feedback: Option<(String, f64)>,
    pub(crate) turn_usage_popover: Option<u64>,
    pub(crate) turn_nav_open: bool,
    /// TurnNavigator 点击尚未加载的旧轮次时记录 `(turn, seq)`，自动翻页直到可见后滚动到位。
    pub(crate) pending_scroll_turn: Option<(u64, u64)>,
    pub(crate) browser_engine: browser_engine::BrowserEngine,
    pub(crate) msg_feedback_target: Option<(String, String)>,
    pub(crate) msg_feedback_category: String,
    pub(crate) msg_feedback_edit: TextEdit,
    pub(crate) changes_summaries: std::collections::HashMap<u64, Result<net::ChangesSummary, String>>,
    pub(crate) changes_loading: std::collections::BTreeSet<u64>,
    pub(crate) changes_diffs: std::collections::HashMap<(u64, usize), Result<net::ChangesDiff, String>>,
    pub(crate) expanded_change_cards: std::collections::BTreeSet<u64>,
    pub(crate) hovered_change_diff: Option<(u64, usize)>,
    pub(crate) expanded_change_files: std::collections::BTreeSet<(u64, usize)>,
    pub(crate) expanded_deliverable_cards: std::collections::BTreeSet<u64>,
    pub(crate) open_deliverable_menu: Option<String>,
    pub(crate) header_open_app_sub_open: bool,
    pub(crate) session_menu_open_app_sub: bool,
    pub(crate) workspace_menu_open_app_sub: bool,
    pub(crate) tab_more_menu_open: bool,
    pub(crate) pin_plugins_nav: bool,
    pub(crate) pin_schedules_nav: bool,
    pub(crate) expanded_workflow_phases: std::collections::BTreeSet<(u64, String)>,
    pub(crate) traj_mode_sequence: bool,
    pub(crate) traj_zoom: f32,
    pub(crate) traj_search_edit: TextEdit,
    pub(crate) traj_selected: Option<u64>,
    pub(crate) traj_inspector_w: f32,
    pub(crate) traj_inspector_drag_start_w: f32,
    pub(crate) traj_inspector_tab: usize,
    pub(crate) traj_calls_collapsed: bool,
    pub(crate) traj_ts_unix: bool,
    /// 账号投影（侧栏底部用户卡片）——启动时 account/getProfile+getBalance 双查。
    pub(crate) account_name: String,
    pub(crate) account_contact: String,
    pub(crate) account_balance: String,
    pub(crate) account_avatar_url: String,
    pub(crate) account_avatar_img: Option<rune::Image>,
    pub(crate) account_avatar_landed: bool,
    /// 设置模态左 nav 当前节（官方五节：账号与余额/通用设置/模型/内置插件/Agent 预设）。
    pub(crate) settings_nav: String,
    /// 每组当前可见会话条数上限（默认 5，每次 +5 递增或收起重置为 5）。
    pub(crate) group_limits: std::collections::HashMap<String, usize>,
    /// 非当前会话在后台完成后的绿点未读提醒（切换选中时清除）。
    pub(crate) unread_done: std::collections::HashSet<String>,
    /// 本端发起归档后等待 ArchivedSessions 回执触发 6 秒撤销 toast。
    pub(crate) pending_archive_toast: Option<String>,
    pub(crate) pending_archive_stopped: bool,
    archive_toast: Option<(String, bool, f64)>,
    pub(crate) toast_msg: Option<(String, f64)>,
    /// 系统主题：启动时注册表检测（true=dark）。
    pub(crate) dark: bool,
    pub(crate) theme_mode: String,
    pub(crate) font_size: f32,
    pub(crate) code_font_size: f32,
    pub(crate) terminal_font_size: f32,
    pub(crate) text_font_family: String,
    pub(crate) code_font_family: String,
    pub(crate) terminal_font_family: String,
    pub(crate) locale: String,
    pub(crate) transcript_view: String,
    pub(crate) collapse_timing: String,
    pub(crate) folded_replies: String,
    pub(crate) developer_tools: bool,
    pub(crate) link_opening: String,
    pub(crate) performance_usage: String,
    pub(crate) default_permission: String,
    pub(crate) settings_ui: settings_view::SettingsUiState,
    pub(crate) shortcuts_ui: settings_view::ShortcutsUiState,
    pub(crate) dir_picker: settings_view::DirPickerUiState,
    /// 下一帧 `poll` 用系统文件夹对话框打开。`None` 表示没有待弹出的选择。
    pub(crate) pending_folder_pick: Option<settings_view::DirPickerTarget>,
    /// 系统文件夹对话框还没回来。这段时间再点加号不再开第二个。
    pub(crate) folder_pick_inflight: bool,
    pub(crate) plugins_ui: pages::PluginsUiState,
    pub(crate) schedule_ui: pages::ScheduleUiState,
    pub(crate) sign_out_dialog_open: bool,
    pub(crate) math: rune_kit::math::Client,
    /// 待发送图片附件（composer 粘贴捕获）——发送后清空。
    pub(crate) pending_images: Vec<PendingImage>,
    pub(crate) image_lightbox: Option<usize>,
    /// 待发送文件附件（选中/拖入后立即 eager 二进制上传换取 receiptId）。
    pub(crate) pending_uploads: Vec<PendingUpload>,
    pub(crate) next_upload_id: u64,
    /// 每个会话独立草稿 + 失败发送恢复缓冲。
    pub(crate) drafts: std::collections::HashMap<String, String>,
    pub(crate) last_sent_draft: Option<(String, String)>,
    pub(crate) busy_enter_mode: String,
    /// 排队项编辑态：正在行内编辑的 itemId；queue_edit 是其文本模型。
    pub(crate) queue_editing: Option<String>,
    pub(crate) queue_edit: TextEdit,
    /// 斜杠命令目录缓存：sessionId → (name, description) 列表——自动补全数据源。
    pub(crate) command_catalogs: std::collections::HashMap<String, Vec<(String, String)>>,
    /// skill 目录缓存：与命令同生命周期——合并进斜杠候选（上游 skill 触发符同为 "/"）。
    pub(crate) skill_catalogs: std::collections::HashMap<String, Vec<(String, String, bool)>>,
    /// 已请求过目录的会话（懒加载去重——输入 `/` 才触发，失败不重复打扰）。
    pub(crate) catalog_requested: std::collections::HashSet<String>,
    /// Wave 2 头部 & 底部弹出层与状态。
    pub(crate) hero_workspace_open: bool,
    pub(crate) hero_preset_open: bool,
    pub(crate) subagent_popover_open: bool,
    pub(crate) jobs_popover_open: bool,
    pub(crate) open_in_app_open: bool,
    pub(crate) header_more_open: bool,
    pub(crate) feedback_dialog_open: bool,
    pub(crate) feedback_category: String,
    pub(crate) feedback_edit: TextEdit,
    pub(crate) open_in_apps: Vec<net::OpenInAppInfo>,
    pub(crate) open_in_app_choice: String,
    pub(crate) image_cache: Option<rune::ImageCache>,
    pub(crate) right_dock: right_sidebar::RightDockManager,
    pub(crate) goal_editing: bool,
    pub(crate) goal_edit: TextEdit,
    pub(crate) goal_armed: bool,
    pub(crate) todo_collapsed: bool,
    pub(crate) stats_popover: Option<StatsPopover>,
    pub(crate) esc_stop_armed_at: Option<f64>,
    pub(crate) custom_shortcuts: std::collections::HashMap<String, String>,
    pub(crate) chat_find_open: bool,
    pub(crate) chat_find_edit: TextEdit,
    pub(crate) chat_find_last_query: String,
    pub(crate) chat_find_matches: Vec<u64>,
    pub(crate) chat_find_idx: usize,
    pub(crate) pending_scroll_row: Option<u64>,
    pub(crate) active_approval_idx: usize,
    pub(crate) attachment_pixels: std::collections::HashMap<String, (rune::Pixels, (u32, u32), usize)>,
    pub(crate) attachment_loading: std::collections::HashSet<String>,
    pub(crate) attachment_errors: std::collections::HashSet<String>,
    pub(crate) lightbox_attachment: Option<(String, String)>,
    pub(crate) window_width: f32,
    pub(crate) window_height: f32,
    pub(crate) center_width: f32,
    pub(crate) pending_scroll_right_tab: Option<String>,
    pub(crate) pending_focus_key: Option<String>,
    pub(crate) model_highlight: usize,
    pub(crate) slash_dismissed_text: Option<String>,
    pub(crate) expanded_replies: std::collections::BTreeSet<u64>,
    pub(crate) last_browser_dark: bool,
    pub(crate) last_session_click: Option<(String, std::time::Instant)>,
    pub(crate) path_apps: std::collections::HashMap<String, Vec<net::WorkspacePathApp>>,
    pub(crate) catalog_error: Option<String>,
    pub(crate) sign_out_has_running_tasks: Option<Option<bool>>,
    pub(crate) md_image_cache: std::collections::HashMap<String, rune::Image>,
    pub(crate) md_image_landed: std::collections::HashSet<String>,
    pub(crate) md_image_loading: std::collections::HashSet<String>,
    pub(crate) md_image_errors: std::collections::HashSet<String>,
    pub(crate) turn_nav_hovered: Option<usize>,
    pub(crate) turn_nav_active: Option<usize>,
    /// 刻度尺内容的平移。滚动回调只许写 Live，视图不重建时靠它跟着走。
    pub(crate) turn_nav_shift: rune::Live<[f32; 2]>,
    /// 当前刻度在尺内的偏移，相对第一格。
    pub(crate) turn_nav_thumb: rune::Live<[f32; 2]>,
    pub(crate) pending_traj_scroll: Option<u64>,
    pub(crate) traj_hover_entry: Option<u64>,
    pub(crate) traj_brush: Option<(f32, f32)>,
    pub(crate) traj_brush_anchor: Option<f32>,
    pub(crate) traj_timeline_w: f32,
    pub(crate) meter_quota: Option<net::MeterQuotaDto>,
    pub(crate) meter_quota_last_key: String,
    /// 远程主机会话。Android 从 Idle 开始，桌面在本地认证成功后进入 Ready。
    pub(crate) session: net::Session,
    pub(crate) link_edit: TextEdit,
    pub(crate) saved_link: Option<dsh_wire::Link>,
    pub(crate) phone_left_open: bool,
    pub(crate) phone_right_open: bool,
    /// 手指还按着时的抽屉。松手后清空，开合落在上面两个布尔上。
    pub(crate) phone_drag: Option<PhoneDrag>,
    pub(crate) phone_left_settle: bool,
    pub(crate) phone_right_settle: bool,
    pub(crate) phone_settle_until: f64,
    /// 短滑打开右侧栏失败后，弹回结束再把 dock 收起。已经打开的关闭不收。
    pub(crate) phone_right_collapse_on_settle: bool,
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

/// 官方 WorkspaceBrowser effect：当前会话所在组在没有任何显式展开记录时
/// 自动写入 expanded=true；因此稍后切走该组仍保持展开。用户显式收起/展开
/// 永远优先，空字符串是上游 Ungrouped 账号键。
fn expand_current_group_once(s: &mut State) {
    if !s.workspaces_ready {
        return;
    }
    let Some(session_id) = s.selected.clone() else { return };
    let parent_id = s.sessions.iter().find(|x| x.id == session_id).map(|x| x.parent_id.clone()).unwrap_or_default();
    let key = s.workspaces.iter().find_map(|w| {
        if w.session_ids.iter().any(|id| id == &session_id) || (!parent_id.is_empty() && w.session_ids.iter().any(|id| id == &parent_id)) {
            Some(w.id.clone())
        } else {
            None
        }
    }).unwrap_or_default();
    if !s.open_groups.contains(&key) && !s.collapsed_groups.contains(&key) {
        s.open_groups.insert(key);
        save_settings(s);
    }
}

impl State {
    fn new() -> State {
        let settings = load_settings();
        let (ui_tx, ui_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let mut st = State {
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
            orphan_zoom_pan: rune_kit::zoom_pan::ZoomPan::new(),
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
            model_menu_pane: ModelMenuPane::Root,
            model_search_edit: TextEdit::default(),
            archived: std::collections::BTreeSet::new(),
            archive_armed: None,
            expanded_tools: std::collections::BTreeSet::new(),
            collapsed_tools: std::collections::BTreeSet::new(),
            feedback: std::collections::HashMap::new(),
            renaming: None,
            renaming_ws: None,
            rename_edit: TextEdit::default(),
            new_session_cwd: TextEdit::default(),
            sidebar_collapsed: false,
            sidebar_width: settings.sidebar_width,
            sidebar_drag_start_w: settings.sidebar_width,
            sidebar_dragging: false,
            last_clock: 0.0,
            search_debounce_due: None,
            account_menu_open: false,
            app_menu_open: false,
            edit_menu_open: false,
            edit_focus_return: None,
            about_dialog_open: false,
            sidebar_more_menu_open: false,
            workspace_search_open: false,
            session_menu_open: None,
            workspace_menu_open: None,
            view_options_open: false,
            group_by: settings.group_by,
            order_by: settings.order_by,
            archived_filter: settings.archived_filter,
            delete_workspace: None,
            delete_workspace_pending: false,
            delete_workspace_error: None,
            pending_launch_prompt: None,
            plus_menu_open: false,
            cmd_popup: None,
            search_loading: false,
            search_has_more: false,
            file_drop_hover: false,
            narrow_sidebar_expanded: false,
            queue_collapsed: false,
            content_width: settings.content_width,
            content_width_user: settings.content_width_user,
            content_drag_start_w: settings.content_width,
            manual_session_order: settings.manual_session_order.clone(),
            manual_workspace_order: settings.manual_workspace_order.clone(),
            collapsed_groups: settings.collapsed_groups.clone(),
            open_groups: settings.open_groups.clone(),
            workspaces: Vec::new(),
            workspaces_ready: false,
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
            perm_risk_pending: None,
            perm_risk_ack: false,
            perm_catalog: None,
            staged_agent_preset: None,
            staged_model: None,
            agent_presets: Vec::new(),
            agent_presets_fetched: false,
            compat_enabled: settings.compat_enabled,
            compat_opened_once: false,
            jobs: Vec::new(),
            job_expanded: None,
            job_output: String::new(),
            job_output_lossy: false,
            job_kill_armed: None,
            cleared_job_ids: std::collections::BTreeSet::new(),
            jobs_settled_open: None,
            at_token: String::new(),
            at_candidates: Vec::new(),
            session_ref_candidates: Vec::new(),
            trigger_highlight: 0,
            session_tabs: std::collections::HashMap::new(),
            collapsed_turns: std::collections::HashSet::new(),
            view_schedules: false,
            view_plugins: false,
            collapsed_chat_turns: std::collections::HashSet::new(),
            expanded_chat_turns: std::collections::HashSet::new(),
            wrapped_code_blocks: std::collections::BTreeSet::new(),
            copied_feedback: None,
            turn_usage_popover: None,
            turn_nav_open: false,
            pending_scroll_turn: None,
            browser_engine: browser_engine::BrowserEngine::new(),
            msg_feedback_target: None,
            msg_feedback_category: String::new(),
            msg_feedback_edit: TextEdit::default(),
            changes_summaries: std::collections::HashMap::new(),
            changes_loading: std::collections::BTreeSet::new(),
            changes_diffs: std::collections::HashMap::new(),
            expanded_change_cards: std::collections::BTreeSet::new(),
            hovered_change_diff: None,
            expanded_change_files: std::collections::BTreeSet::new(),
            expanded_deliverable_cards: std::collections::BTreeSet::new(),
            open_deliverable_menu: None,
            header_open_app_sub_open: false,
            session_menu_open_app_sub: false,
            workspace_menu_open_app_sub: false,
            tab_more_menu_open: false,
            pin_plugins_nav: settings.pin_plugins_nav,
            pin_schedules_nav: settings.pin_schedules_nav,
            expanded_workflow_phases: std::collections::BTreeSet::new(),
            traj_mode_sequence: false,
            traj_zoom: 1.0,
            traj_search_edit: TextEdit::default(),
            traj_selected: None,
            traj_inspector_w: 380.0,
            traj_inspector_drag_start_w: 380.0,
            traj_inspector_tab: 0,
            traj_calls_collapsed: false,
            traj_ts_unix: false,
            account_name: String::new(),
            account_contact: String::new(),
            account_balance: String::new(),
            account_avatar_url: String::new(),
            account_avatar_img: None,
            account_avatar_landed: false,
            settings_nav: "通用设置".to_string(),
            group_limits: std::collections::HashMap::new(),
            unread_done: std::collections::HashSet::new(),
            pending_archive_toast: None,
            pending_archive_stopped: false,
            archive_toast: None,
            toast_msg: None,
            dark: cli_theme_override().unwrap_or_else(|| {
                settings_view::resolve_dark_mode(&settings.theme_mode, detect_system_dark())
            }),
            theme_mode: settings.theme_mode.clone(),
            font_size: settings.font_size,
            code_font_size: settings.code_font_size,
            terminal_font_size: settings.terminal_font_size,
            text_font_family: settings.text_font_family.clone(),
            code_font_family: settings.code_font_family.clone(),
            terminal_font_family: settings.terminal_font_family.clone(),
            locale: settings.locale.clone(),
            transcript_view: settings.transcript_view.clone(),
            collapse_timing: settings.collapse_timing.clone(),
            folded_replies: settings.folded_replies.clone(),
            developer_tools: settings.developer_tools,
            link_opening: settings.link_opening.clone(),
            performance_usage: settings.performance_usage.clone(),
            default_permission: settings.default_permission.clone(),
            settings_ui: settings_view::SettingsUiState::new(),
            shortcuts_ui: settings_view::ShortcutsUiState::default(),
            dir_picker: settings_view::DirPickerUiState::default(),
            pending_folder_pick: None,
            folder_pick_inflight: false,
            plugins_ui: pages::PluginsUiState::default(),
            schedule_ui: pages::ScheduleUiState::default(),
            sign_out_dialog_open: false,
            math: rune_kit::math::Client::default(),
            pending_images: Vec::new(),
            image_lightbox: None,
            pending_uploads: Vec::new(),
            next_upload_id: 1,
            drafts: std::collections::HashMap::new(),
            last_sent_draft: None,
            busy_enter_mode: settings.busy_enter_mode,
            queue_editing: None,
            queue_edit: TextEdit::default(),
            command_catalogs: std::collections::HashMap::new(),
            skill_catalogs: std::collections::HashMap::new(),
            catalog_requested: std::collections::HashSet::new(),
            hero_workspace_open: false,
            hero_preset_open: false,
            subagent_popover_open: false,
            jobs_popover_open: false,
            open_in_app_open: false,
            header_more_open: false,
            feedback_dialog_open: false,
            feedback_category: "task-result".to_string(),
            feedback_edit: TextEdit::default(),
            open_in_apps: Vec::new(),
            open_in_app_choice: settings.open_in_app_choice,
            image_cache: None,
            right_dock: right_sidebar::RightDockManager::new(settings.right_sidebar_width, settings.right_sidebar_width_user),
            goal_editing: false,
            goal_edit: TextEdit::default(),
            goal_armed: false,
            todo_collapsed: false,
            stats_popover: None,
            esc_stop_armed_at: None,
            custom_shortcuts: settings.custom_shortcuts,
            chat_find_open: false,
            chat_find_edit: TextEdit::default(),
            chat_find_last_query: String::new(),
            chat_find_matches: Vec::new(),
            chat_find_idx: 0,
            pending_scroll_row: None,
            active_approval_idx: 0,
            attachment_pixels: std::collections::HashMap::new(),
            attachment_loading: std::collections::HashSet::new(),
            attachment_errors: std::collections::HashSet::new(),
            lightbox_attachment: None,
            window_width: 0.0,
            window_height: 0.0,
            center_width: 0.0,
            pending_scroll_right_tab: None,
            pending_focus_key: None,
            model_highlight: 0,
            slash_dismissed_text: None,
            expanded_replies: std::collections::BTreeSet::new(),
            last_browser_dark: cli_theme_override().unwrap_or_else(|| {
                settings_view::resolve_dark_mode(&settings.theme_mode, detect_system_dark())
            }),
            last_session_click: None,
            path_apps: std::collections::HashMap::new(),
            catalog_error: None,
            sign_out_has_running_tasks: None,
            md_image_cache: std::collections::HashMap::new(),
            md_image_landed: std::collections::HashSet::new(),
            md_image_loading: std::collections::HashSet::new(),
            md_image_errors: std::collections::HashSet::new(),
            turn_nav_hovered: None,
            turn_nav_active: None,
            turn_nav_shift: rune::Live::new([0.0, 0.0]),
            turn_nav_thumb: rune::Live::new([0.0, 0.0]),
            pending_traj_scroll: None,
            traj_hover_entry: None,
            traj_brush: None,
            traj_brush_anchor: None,
            traj_timeline_w: 0.0,
            meter_quota: None,
            meter_quota_last_key: String::new(),
            session: net::Session::Idle,
            link_edit: TextEdit::new(""),
            saved_link: None,
            phone_left_open: false,
            phone_right_open: false,
            phone_drag: None,
            phone_left_settle: false,
            phone_right_settle: false,
            phone_settle_until: 0.0,
            phone_right_collapse_on_settle: false,
        };
        if startup_cache_allowed() {
            load_startup_cache(&mut st);
        }
        st
    }

    pub(crate) fn is_sidebar_collapsed(&self) -> bool {
        self.sidebar_collapsed
            || (self.window_width > 0.0 && self.window_width < 1024.0 && !self.narrow_sidebar_expanded)
    }

    pub(crate) fn uses_phone_drawers(&self) -> bool {
        phone_drawers(self.window_width)
    }

    /// 手机顶栏不再放侧栏按钮。这个开关和标题行右侧的按钮成对。
    pub(crate) fn toggle_phone_left(&mut self) -> bool {
        self.phone_drag = None;
        self.phone_left_open = !self.phone_left_open;
        if self.phone_left_open {
            self.phone_right_open = false;
            self.phone_right_settle = false;
            self.phone_left_settle = false;
            self.sidebar_collapsed = false;
            self.narrow_sidebar_expanded = true;
            false
        } else {
            self.narrow_sidebar_expanded = false;
            self.phone_left_settle = true;
            self.phone_settle_until = 0.0;
            true
        }
    }

    /// 手机上点了会换主页面的侧栏项。侧栏是盖层，不收起的话用户看不到新页面。
    pub(crate) fn dismiss_phone_drawer(&mut self) {
        if self.phone_drag.as_ref().is_some_and(|drag| drag.kind.is_left()) {
            self.phone_drag = None;
        }
        self.phone_left_open = false;
        self.phone_left_settle = false;
        self.narrow_sidebar_expanded = false;
    }

    pub(crate) fn center_column_width(&self) -> f32 {
        if self.center_width > 1.0 {
            return self.center_width;
        }
        if self.window_width > 1.0 {
            let cols = column_layout(self.window_width, self.is_sidebar_collapsed(), self.right_sidebar_expanded());
            let left = if cols.show_sidebar { self.sidebar_width } else { 0.0 };
            let right = if cols.show_right && !self.right_sidebar_fullscreen() {
                self.effective_right_width()
            } else {
                0.0
            };
            (self.window_width - left - right).max(320.0)
        } else {
            1168.0
        }
    }

    pub(crate) fn effective_content_width(&self) -> f32 {
        compute_effective_content_width(self.center_column_width(), self.content_width_user)
    }

    pub(crate) fn effective_composer_width(&self) -> f32 {
        self.effective_content_width() + 32.0
    }

    pub(crate) fn max_right_sidebar_width(&self, split_active: bool) -> f32 {
        let min_w = if split_active {
            right_sidebar::SPLIT_MIN_SIDEBAR_W
        } else {
            right_sidebar::RIGHT_MIN_W
        };
        let cols = column_layout(self.window_width, self.is_sidebar_collapsed(), self.right_sidebar_expanded());
        let left_w = if cols.show_sidebar { self.sidebar_width } else { 0.0 };
        compute_max_right_sidebar_width(self.window_width, left_w, min_w)
    }

    pub(crate) fn effective_right_width(&self) -> f32 {
        let split_active = self
            .selected
            .as_deref()
            .and_then(|sid| self.right_dock.get(sid))
            .is_some_and(|st| st.panes.len() >= 2);
        let min_w = if split_active {
            right_sidebar::SPLIT_MIN_SIDEBAR_W
        } else {
            right_sidebar::RIGHT_MIN_W
        };
        let max_w = self.max_right_sidebar_width(split_active);
        let raw = if let Some(w) = self.right_dock.width_user {
            w
        } else if (self.right_dock.width - 460.0).abs() > 0.5
            && self.right_dock.width >= right_sidebar::RIGHT_MIN_W
        {
            self.right_dock.width
        } else if self.window_width > 1.0 {
            self.window_width * right_sidebar::RIGHT_DEFAULT_RATIO
        } else {
            460.0
        };
        raw.clamp(min_w, max_w)
    }

    pub(crate) fn is_hero_mode(&self) -> bool {
        if self.view_schedules || self.view_plugins {
            return false;
        }
        if self.selected.is_none() {
            return true;
        }
        if !self.timeline.rows.is_empty() || self.timeline.working.is_some() {
            return false;
        }
        !self.sessions.iter().any(|x| Some(&x.id) == self.selected.as_ref() && (!x.blank || x.running))
    }

    pub(crate) fn current_cwd(&self) -> String {
        self.selected
            .as_deref()
            .and_then(|sid| self.sessions.iter().find(|x| x.id == sid))
            .map(|x| x.cwd.clone())
            .unwrap_or_default()
    }

    pub(crate) fn current_session_running(&self) -> bool {
        let s_running = self
            .selected
            .as_deref()
            .and_then(|sid| self.sessions.iter().find(|x| x.id == sid))
            .is_some_and(|x| x.running);
        s_running || self.timeline.working.is_some()
    }

    pub(crate) fn row_expand_key(r: &dsh_session::reduce::Row) -> u64 {
        fn fnv1a_bytes(parts: &[&[u8]]) -> u64 {
            let mut h: u64 = 0xcbf29ce484222325;
            for p in parts {
                for &b in *p {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h ^= 0xff;
                h = h.wrapping_mul(0x100000001b3);
            }
            h | 0x8000_0000_0000_0000
        }
        if let Some(ti) = &r.tool
            && !ti.call_id.is_empty()
        {
            return fnv1a_bytes(&[b"tool", ti.call_id.as_bytes()]);
        }
        if r.kind == RowKind::Reasoning
            && let (Some(turn), Some(step)) = (r.turn, r.step)
        {
            return fnv1a_bytes(&[b"reas", &turn.to_le_bytes(), &step.to_le_bytes()]);
        }
        if r.kind == RowKind::Compaction
            && let Some(seq) = r.seq
        {
            return fnv1a_bytes(&[b"comp", &seq.to_le_bytes()]);
        }
        if r.kind == RowKind::Trigger
            && let Some(seq) = r.seq
        {
            return fnv1a_bytes(&[b"trig", &seq.to_le_bytes()]);
        }
        r.id
    }

    pub(crate) fn is_tool_expanded(&self, key: u64) -> bool {
        if self.transcript_view == "verbose" {
            !self.collapsed_tools.contains(&key)
        } else {
            self.expanded_tools.contains(&key)
        }
    }

    pub(crate) fn toggle_tool_expanded(&mut self, key: u64) {
        if self.transcript_view == "verbose" {
            if !self.collapsed_tools.remove(&key) {
                self.collapsed_tools.insert(key);
            }
        } else if !self.expanded_tools.remove(&key) {
            self.expanded_tools.insert(key);
        }
    }

    pub(crate) fn view_tab(&self) -> ViewTab {
        self.selected
            .as_deref()
            .and_then(|sid| self.session_tabs.get(sid).copied())
            .unwrap_or(ViewTab::Conversation)
    }

    pub(crate) fn set_view_tab(&mut self, tab: ViewTab) {
        if let Some(sid) = self.selected.clone() {
            self.session_tabs.insert(sid, tab);
        }
    }

    pub(crate) fn send(&self, cmd: Cmd) {
        let _ = self.cmd_tx.send(cmd);
        crate::net::wake_net();
    }

    /// messageFeedback toggle：未评→put；已评同档→delete；已评异档→put 带版本改评。
    /// 乐观并发键来自 feedback 表的 version（put 成功回写、list 恢复）。
    pub(crate) fn toggle_feedback(&mut self, message_id: String, rating: &str) {
        if message_id.trim().is_empty() {
            return;
        }
        let sid = match self.selected.clone() {
            Some(s) => s,
            None => return,
        };
        match self.feedback.get(&message_id) {
            Some((cur, ver)) if cur == rating => {
                self.send(Cmd::FeedbackDelete { session_id: sid, message_id, version: ver.clone() });
            }
            Some((_, ver)) => {
                self.send(Cmd::FeedbackPut {
                    session_id: sid,
                    message_id,
                    rating: rating.to_string(),
                    version: Some(ver.clone()),
                    category: None,
                    note: None,
                });
            }
            None => {
                self.send(Cmd::FeedbackPut {
                    session_id: sid,
                    message_id,
                    rating: rating.to_string(),
                    version: None,
                    category: None,
                    note: None,
                });
            }
        }
    }

    pub(crate) fn inspect_call_in_trajectory(&mut self, call_id: &str) {
        self.set_view_tab(ViewTab::Trajectory);
        self.traj_search_edit = TextEdit::default();
        self.traj_inspector_tab = 0;
        self.traj_brush = None;
        if let Some(entry) = self
            .timeline
            .trajectory
            .iter()
            .find(|t| t.call_id.as_deref() == Some(call_id))
        {
            let eid = entry.id;
            if let Some(tk) = entry.turn {
                self.collapsed_turns.remove(&tk);
            }
            self.traj_selected = Some(eid);
            self.pending_traj_scroll = Some(eid);
        }
    }

    pub(crate) fn focus_chat_find_match(&mut self, idx: usize) {
        let Some(&rid) = self.chat_find_matches.get(idx) else {
            return;
        };
        self.chat_find_idx = idx;
        self.pending_scroll_row = Some(rid);
        self.expanded_tools.insert(rid);
        self.collapsed_tools.remove(&rid);
        if let Some(r) = self.timeline.rows.iter().find(|r| r.id == rid) {
            let ek = Self::row_expand_key(r);
            self.expanded_tools.insert(ek);
            self.collapsed_tools.remove(&ek);
        }
        // 同步展开包含该匹配行的已折叠回合过程抽屉（保证 scroll_into_view 目标可见）。
        let mut active_turn_key: Option<u64> = None;
        for r in &self.timeline.rows {
            let starts_turn = matches!(r.kind, RowKind::User | RowKind::Trigger | RowKind::Compaction)
                && active_turn_key.is_none();
            if matches!(r.kind, RowKind::User | RowKind::Trigger) {
                active_turn_key = Some(r.turn.unwrap_or(r.id));
            } else if starts_turn {
                active_turn_key = Some(r.id);
            }
            if r.id == rid {
                if let Some(tk) = active_turn_key {
                    self.expanded_chat_turns.insert(tk);
                    self.collapsed_chat_turns.remove(&tk);
                }
                break;
            }
            if matches!(r.kind, RowKind::Boundary) {
                active_turn_key = None;
            }
        }
    }

    pub(crate) fn select_session(&mut self, id: String) {
        // 手机侧栏是盖在页面上的。选中会话就是要看这个会话，先把侧栏收掉。
        self.dismiss_phone_drawer();
        // 选中即退出 schedule/插件全页（页面是 nav 上下文，选会话=回会话语义）。
        self.view_schedules = false;
        self.view_plugins = false;
        self.unread_done.remove(&id);
        close_all_popovers(self);
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        // Per-session 草稿保存与恢复
        if let Some(prev) = self.selected.clone() {
            if self.input.text.is_empty() {
                self.drafts.remove(&prev);
            } else {
                self.drafts.insert(prev, self.input.text.clone());
            }
        }
        let restored = self.drafts.get(&id).cloned().unwrap_or_default();
        let mut next_input = TextEdit::default();
        if !restored.is_empty() {
            next_input.insert(&restored);
        }
        let was_none = self.selected.is_none();
        self.input = next_input;
        self.at_token.clear();
        self.at_candidates.clear();
        self.session_ref_candidates.clear();
        if was_none {
            let mut to_upload = Vec::new();
            for u in &mut self.pending_uploads {
                if matches!(u.status, UploadStatus::PendingLocal) {
                    u.status = UploadStatus::Uploading;
                    to_upload.push((u.local_id, u.name.clone(), u.bytes.to_vec()));
                }
            }
            for (local_id, name, bytes) in to_upload {
                self.send(Cmd::UploadFileBinary {
                    session_id: id.clone(),
                    local_id,
                    name,
                    bytes,
                });
            }
        } else {
            self.pending_images.clear();
            self.pending_uploads.clear();
        }
        self.job_kill_armed = None;
        self.cleared_job_ids.clear();
        self.jobs_settled_open = None;
        self.job_expanded = None;
        self.goal_editing = false;
        self.goal_armed = false;
        self.expanded_chat_turns.clear();
        self.collapsed_chat_turns.clear();
        self.expanded_tools.clear();
        self.collapsed_tools.clear();
        self.collapsed_turns.clear();
        self.wrapped_code_blocks.clear();
        self.turn_usage_popover = None;
        self.turn_nav_open = false;
        self.pending_scroll_turn = None;
        self.pending_scroll_row = None;
        self.pending_scroll_right_tab = None;
        self.pending_focus_key = None;
        self.queue_collapsed = false;
        self.model_highlight = 0;
        self.slash_dismissed_text = None;
        self.expanded_replies.clear();
        self.chat_find_open = false;
        self.chat_find_edit = TextEdit::default();
        self.chat_find_last_query.clear();
        self.chat_find_matches.clear();
        self.chat_find_idx = 0;
        self.active_approval_idx = 0;
        self.lightbox_attachment = None;
        self.msg_feedback_target = None;
        self.changes_summaries.clear();
        self.changes_loading.clear();
        self.changes_diffs.clear();
        self.expanded_change_cards.clear();
        self.hovered_change_diff = None;
        self.expanded_change_files.clear();
        self.expanded_deliverable_cards.clear();
        self.open_deliverable_menu = None;
        self.expanded_workflow_phases.clear();
        self.traj_selected = None;
        self.traj_search_edit = TextEdit::default();
        self.pending_traj_scroll = None;
        self.traj_hover_entry = None;
        self.traj_brush = None;
        self.traj_brush_anchor = None;
        self.turn_nav_hovered = None;
        self.turn_nav_active = None;
        self.md_image_cache.clear();
        self.md_image_landed.clear();
        self.md_image_loading.clear();
        self.md_image_errors.clear();

        self.selected = Some(id.clone());
        self.staged_agent_preset = None;
        self.staged_model = None;
        expand_current_group_once(self);
        self.jobs.clear();
        self.timeline.clear();
        self.page_loading = false;
        self.page_anchor = None;
        self.page_exhausted = false;
        self.send(Cmd::FeedbackList { session_id: id.clone() });
        self.send(Cmd::GoalAction { session_id: id.clone(), kind: net::GoalActionKind::Get });
        // subagent 子会话寻址：仅 origin == "subagent" 才走 kind:"subagent"；
        // fork 分支虽带 parent_id 但 origin 为空，仍按顶层 session follow。
        let parent_id = self.sessions.iter().find(|x| x.id == id).and_then(|x| {
            if x.is_subagent() && !x.parent_id.is_empty() {
                Some(x.parent_id.clone())
            } else {
                None
            }
        });
        self.esc_stop_armed_at = None;
        self.send(Cmd::Follow { id: id.clone(), parent_id });
        self.rebind_session_streams(&id);
    }

    pub(crate) fn rebind_session_streams(&self, sid: &str) {
        if let Some(tree) = self.right_dock.files_by_session.get(sid)
            && tree.auto_refresh
        {
            for dir in &tree.watching {
                self.send(Cmd::WorkspaceFilesWatch {
                    session_id: sid.to_string(),
                    path: dir.clone(),
                });
            }
        }
        if let Some(dock) = self.right_dock.sessions.get(sid) {
            for pane in &dock.panes {
                for tab in &pane.tabs {
                    match &tab.panel {
                        right_sidebar::DockPanelKind::DocumentPreview(doc)
                            if !doc.path.is_empty() =>
                        {
                            self.send(Cmd::WorkspaceFilesWatch {
                                session_id: sid.to_string(),
                                path: doc.path.clone(),
                            });
                        }
                        right_sidebar::DockPanelKind::Terminal(term)
                            if matches!(term.state.as_str(), "running" | "creating")
                                && !term.id.is_empty() =>
                        {
                            self.send(Cmd::TerminalAttach {
                                session_id: sid.to_string(),
                                id: term.id.clone(),
                            });
                        }
                        right_sidebar::DockPanelKind::Subagent(sub)
                            if !sub.child_id.is_empty() =>
                        {
                            self.send(Cmd::FetchSubagentSnapshot {
                                session_id: sub.child_id.clone(),
                                parent_id: sid.to_string(),
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    pub(crate) fn refresh_meter_quota(&mut self, force: bool) {
        let Some(spec) = self
            .timeline
            .model_spec
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.catalog
                    .as_ref()
                    .and_then(|c| c.default_spec.as_deref())
                    .filter(|s| !s.is_empty())
            })
        else {
            return;
        };
        let Some((provider, model)) = spec.split_once('/') else {
            return;
        };
        if provider.is_empty() || model.is_empty() {
            return;
        }
        let key = format!("{provider}/{model}");
        if !force && key == self.meter_quota_last_key {
            return;
        }
        self.meter_quota_last_key = key;
        self.send(Cmd::FetchMeterQuota {
            provider: provider.to_string(),
            model: model.to_string(),
            force,
        });
    }

    pub(crate) fn select_session_with_parent(&mut self, id: &str, parent_id: Option<String>) {
        let origin = if parent_id.as_deref().is_some_and(|p| !p.is_empty()) {
            "subagent".to_string()
        } else {
            String::new()
        };
        if !self.sessions.iter().any(|x| x.id == id) {
            self.sessions.push(SessionInfo {
                id: id.to_string(),
                title: String::new(),
                running: false,
                blank: false,
                cwd: String::new(),
                updated_at: 0,
                parent_id: parent_id.unwrap_or_default(),
                origin,
            });
        }
        self.select_session(id.to_string());
    }

    pub(crate) fn open_sign_out_dialog(&mut self) {
        self.sign_out_dialog_open = true;
        self.sign_out_has_running_tasks = None;
        self.send(Cmd::CheckRunningAccountTasks);
    }

    fn norm_cwd_key(p: &str) -> String {
        p.trim()
            .trim_end_matches(['/', '\\'])
            .replace('\\', "/")
            .to_ascii_lowercase()
    }

    pub(crate) fn create_or_reuse_blank_session(&mut self, cwd: String) {
        self.dismiss_phone_drawer();
        let fallback_cwd = self.current_cwd();
        let target = if cwd.trim().is_empty() {
            fallback_cwd.as_str()
        } else {
            cwd.trim()
        };
        let target_norm = Self::norm_cwd_key(target);
        if let Some(blank_id) = self
            .sessions
            .iter()
            .filter(|x| !self.archived.contains(&x.id) && !x.is_subagent())
            .take(5)
            .find(|x| x.blank && Self::norm_cwd_key(&x.cwd) == target_norm)
            .map(|x| x.id.clone())
        {
            self.select_session(blank_id);
            return;
        }
        self.send(Cmd::CreateSession { cwd });
    }

    pub(crate) fn create_or_reuse_blank_in_workspace(&mut self, workspace_id: &str) {
        self.dismiss_phone_drawer();
        if let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id)
            && let Some(blank_id) = ws.session_ids.iter().take(5).find(|sid| {
                !self.archived.contains(*sid)
                    && self.sessions.iter().any(|x| &x.id == *sid && x.blank)
            })
        {
            self.select_session(blank_id.clone());
            return;
        }
        self.send(Cmd::CreateSessionInWorkspace {
            workspace_id: workspace_id.to_string(),
        });
    }

    pub(crate) fn open_md_image(&mut self, src: &str, _alt: &str) {
        let trimmed = src.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if self.link_opening == "sidebar" {
                self.open_browser_tab(Some(trimmed.to_string()));
            } else {
                open_in_browser(trimmed);
            }
        } else if !lower.starts_with("data:") && !trimmed.is_empty() {
            self.open_file_in_right_sidebar(trimmed);
        }
    }

    pub(crate) fn submit_prompt(&mut self) {
        let mode = if self.current_session_running() && self.busy_enter_mode == "steer" {
            "steer"
        } else {
            "queue"
        };
        self.submit_prompt_with_mode(mode);
    }

    pub(crate) fn submit_complementary(&mut self) {
        let running = self.current_session_running();
        let empty = self.input.text.trim().is_empty()
            && self.pending_images.is_empty()
            && self.pending_uploads.is_empty();
        if running && empty {
            if let Some(sid) = self.selected.clone() {
                let ids: Vec<String> = self
                    .timeline
                    .inbox_next_step
                    .iter()
                    .chain(self.timeline.inbox_next_turn.iter())
                    .map(|(id, _)| id.clone())
                    .collect();
                for item_id in ids {
                    self.send(Cmd::SteerQueued {
                        session_id: sid.clone(),
                        item_id,
                    });
                }
            }
            return;
        }
        let mode = if running {
            if self.busy_enter_mode == "steer" { "queue" } else { "steer" }
        } else {
            "queue"
        };
        self.submit_prompt_with_mode(mode);
    }

    fn submit_prompt_with_mode(&mut self, mode: &str) {
        if self.timeline.subagent_mode.as_deref() == Some("continuable")
            && self
                .selected
                .as_deref()
                .and_then(|id| self.sessions.iter().find(|x| x.id == id))
                .is_some_and(|x| {
                    x.is_subagent()
                        && !x.parent_id.is_empty()
                        && !self.sessions.iter().any(|p| p.id == x.parent_id)
                })
        {
            show_toast(
                self,
                i18n::tr(
                    &self.locale,
                    "父会话已离线，无法继续发送",
                    "Parent session is offline; cannot send more messages",
                ),
            );
            return;
        }
        let text = self.input.text.trim().to_string();
        if text.is_empty() && self.pending_images.is_empty() && self.pending_uploads.is_empty() {
            return;
        }
        let has_attachments = !self.pending_images.is_empty() || !self.pending_uploads.is_empty();
        if let Some((canonical, rest_args)) = normalize_slash_command(&text)
            && self.is_known_slash_command(&canonical, self.selected.as_deref())
        {
            if has_attachments {
                let msg = if i18n::is_en(&self.locale) {
                    format!("/{canonical} does not accept attachments; remove them first")
                } else {
                    format!("/{canonical} 不接受附件，请先移除附件")
                };
                show_toast(self, msg);
                return;
            }
            if self.selected.is_none()
                && self.new_session_cwd.text.trim().is_empty()
                && self.workspaces.is_empty()
            {
                show_toast(self, i18n::tr(&self.locale, "请先选择工作区", "Choose a workspace to start"));
                self.open_dir_picker(settings_view::DirPickerTarget::SetNewSessionCwd);
                return;
            }
            if canonical == "model" {
                self.input.clear();
                self.slash_dismissed_text = None;
                self.cmd_popup = Some(CmdPopupSelect {
                    kind: CmdPopupKind::Model,
                    search: TextEdit::default(),
                    highlight: 0,
                });
                self.pending_focus_key = Some("cmd-popup-search".into());
                return;
            }
            if canonical == "permission" {
                if rest_args.is_empty() {
                    self.input.clear();
                    self.slash_dismissed_text = None;
                    self.cmd_popup = Some(CmdPopupSelect {
                        kind: CmdPopupKind::Permission,
                        search: TextEdit::default(),
                        highlight: 0,
                    });
                    self.pending_focus_key = Some("cmd-popup-search".into());
                    return;
                }
                if rest_args == "danger-full-access" || rest_args == "auto" {
                    self.input.clear();
                    self.slash_dismissed_text = None;
                    self.perm_risk_ack = false;
                    self.perm_risk_pending = Some(if self.selected.is_none() {
                        if rest_args == "auto" {
                            "__default_auto__".into()
                        } else {
                            "__default__".into()
                        }
                    } else {
                        format!("/permission {rest_args}")
                    });
                    return;
                }
            }
            if canonical == "feedback" && rest_args.is_empty() {
                if self.selected.is_none() {
                    show_toast(
                        self,
                        i18n::tr(&self.locale, "请先打开一个会话再提交反馈", "Open a chat session first to submit feedback"),
                    );
                } else {
                    self.input.clear();
                    self.slash_dismissed_text = None;
                    self.feedback_dialog_open = true;
                }
                return;
            }
            let cmd_line = if rest_args.is_empty() {
                format!("/{canonical}")
            } else {
                format!("/{canonical} {rest_args}")
            };
            if let Some(session_id) = self.selected.clone() {
                self.input.clear();
                self.drafts.remove(&session_id);
                self.at_token.clear();
                self.at_candidates.clear();
                self.session_ref_candidates.clear();
                self.send(Cmd::RunCommand { session_id, line: cmd_line });
                return;
            }
            self.input.clear();
            self.pending_launch_prompt = Some((cmd_line, Vec::new(), Vec::new(), mode.to_string()));
            let cwd = self.new_session_cwd.text.trim().to_string();
            self.send(Cmd::CreateSession { cwd });
            return;
        }
        if self.pending_uploads.iter().any(|u| matches!(u.status, UploadStatus::Uploading)) {
            show_toast(
                self,
                i18n::tr(&self.locale, "文件还在上传，请等待上传完成后发送", "Files are still uploading; please wait before sending"),
            );
            return;
        }
        if self.pending_uploads.iter().any(|u| matches!(u.status, UploadStatus::Failed(_))) {
            show_toast(
                self,
                i18n::tr(&self.locale, "有附件上传失败，请重试或移除后发送", "An attachment failed to upload; retry or remove it before sending"),
            );
            return;
        }
        if let Some(sid) = self.selected.clone() {
            let mut started_pending = false;
            let mut to_upload = Vec::new();
            for u in &mut self.pending_uploads {
                if matches!(u.status, UploadStatus::PendingLocal) {
                    u.status = UploadStatus::Uploading;
                    to_upload.push((u.local_id, u.name.clone(), u.bytes.to_vec()));
                    started_pending = true;
                }
            }
            for (local_id, name, bytes) in to_upload {
                self.send(Cmd::UploadFileBinary {
                    session_id: sid.clone(),
                    local_id,
                    name,
                    bytes,
                });
            }
            if started_pending {
                show_toast(
                    self,
                    i18n::tr(&self.locale, "正在上传附件，请稍候发送", "Uploading attachments; please wait before sending"),
                );
                return;
            }
        }
        let images: Vec<(String, String, String)> = self
            .pending_images
            .iter()
            .map(|pi| (pi.media_type.clone(), pi.name.clone(), base64_encode(&pi.data)))
            .collect();
        let mut receipts = Vec::new();
        let mut raw_files = Vec::new();
        for u in &self.pending_uploads {
            match &u.status {
                UploadStatus::Ready(r) => receipts.push(r.clone()),
                _ => raw_files.push((u.name.clone(), base64_encode(&u.bytes))),
            }
        }
        let Some(session_id) = self.selected.clone() else {
            if self.new_session_cwd.text.trim().is_empty() && self.workspaces.is_empty() {
                show_toast(self, i18n::tr(&self.locale, "请先选择工作区", "Choose a workspace to start"));
                self.open_dir_picker(settings_view::DirPickerTarget::SetNewSessionCwd);
                return;
            }
            // 官方 home/hero composer：第一条输入隐式创建会话，而不是报错赶用户去左侧。
            self.input.clear();
            self.pending_images.clear();
            self.pending_uploads.clear();
            self.pending_launch_prompt = Some((text, images, raw_files, mode.to_string()));
            let cwd = self.new_session_cwd.text.trim().to_string();
            self.send(Cmd::CreateSession { cwd });
            return;
        };
        self.last_sent_draft = Some((session_id.clone(), self.input.text.clone()));
        self.input.clear();
        self.drafts.remove(&session_id);
        self.at_token.clear();
        self.at_candidates.clear();
        self.session_ref_candidates.clear();
        // 历史入栈：连续重复去重（shell 惯例）；上限 100 滚动淘汰最旧。
        if !text.is_empty() && self.history.back().map(String::as_str) != Some(text.as_str()) {
            self.history.push_back(text.clone());
            while self.history.len() > 100 {
                self.history.pop_front();
            }
        }
        self.history_nav = None;
        self.history_draft.clear();
        self.pending_images.clear();
        self.pending_uploads.clear();
        self.send(Cmd::Prompt {
            session_id,
            text,
            images,
            files: raw_files,
            file_receipts: receipts,
            mode: mode.to_string(),
        });
    }

    pub(crate) fn is_known_slash_command(&self, canonical: &str, session_id: Option<&str>) -> bool {
        if matches!(
            canonical,
            "plan" | "goal" | "feedback" | "compact" | "permission" | "export" | "model"
        ) {
            return true;
        }
        session_id
            .and_then(|sid| self.command_catalogs.get(sid))
            .is_some_and(|cmds| cmds.iter().any(|(n, _)| n.eq_ignore_ascii_case(canonical)))
    }

    /// NoMatch 回退：命令未注册时把原文当普通 prompt 重发（绕过命令路由防循环）。
    fn send_as_prompt(&mut self, session_id: String, text: String) {
        self.send(Cmd::Prompt {
            session_id,
            text,
            images: Vec::new(),
            files: Vec::new(),
            file_receipts: Vec::new(),
            mode: "queue".to_string(),
        });
    }

    /// 回答审批——按钮处理器与 smoke 自动应答共用同一入口（wire 路径完全一致）。
    pub(crate) fn answer_waterfall(&mut self, event_id: &str, approve: bool) {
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

    pub(crate) fn parse_recommended_label(raw: &str) -> (&str, bool) {
        let trimmed = raw.trim_end();
        for suf in ["(recommended)", "(推荐)", "（recommended）", "（推荐）"] {
            let slen = suf.len();
            if trimmed.len() >= slen {
                let split_at = trimmed.len() - slen;
                if trimmed.is_char_boundary(split_at)
                    && trimmed[split_at..].eq_ignore_ascii_case(suf)
                {
                    return (trimmed[..split_at].trim_end(), true);
                }
            }
        }
        (raw, false)
    }

    /// 切换问题选项选中态。单选替换整个选中集并清自定义输入（多题时自动前进），多选 toggle。
    pub(crate) fn toggle_option(&mut self, event_id: &str, question_id: &str, label: &str) {
        let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id) else { return };
        if card.submitted {
            return;
        }
        let Some(qi) = card.questions.iter().position(|q| q.id == question_id) else { return };
        card.answer_error = None;
        if qi < card.skipped.len() {
            card.skipped[qi] = false;
        }
        let sel = &mut card.selections[qi];
        if card.questions[qi].multi_select {
            if let Some(p) = sel.iter().position(|l| l == label) {
                sel.remove(p);
            } else {
                sel.push(label.to_string());
            }
        } else {
            *sel = vec![label.to_string()];
            if qi < card.customs.len() {
                card.customs[qi].clear();
            }
            if card.questions.len() > 1 && qi + 1 < card.questions.len() {
                card.current_index = qi + 1;
            }
        }
    }

    pub(crate) fn select_single_and_answer(&mut self, event_id: &str, question_id: &str, label: &str) {
        if let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id)
            && !card.submitted
            && let Some(qi) = card.questions.iter().position(|q| q.id == question_id)
        {
            card.answer_error = None;
            if qi < card.skipped.len() {
                card.skipped[qi] = false;
            }
            card.selections[qi] = vec![label.to_string()];
            if qi < card.customs.len() {
                card.customs[qi].clear();
            }
        }
        self.answer_questions(event_id);
    }

    pub(crate) fn skip_or_advance_question(&mut self, event_id: &str, qi: usize) {
        let should_submit = if let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id) {
            if card.submitted {
                return;
            }
            card.answer_error = None;
            card.selections[qi].clear();
            card.customs[qi].clear();
            if qi < card.skipped.len() {
                card.skipped[qi] = true;
            }
            if qi + 1 < card.questions.len() {
                card.current_index = qi + 1;
                false
            } else {
                true
            }
        } else {
            false
        };
        if should_submit {
            self.answer_questions(event_id);
        }
    }

    pub(crate) fn dismiss_questions(&mut self, event_id: &str) {
        if self.question_cards.iter().any(|c| c.event_id == event_id && c.submitted) {
            return;
        }
        let before = self.question_cards.len();
        self.question_cards.retain(|c| c.event_id != event_id);
        if self.question_cards.len() < before {
            self.send(Cmd::RejectWaterfall {
                event_id: event_id.to_string(),
                name: "UserQuestionError".to_string(),
                code: "ASK_CANCELLED".to_string(),
                message: "User cancelled the question.".to_string(),
            });
        }
    }

    pub(crate) fn retry_upload(&mut self, local_id: u64) {
        let Some(sid) = self.selected.clone() else { return };
        if let Some(u) = self.pending_uploads.iter_mut().find(|u| u.local_id == local_id) {
            u.status = UploadStatus::Uploading;
            let name = u.name.clone();
            let bytes = u.bytes.to_vec();
            self.send(Cmd::UploadFileBinary {
                session_id: sid,
                local_id,
                name,
                bytes,
            });
        }
    }

    /// 提交问题卡片回答：每题聚合 selected + custom 为 `{answers:[…]}` 批次
    /// （host answerSchema 形状），未跳过且无选无填则定位提示。
    pub(crate) fn answer_questions(&mut self, event_id: &str) {
        let Some(card) = self.question_cards.iter_mut().find(|c| c.event_id == event_id) else { return };
        if card.submitted {
            return;
        }
        if let Some(missing) = (0..card.questions.len()).find(|&i| {
            card.selections[i].is_empty()
                && card.customs[i].text.trim().is_empty()
                && !card.skipped.get(i).copied().unwrap_or(false)
        }) {
            card.current_index = missing;
            card.answer_error = Some("请先完成这道问题。".to_string());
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

    /// 卡片可提交性：至少有一题回答、或纯确认（允许跳过）。
    pub(crate) fn questions_answerable(card: &QuestionCard) -> bool {
        !card.questions.is_empty()
    }

    /// 顶部分页触发（手动按钮与滚到顶自动都走这里）。
    /// host 语义（实证）：throughSeq 固定为 follow opening 的 cursor（cut），
    /// beforeSeq 排他——传已加载最老 seq，页覆盖严格更老的事件。
    pub(crate) fn load_older(&mut self) {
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

    pub(crate) fn load_older_through(&mut self, turn: u64, seq: u64) {
        self.pending_scroll_turn = Some((turn, seq));
        self.load_older();
    }
}

pub(crate) fn close_all_popovers(s: &mut State) {
    s.settings_ui.open_menu = None;
    s.account_menu_open = false;
    s.app_menu_open = false;
    s.edit_menu_open = false;
    s.sidebar_more_menu_open = false;
    s.view_options_open = false;
    s.session_menu_open = None;
    s.workspace_menu_open = None;
    s.model_open = false;
    s.perm_menu_open = false;
    s.preset_menu_open = false;
    s.hero_workspace_open = false;
    s.hero_preset_open = false;
    s.subagent_popover_open = false;
    s.jobs_popover_open = false;
    s.open_in_app_open = false;
    s.header_more_open = false;
    s.header_open_app_sub_open = false;
    s.session_menu_open_app_sub = false;
    s.workspace_menu_open_app_sub = false;
    s.tab_more_menu_open = false;
    s.open_deliverable_menu = None;
    s.stats_popover = None;
    s.turn_usage_popover = None;
    s.turn_nav_open = false;
    s.plus_menu_open = false;
    s.plugins_ui.add_menu_open = false;
    s.plugins_ui.detail_more_open = false;
    s.schedule_ui.create_menu_open = false;
    s.schedule_ui.more_menu_open = false;
    s.cmd_popup = None;
    if s.job_expanded.take().is_some() {
        s.send(Cmd::UnfollowJob);
    }
    s.right_dock.close_all_menus();
}

/// waterfall ↔ 审批卡片关联：优先 callId 精确匹配（审批问到的工具调用），
/// 降级为会话内唯一未答 waterfall（覆盖无 callId 的审批类型——但只匹配待决卡，
/// 已决卡不能借别的 waterfall 的文案/句柄）。
pub(crate) fn waterfall_for<'a>(s: &'a State, info: &ApprovalInfo) -> Option<&'a Waterfall> {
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
        let intent = q.get("intent").and_then(|iv| {
            let kind = iv.get("kind").and_then(serde_json::Value::as_str)?.to_string();
            let approve = iv.get("approve").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
            let call_id = iv.get("callId").and_then(serde_json::Value::as_str).map(str::to_string);
            Some(QuestionIntent { kind, approve, call_id })
        });
        questions.push(Question { id, question, header, detail, options, multi_select, intent });
    }
    let n = questions.len();
    let selections = questions
        .iter()
        .map(|q| {
            q.options
                .iter()
                .find(|(lbl, _)| State::parse_recommended_label(lbl).1)
                .map(|(lbl, _)| vec![lbl.clone()])
                .unwrap_or_default()
        })
        .collect();
    Some(QuestionCard {
        event_id,
        session_id,
        questions,
        selections,
        customs: (0..n).map(|_| TextEdit::new("")).collect(),
        skipped: vec![false; n],
        current_index: 0,
        minimized: false,
        submitted: false,
        answer_error: None,
    })
}

fn tool_matches_find(ti: &dsh_session::reduce::ToolRowInfo, q_lower: &str) -> bool {
    if ti.name.to_lowercase().contains(q_lower)
        || ti.args_full.to_lowercase().contains(q_lower)
        || ti
            .result_full
            .as_ref()
            .is_some_and(|(res, _)| res.to_lowercase().contains(q_lower))
    {
        return true;
    }
    ti.sub_calls.iter().any(|sub| tool_matches_find(sub, q_lower))
}

fn row_matches_find(r: &dsh_session::reduce::Row, q_lower: &str) -> bool {
    if r.text.to_lowercase().contains(q_lower) {
        return true;
    }
    if r.attachments
        .iter()
        .any(|a| a.name.to_lowercase().contains(q_lower))
    {
        return true;
    }
    if let Some(ti) = r.tool.as_ref()
        && tool_matches_find(ti, q_lower)
    {
        return true;
    }
    if let Some(ap) = r.approval.as_ref()
        && (ap.tool_name.to_lowercase().contains(q_lower)
            || ap.reason.to_lowercase().contains(q_lower))
    {
        return true;
    }
    if let Some(cp) = r.compaction.as_ref()
        && cp.summary.to_lowercase().contains(q_lower)
    {
        return true;
    }
    if let Some(rt) = r.retry.as_ref()
        && rt.error.to_lowercase().contains(q_lower)
    {
        return true;
    }
    if let Some(wf) = r.workflow.as_ref()
        && (wf.name.to_lowercase().contains(q_lower)
            || wf.members.iter().any(|m| {
                m.label.to_lowercase().contains(q_lower)
                    || m.phase.as_deref().is_some_and(|p| p.to_lowercase().contains(q_lower))
            }))
    {
        return true;
    }
    false
}

fn setup(s: &mut State, waker: Waker) {
    s.math.set_waker(waker.clone());
    s.image_cache = Some(rune::ImageCache::new(waker.clone()));
    s.browser_engine.set_waker(waker.clone());
    if rune::is_headless() {
        eprintln!("[dsh-shell] headless: net thread skipped");
        return;
    }
    let _ = rune_notify::register(&rune_notify::Identity::new(
        "ai.deepseek.harness",
        "DeepSeek Harness",
    ));
    let Some(cmd_rx) = s.cmd_rx.take() else { return };
    let ui_tx = s.ui_tx.clone();
    let cmd_tx = s.cmd_tx.clone();
    let smoke = s.smoke;
    thread::spawn(move || net::run(ui_tx, cmd_tx, cmd_rx, waker, smoke));
    s.send(Cmd::SetLocale(s.locale.clone()));
}

/// 瀑布帧原文 → Waterfall 投影。形状实证见 net.rs 模块文档；
/// （wire-probe capture）`request.displayReason` 同时带 en/zh。
fn parse_waterfall(v: &serde_json::Value, locale: &str) -> Option<Waterfall> {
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
            if i18n::is_en(locale) {
                d.get("en").and_then(serde_json::Value::as_str).or_else(|| d.get("zh").and_then(serde_json::Value::as_str))
            } else {
                d.get("zh").and_then(serde_json::Value::as_str).or_else(|| d.get("en").and_then(serde_json::Value::as_str))
            }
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
    s.last_clock = clock;
    if let Some(target) = s.pending_folder_pick.take() {
        settings_view::launch_native_folder_pick(s, tx, target);
    }
    let mut changed = s.math.changed();
    if s.phone_drag.is_none() && (s.phone_left_settle || s.phone_right_settle) {
        if s.phone_settle_until <= 0.0 {
            s.phone_settle_until = clock + PHONE_DRAWER_SETTLE_S;
        }
        if clock >= s.phone_settle_until {
            let collapse_right = s.phone_right_collapse_on_settle && !s.phone_right_open;
            s.phone_settle_until = 0.0;
            s.phone_left_settle = false;
            s.phone_right_settle = false;
            s.phone_right_collapse_on_settle = false;
            if collapse_right {
                collapse_phone_right_dock(s);
            }
            changed = true;
        } else {
            let ms = ((s.phone_settle_until - clock) * 1000.0).ceil().clamp(16.0, 500.0) as u64;
            tx.wake_after(std::time::Duration::from_millis(ms));
        }
    }
    if s.dark != s.last_browser_dark {
        s.last_browser_dark = s.dark;
        s.browser_engine
            .broadcast(browser_engine::BrowserCmd::SetColorScheme(s.dark));
    }
    let dark = s.dark;
    let dev_tools = s.developer_tools;
    let engine = s.browser_engine.clone();
    s.right_dock.for_each_terminal_mut(|_, t| t.sync_find_query());
    if let Some(img) = &s.account_avatar_img
        && !s.account_avatar_landed
        && (img.is_ready() || img.error().is_some())
    {
        s.account_avatar_landed = true;
        changed = true;
    }
    for (src, img) in &s.md_image_cache {
        if !s.md_image_landed.contains(src) && (img.is_ready() || img.error().is_some()) {
            s.md_image_landed.insert(src.clone());
            changed = true;
        }
    }
    s.right_dock.for_each_doc_mut(|_, doc| {
        if doc.sync_state(dark, dev_tools, &engine) {
            changed = true;
        }
    });
    for bev in s.browser_engine.drain_events() {
        changed = true;
        match bev {
            browser_engine::BrowserEvent::Navigated {
                tab_id,
                url,
                title,
                can_go_back,
                can_go_forward,
            } => {
                s.right_dock.for_each_browser_mut(|b| {
                    if b.tab_id == tab_id {
                        if !url.is_empty() {
                            b.current_url = url.clone();
                            b.url_edit = right_sidebar::text_edit_from(&url);
                        }
                        if !title.is_empty() {
                            b.title = title.clone();
                        }
                        b.can_go_back = can_go_back;
                        b.can_go_forward = can_go_forward;
                    }
                });
            }
            browser_engine::BrowserEvent::Loading { tab_id, loading } => {
                s.right_dock.for_each_browser_mut(|b| {
                    if b.tab_id == tab_id {
                        b.loading = loading;
                    }
                });
            }
            browser_engine::BrowserEvent::PopupBlocked { tab_id, url } => {
                s.right_dock.for_each_browser_mut(|b| {
                    if b.tab_id == tab_id {
                        b.popup_notice = Some(if url.is_empty() {
                            i18n::tr(&s.locale, "弹窗页面", "Popup page").to_string()
                        } else {
                            url.clone()
                        });
                    }
                });
            }
            browser_engine::BrowserEvent::PopupRequested { tab_id: _, url } => {
                if s.link_opening == "browser" {
                    open_in_browser(&url);
                } else {
                    s.open_browser_tab(Some(url));
                }
            }
            browser_engine::BrowserEvent::Error { tab_id, message } => {
                s.right_dock.for_each_browser_mut(|b| {
                    if b.tab_id == tab_id {
                        b.loading = false;
                        b.error = Some(message.clone());
                    }
                });
                s.right_dock.for_each_doc_mut(|_, doc| {
                    if doc.html_tab_id == tab_id {
                        doc.html_surface = None;
                        doc.error = Some(message.clone());
                    }
                });
            }
        }
    }
    while let Ok(ev) = s.ui_rx.try_recv() {
        changed = true;
        match ev {
            NetEvent::Session(session) => {
                if let net::Session::Ready { origin, .. } = &session {
                    s.right_dock.host_origin = Some(origin.clone());
                }
                s.session = session;
            }
            NetEvent::Booted { port, host, web_url } => {
                eprintln!("[dsh-shell] ui: web_url {web_url}");
                eprintln!("[dsh-shell] ui: booted port={port}");
                s.conn = Conn::Ready(port);
                s.host = Some(host);
                s.web_url = Some(web_url);
                s.right_dock.host_origin = if let net::Session::Ready { origin, .. } = &s.session {
                    Some(origin.clone())
                } else {
                    Some(format!("http://127.0.0.1:{port}"))
                };
                s.send(Cmd::SetLocale(s.locale.clone()));
                s.send(Cmd::FetchPluginsAll);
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
                let cur_q = s.at_token.trim_start_matches('@').trim_start_matches('"');
                if cur_q == query {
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
                // 重连成功：降级态回到 Ready，时间线留重连证据并重订当前会话活跃流。
                if let Conn::Reconnecting(port) = s.conn {
                    s.conn = Conn::Ready(port);
                    s.timeline.push(RowKind::Log, "已重连 — 会话按最新快照重同步");
                    if let Some(sid) = s.selected.clone() {
                        s.rebind_session_streams(&sid);
                    }
                }
            }
            NetEvent::Sessions(list) => {
                s.sessions = list;
                save_startup_cache_async(s);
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
                if let Some(preset) = s.staged_agent_preset.take() {
                    s.send(Cmd::SelectAgentPreset { session_id: id.clone(), preset });
                }
                if let Some((provider, model, effort)) = s.staged_model.take() {
                    s.send(Cmd::SelectModel { session_id: id.clone(), provider, model, effort });
                }
                if let Some((text, images, files, mode)) = s.pending_launch_prompt.take() {
                    if images.is_empty()
                        && files.is_empty()
                        && let Some((canonical, rest)) = normalize_slash_command(&text)
                        && s.is_known_slash_command(&canonical, Some(&id))
                    {
                        let line = if rest.is_empty() {
                            format!("/{canonical}")
                        } else {
                            format!("/{canonical} {rest}")
                        };
                        s.send(Cmd::RunCommand { session_id: id.clone(), line });
                    } else {
                        s.send(Cmd::Prompt {
                            session_id: id.clone(),
                            text,
                            images,
                            files,
                            file_receipts: Vec::new(),
                            mode,
                        });
                    }
                }
            }
            NetEvent::CreateSessionFailed(err) => {
                eprintln!("[dsh-shell] ui: create session failed: {err}");
                if let Some((text, _images, _files, _mode)) = s.pending_launch_prompt.take()
                    && s.input.text.is_empty()
                {
                    s.input.insert(&text);
                }
                let msg = if i18n::is_en(&s.locale) {
                    format!("Failed to create session: {err}")
                } else {
                    format!("创建会话失败：{err}")
                };
                show_toast(s, msg);
            }
            NetEvent::FollowItem { session_id, value } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    let was_working = s.timeline.working.is_some();
                    let prev_spec = s.timeline.model_spec.clone();
                    s.timeline.fold(&value);
                    let turn_done = was_working && s.timeline.working.is_none();
                    if turn_done || prev_spec != s.timeline.model_spec {
                        s.refresh_meter_quota(turn_done);
                    }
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
                        .unwrap_or_else(|| error.chars().take(240).collect());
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
                } else if let Some(w) = parse_waterfall(&value, &s.locale) {
                    // 去重：同 eventId 重投（重连重建）覆盖而不是堆积。
                    s.waterfalls.retain(|x| x.event_id != w.event_id);
                    let eid = w.event_id.clone();
                    let auto = s.smoke_answer;
                    let notif_body = if w.display.is_empty() {
                        "需要确认工具执行权限".to_string()
                    } else {
                        w.display.clone()
                    };
                    s.waterfalls.push(w);
                    if !rune::is_headless() && !rune_notify::app_focused() {
                        let n = rune_notify::Notification::new(
                            format!("approval-{eid}"),
                            "DeepSeek Harness · 需要权限确认",
                        )
                        .body(notif_body)
                        .sound(true);
                        let _ = rune_notify::post(&n);
                    }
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
                    let mut shown = false;
                    if let Some(w) = s.waterfalls.iter_mut().find(|w| w.event_id == event_id) {
                        w.answer_error = Some(e.clone());
                        w.answered = None; // 失败则恢复可答状态，允许重试
                        shown = true;
                    }
                    if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == event_id) {
                        c.answer_error = Some(e.clone());
                        c.submitted = false;
                        shown = true;
                    }
                    if !shown {
                        show_toast(s, &e);
                    }
                }
            }
            NetEvent::PromptResult { session_id, result } => {
                match result {
                    Ok(_) => {
                        if s.last_sent_draft.as_ref().is_some_and(|(sid, _)| sid == &session_id) {
                            s.last_sent_draft = None;
                        }
                    }
                    Err(e) => {
                        if s.selected.as_deref() == Some(session_id.as_str()) {
                            if s.input.text.is_empty()
                                && let Some((sid, draft)) = s.last_sent_draft.take()
                                && sid == session_id
                                && !draft.is_empty()
                            {
                                let mut ed = TextEdit::default();
                                ed.insert(&draft);
                                s.input = ed;
                            }
                            if is_writer_held(&e) {
                                let msg = session_in_use_msg(&s.locale);
                                show_toast(s, msg);
                            } else {
                                s.timeline.push(RowKind::Error, format!("prompt 被拒: {e}"));
                            }
                        }
                    }
                }
            }
            NetEvent::DefaultWorkspaceInitialized { workspace, error } => {
                if let Some(ws) = workspace {
                    let wid = ws.id.clone();
                    if !s.workspaces.iter().any(|x| x.id == wid) {
                        s.workspaces.push(ws);
                    }
                    s.send(Cmd::CreateSessionInWorkspace { workspace_id: wid });
                } else if let Some(err) = error {
                    s.toast_msg = Some((format!("无法创建默认工作区: {err}"), clock + 5.0));
                }
            }
            NetEvent::PermissionCatalog(cat) => {
                s.perm_catalog = Some(cat);
            }
            NetEvent::OpenInApps(apps) => {
                s.open_in_apps = apps;
            }
            NetEvent::OpenInAppResult { app_id, result } => {
                if let Err(e) = result {
                    s.toast_msg = Some((format!("打开 {app_id} 失败: {e}"), clock + 4.0));
                }
            }
            NetEvent::PathAppsLoaded { path, apps } => {
                s.path_apps.insert(path, apps);
            }
            NetEvent::OpenWorkspacePathResult { result } => {
                if let Err(e) = result {
                    show_toast(s, format!("打开路径失败：{e}"));
                }
            }
            NetEvent::FileUploadDone { session_id, local_id, result } => {
                if s.selected.as_deref() == Some(session_id.as_str())
                    && let Some(u) = s.pending_uploads.iter_mut().find(|u| u.local_id == local_id)
                {
                    u.status = match result {
                        Ok(receipt) => UploadStatus::Ready(receipt),
                        Err(e) => UploadStatus::Failed(e),
                    };
                }
            }
            NetEvent::SessionRefCandidates { query, candidates } => {
                let cur_q = s.at_token.trim_start_matches('@').trim_start_matches('"');
                if cur_q == query {
                    s.session_ref_candidates = candidates;
                }
            }
            NetEvent::GoalActivation { session_id, active } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.goal_armed = active;
                }
            }
            NetEvent::GoalActionResult { session_id, result } => {
                if s.selected.as_deref() == Some(session_id.as_str())
                    && let Err(e) = result
                {
                    let msg = if e.contains("writer-held") {
                        i18n::tr(
                            &s.locale,
                            "该会话正被其他窗口占用，暂时无法修改目标",
                            "Session is held by another window; cannot modify goal",
                        )
                        .to_string()
                    } else {
                        format!("{}: {e}", i18n::tr(&s.locale, "目标操作失败", "Goal action failed"))
                    };
                    s.toast_msg = Some((msg, clock + 4.0));
                }
            }
            NetEvent::SessionFeedbackResult { result } => {
                match result {
                    Ok(()) => s.toast_msg = Some(("感谢反馈，已记录".into(), clock + 4.0)),
                    Err(e) => s.toast_msg = Some((format!("反馈提交失败: {e}"), clock + 4.0)),
                }
            }
            NetEvent::SessionExportResult { result } => {
                match result {
                    Ok(path) => s.toast_msg = Some((format!("已导出日志至 {path}"), clock + 5.0)),
                    Err(e) => s.toast_msg = Some((format!("导出失败: {e}"), clock + 5.0)),
                }
            }
            NetEvent::ChangesSummaryLoaded { session_id, seq, result } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.changes_loading.remove(&seq);
                    s.changes_summaries.insert(seq, result);
                }
            }
            NetEvent::ChangesDiffLoaded { session_id, seq, index, result } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    s.changes_diffs.insert((seq, index), result);
                }
            }
            NetEvent::WorkspaceFilesListed { session_id, path, result } => {
                if let Some(tree) = s.right_dock.files_tree_mut(&session_id) {
                    tree.loading.remove(&path);
                    tree.listings.insert(path, result);
                }
            }
            NetEvent::WorkspaceFilesRead { session_id, path, append, result } => {
                let mut version_mismatch_reload: Vec<String> = Vec::new();
                let cur_sel = s.selected.clone();
                if let Some(dock) = s.right_dock.sessions.get_mut(&session_id) {
                    for pane in &mut dock.panes {
                        for tab in &mut pane.tabs {
                            if let right_sidebar::DockPanelKind::DocumentPreview(doc) = &mut tab.panel
                                && doc.path == path
                            {
                                doc.loading = false;
                                match &result {
                                    Ok(ft) => {
                                        if append
                                            && !doc.version.is_empty()
                                            && !ft.version.is_empty()
                                            && doc.version != ft.version
                                        {
                                            // 磁盘版本已变：避免按旧偏移拼接导致行错乱，标记变更并触发整文件重载
                                            doc.disk_changed = true;
                                            if cur_sel.as_deref() == Some(session_id.as_str()) {
                                                version_mismatch_reload.push(doc.path.clone());
                                            }
                                            continue;
                                        }
                                        doc.error = None;
                                        doc.disk_changed = false;
                                        doc.disk_absent = false;
                                        if append {
                                            if !doc.text_content.is_empty() && !doc.text_content.ends_with('\n') && !ft.text.is_empty() {
                                                doc.text_content.push('\n');
                                            }
                                            doc.text_content.push_str(&ft.text);
                                            doc.lines_loaded = doc.lines_loaded.saturating_add(ft.lines);
                                        } else {
                                            doc.text_content = ft.text.clone();
                                            doc.lines_loaded = ft.lines;
                                        }
                                        doc.eof = ft.eof;
                                        doc.absolute_path = ft.absolute_path.clone();
                                        doc.version = ft.version.clone();
                                        doc.total_bytes = ft.bytes;
                                        if !append
                                            && cur_sel.as_deref() == Some(session_id.as_str())
                                            && let Some(ln) = doc.target_line
                                        {
                                            doc.pending_scroll_line = Some(ln);
                                        }
                                    }
                                    Err(e) => {
                                        doc.error = Some(e.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                version_mismatch_reload.sort();
                version_mismatch_reload.dedup();
                for rp in version_mismatch_reload {
                    s.reload_doc_preview(&rp);
                }
            }
            NetEvent::WorkspaceFilesBytesRead { session_id, path, result } => {
                let cache = s.image_cache.as_ref();
                let is_svg = files_panel::is_svg_path(&path);
                let mut md_loaded_img = None;
                let cur_sel = s.selected.clone();
                if let Some(dock) = s.right_dock.sessions.get_mut(&session_id) {
                    for pane in &mut dock.panes {
                        for tab in &mut pane.tabs {
                            if let right_sidebar::DockPanelKind::DocumentPreview(doc) = &mut tab.panel
                                && doc.path == path
                            {
                                doc.loading = false;
                                match &result {
                                    Ok(fb) => {
                                        doc.error = None;
                                        doc.disk_changed = false;
                                        doc.disk_absent = false;
                                        doc.absolute_path = fb.absolute_path.clone();
                                        doc.version = fb.version.clone();
                                        doc.total_bytes = fb.bytes;
                                        doc.image_bytes = Some(fb.data.clone());
                                        if doc.viewer == files_panel::DocViewerKind::HtmlSource {
                                            let txt = String::from_utf8_lossy(&fb.data).into_owned();
                                            doc.lines_loaded = txt.lines().count() as u64;
                                            doc.text_content = txt;
                                            doc.eof = true;
                                        } else if is_svg {
                                            let txt = String::from_utf8_lossy(&fb.data).into_owned();
                                            doc.lines_loaded = txt.lines().count() as u64;
                                            doc.text_content = txt;
                                            doc.eof = true;
                                            doc.image = None;
                                            if let Ok((w, h, rgba)) = rune::image::svg_rgba(&fb.data, 1024) {
                                                let px = rune::Pixels::new();
                                                px.set(w, h, rgba);
                                                doc.svg_pixels = Some((px, (w, h)));
                                            }
                                        } else if doc.viewer == files_panel::DocViewerKind::CsvTable {
                                            doc.image = None;
                                            doc.eof = true;
                                        } else if doc.viewer == files_panel::DocViewerKind::Pdf {
                                            doc.image = None;
                                            let tmp = std::env::temp_dir().join(format!(
                                                "dsh-preview-{:016x}.pdf",
                                                files_panel::fnv1a_bytes(&fb.data)
                                            ));
                                            let tmp_s = tmp.to_string_lossy().to_string();
                                            if std::fs::write(&tmp, &fb.data).is_ok() {
                                                if let Some(old) = doc.pdf_temp_path.replace(tmp_s.clone())
                                                    && old != tmp_s
                                                {
                                                    let _ = std::fs::remove_file(old);
                                                }
                                            } else {
                                                doc.error = Some("PDF temp write failed".to_string());
                                            }
                                        } else {
                                            doc.image = cache.map(|c| c.load(fb.data.clone()));
                                            doc.image_landed = false;
                                        }
                                        if cur_sel.as_deref() == Some(session_id.as_str())
                                            && let Some(ln) = doc.target_line
                                        {
                                            doc.pending_scroll_line = Some(ln);
                                        }
                                    }
                                    Err(e) => {
                                        doc.error = Some(e.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                if s.md_image_loading.remove(&path) {
                    match &result {
                        Ok(fb) => {
                            if let Some(img) = s.image_cache.as_ref().map(|c| c.load(fb.data.clone())) {
                                md_loaded_img = Some(img);
                            }
                        }
                        Err(_) => {
                            s.md_image_errors.insert(path.clone());
                        }
                    }
                } else if let Ok(fb) = &result
                    && !is_svg
                    && files_panel::detect_viewer(&path) == files_panel::DocViewerKind::Image
                {
                    md_loaded_img = s.image_cache.as_ref().map(|c| c.load(fb.data.clone()));
                }
                if let Some(img) = md_loaded_img {
                    s.md_image_landed.remove(&path);
                    s.md_image_cache.insert(path, img);
                }
            }
            NetEvent::OfficeRendered { session_id, path, result } => {
                if let Some(dock) = s.right_dock.sessions.get_mut(&session_id) {
                    for pane in &mut dock.panes {
                        for tab in &mut pane.tabs {
                            if let right_sidebar::DockPanelKind::DocumentPreview(doc) = &mut tab.panel
                                && doc.path == path
                            {
                                doc.loading = false;
                                match &result {
                                    Ok(fb) => {
                                        doc.error = None;
                                        doc.disk_changed = false;
                                        doc.disk_absent = false;
                                        doc.absolute_path = fb.absolute_path.clone();
                                        doc.version = fb.version.clone();
                                        doc.total_bytes = fb.bytes;
                                        let tmp = std::env::temp_dir().join(format!(
                                            "dsh-office-{:016x}.pdf",
                                            files_panel::fnv1a_bytes(&fb.data)
                                        ));
                                        let tmp_s = tmp.to_string_lossy().to_string();
                                        if std::fs::write(&tmp, &fb.data).is_ok() {
                                            if let Some(old) = doc.pdf_temp_path.replace(tmp_s.clone())
                                                && old != tmp_s
                                            {
                                                let _ = std::fs::remove_file(old);
                                            }
                                        } else {
                                            doc.error = Some("Office PDF temp write failed".to_string());
                                        }
                                    }
                                    Err(e) => {
                                        doc.error = Some(e.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
            NetEvent::RemoteImageLoaded { url, result } => {
                let for_avatar = !s.account_avatar_url.is_empty() && s.account_avatar_url == url;
                let for_md = s.md_image_loading.remove(&url);
                if for_avatar || for_md {
                    match result {
                        Ok(bytes) => {
                            if let Some(img) = s.image_cache.as_ref().map(|c| c.load(bytes)) {
                                if for_avatar {
                                    s.account_avatar_landed = false;
                                    s.account_avatar_img = Some(img.clone());
                                }
                                if for_md {
                                    s.md_image_landed.remove(&url);
                                    s.md_image_cache.insert(url, img);
                                }
                            } else {
                                if for_avatar {
                                    eprintln!("[dsh-shell] avatar load failed: image_cache unavailable");
                                }
                                if for_md {
                                    s.md_image_errors.insert(url);
                                }
                            }
                        }
                        Err(e) => {
                            if for_avatar {
                                eprintln!("[dsh-shell] avatar load failed: {e}");
                            }
                            if for_md {
                                s.md_image_errors.insert(url);
                            }
                        }
                    }
                }
            }
            NetEvent::WorkspaceFilesStated { session_id, path, result } => {
                s.right_dock.for_each_doc_mut(|doc_sid, doc| {
                    if doc_sid != session_id || doc.path != path {
                        return;
                    }
                    doc.loading = false;
                    match &result {
                        Ok(st) => {
                            doc.error = None;
                            doc.absolute_path = st.absolute_path.clone();
                            doc.version = st.version.clone();
                            doc.total_bytes = st.bytes;
                        }
                        Err(e) => {
                            doc.error = Some(e.clone());
                        }
                    }
                });
            }
            NetEvent::WorkspaceFileChanged { session_id, path, absolute_path, version, absent } => {
                if let Some(tree) = s.right_dock.files_by_session.get_mut(&session_id)
                    && tree.auto_refresh
                    && tree.expanded_dirs.contains(&path)
                {
                    tree.loading.insert(path.clone());
                    s.send(Cmd::WorkspaceFilesList {
                        session_id: session_id.clone(),
                        path: path.clone(),
                    });
                }
                let mut to_reload = Vec::new();
                let cur_sel = s.selected.clone();
                s.right_dock.for_each_doc_mut(|doc_sid, doc| {
                    if doc_sid != session_id.as_str() {
                        return;
                    }
                    let match_path = doc.path == path
                        || (!absolute_path.is_empty() && doc.absolute_path == absolute_path);
                    if !match_path {
                        return;
                    }
                    if absent {
                        doc.disk_absent = true;
                        doc.disk_changed = true;
                    } else if version.is_none()
                        || version.as_deref().is_some_and(|v| v != doc.version.as_str())
                    {
                        doc.disk_changed = true;
                        if cur_sel.as_deref() == Some(doc_sid) {
                            to_reload.push(doc.path.clone());
                        }
                    }
                });
                to_reload.sort();
                to_reload.dedup();
                for rp in to_reload {
                    s.reload_doc_preview(&rp);
                }
            }
            NetEvent::TerminalEnvLoaded { session_id, env, shells, terminals } => {
                let sid_sync = session_id.clone();
                let pending_default = s.right_dock.pending_default_terminal.take().filter(|p| p.session_id == session_id);
                s.right_dock
                    .terminal_env_by_session
                    .insert(session_id, (env, shells, terminals));
                if let Some(pending) = pending_default
                    && s.selected.as_deref() == Some(pending.session_id.as_str())
                {
                    let path = s
                        .right_dock
                        .terminal_env(&pending.session_id)
                        .and_then(|(_, shs, _)| right_sidebar::preferred_user_shell(shs).map(|sh| sh.path.clone()));
                    s.open_new_terminal_tab_ex(path, pending.replace_guide);
                }
                let mut term_coords = Vec::new();
                if let Some(dock) = s.right_dock.sessions.get(&sid_sync) {
                    for (pi, pane) in dock.panes.iter().enumerate() {
                        for (ti, tab) in pane.tabs.iter().enumerate() {
                            if matches!(tab.panel, right_sidebar::DockPanelKind::Terminal(_)) {
                                term_coords.push((pi, ti));
                            }
                        }
                    }
                }
                for (pi, ti) in term_coords {
                    terminal_panel::sync_terminal_resize(s, &sid_sync, pi, ti);
                }
            }
            NetEvent::TerminalCreated { session_id, id, result } => {
                let mut should_attach = false;
                s.right_dock.for_each_terminal_mut(|_, term| {
                    if term.id != id {
                        return;
                    }
                    match &result {
                        Ok(info) => {
                            term.apply_info(info);
                            should_attach = true;
                        }
                        Err(e) => {
                            term.state = "failed".to_string();
                            term.error = Some(e.clone());
                        }
                    }
                });
                if should_attach {
                    s.send(Cmd::TerminalAttach { session_id, id });
                }
            }
            NetEvent::TerminalFrame { id, frame } => {
                s.handle_terminal_frame(&id, frame);
            }
            NetEvent::TerminalWriteError { id, error } => {
                s.right_dock.for_each_terminal_mut(|_, term| {
                    if term.id == id {
                        if error.contains("control-unavailable") || error.contains("read-only") {
                            term.set_writable(false);
                        } else {
                            term.error = Some(error.clone());
                        }
                    }
                });
            }
            NetEvent::TerminalClosed { id, result } => {
                if let Err(e) = &result {
                    show_toast(s, format!("终端未能结束：{e}"));
                } else {
                    s.right_dock.for_each_terminal_mut(|_, term| {
                        if term.id == id {
                            term.state = "exited".to_string();
                        }
                    });
                }
            }
            NetEvent::SubagentFollowItem { subagent_id, value } => {
                s.right_dock.for_each_subagent_mut(|sub| {
                    if sub.child_id == subagent_id {
                        sub.loading = false;
                        sub.error = None;
                        sub.timeline.fold(&value);
                    }
                });
            }
            NetEvent::SubagentFollowError { subagent_id, error } => {
                s.right_dock.for_each_subagent_mut(|sub| {
                    if sub.child_id == subagent_id {
                        sub.loading = false;
                        sub.error = Some(error.clone());
                    }
                });
            }
            NetEvent::SubagentActionResult { child_id, result } => {
                if let Err(e) = result {
                    let msg = if i18n::is_en(&s.locale) {
                        format!("Subagent action failed ({child_id}): {e}")
                    } else {
                        format!("子代理操作失败 ({child_id}): {e}")
                    };
                    show_toast(s, msg);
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
                        s.pending_scroll_turn = None;
                    } else if records.is_empty() {
                        // 空页防死循环：视为没有更多。
                        eprintln!("[dsh-shell] ui: page empty — pagination exhausted");
                        s.page_exhausted = true;
                        s.timeline.has_more = false;
                        s.pending_scroll_turn = None;
                    } else {
                        s.timeline.prepend_page(&records, has_more);
                        let anchor = s.page_anchor.take();
                        let mut jumped = false;
                        if let Some((target_turn, target_seq)) = s.pending_scroll_turn {
                            if let Some(row) = s
                                .timeline
                                .rows
                                .iter()
                                .find(|r| r.turn == Some(target_turn) || (target_seq > 0 && r.seq == Some(target_seq)))
                            {
                                let rid = row.id;
                                s.pending_scroll_turn = None;
                                tx.scroll_into_view(format!("tl-{rid}"));
                                jumped = true;
                            } else if s.timeline.oldest_seq.is_some_and(|o| target_seq > 0 && o <= target_seq)
                                || !s.timeline.has_more
                            {
                                s.pending_scroll_turn = None;
                            }
                        }
                        if !jumped && let Some(anchor) = anchor {
                            tx.keep_on_screen(format!("tl-{anchor}"));
                        }
                    }
                    s.page_loading = false;
                    if s.pending_scroll_turn.is_some() {
                        s.load_older();
                    }
                }
            }
            NetEvent::PageError { session_id, error } => {
                if s.selected.as_deref() == Some(session_id.as_str()) {
                    eprintln!("[dsh-shell] ui: page error: {error}");
                    s.page_loading = false;
                    s.pending_scroll_turn = None;
                    show_toast(s, format!("加载更早消息失败：{error}"));
                }
            }
            NetEvent::Error(e) => {
                s.timeline.push(RowKind::Error, e);
            }
            NetEvent::HostRestarting => {
                eprintln!("[dsh-shell] ui: host restarting");
                if let Conn::Ready(p) = s.conn {
                    s.conn = Conn::Reconnecting(p);
                }
                s.waterfalls.clear();
                s.question_cards.clear();
                s.timeline.push(RowKind::Log, "host 进程已退出 — 自动重启中…");
            }
            NetEvent::HostRestarted { port, web_url } => {
                eprintln!("[dsh-shell] ui: host restarted port={port}");
                s.conn = Conn::Reconnecting(port);
                s.right_dock.host_origin = Some(format!("http://127.0.0.1:{port}"));
                // 重生后 port/token 双变——旧 URL 已死，必须替换（浏览器里的旧页面会 401）。
                s.web_url = Some(web_url);
                s.timeline.push(RowKind::Log, format!("host 已重启（端口 {port}）— 重连中…"));
            }
            NetEvent::ModelCatalog(c) => {
                eprintln!("[dsh-shell] ui: catalog {} groups default {:?}", c.groups.len(), c.default_spec);
                s.catalog_error = None;
                s.catalog = Some(c);
                s.refresh_meter_quota(false);
                save_startup_cache_async(s);
            }
            NetEvent::ModelCatalogError(e) => {
                s.catalog_error = Some(e);
            }
            NetEvent::RunningAccountTasks(has) => {
                s.sign_out_has_running_tasks = Some(has);
            }
            NetEvent::ModelSelected { session_id, result } => {
                if let Err(e) = result {
                    if is_writer_held(&e) {
                        let msg = session_in_use_msg(&s.locale);
                        show_toast(s, msg);
                    } else {
                        let msg = if i18n::is_en(&s.locale) {
                            format!("Failed to select model ({session_id}): {e}")
                        } else {
                            format!("selectModel 失败（{session_id}）: {e}")
                        };
                        s.timeline.push(RowKind::Error, msg);
                    }
                } else {
                    s.refresh_meter_quota(true);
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
                if s.pending_archive_toast
                    .as_ref()
                    .is_some_and(|id| s.archived.contains(id))
                {
                    let stopped = s.pending_archive_stopped;
                    s.pending_archive_stopped = false;
                    s.archive_toast = s.pending_archive_toast.take().map(|id| (id, stopped, clock + 6.0));
                }
            }
            NetEvent::Workspaces(ws) => {
                s.workspaces = ws;
                s.workspaces_ready = true;
                expand_current_group_once(s);
                save_startup_cache_async(s);
            }
            NetEvent::WorkspaceDeleteResult { workspace_id, result } => {
                if s.delete_workspace.as_ref().is_some_and(|(id, _)| id == &workspace_id) {
                    s.delete_workspace_pending = false;
                    match result {
                        Ok(()) => {
                            s.delete_workspace = None;
                            s.delete_workspace_error = None;
                        }
                        Err(e) => s.delete_workspace_error = Some(e),
                    }
                }
            }
            NetEvent::AccountProfile { name, contact, balance, avatar_url } => {
                s.account_name = name;
                s.account_contact = contact;
                s.account_balance = balance;
                let is_http = avatar_url.starts_with("https://") || avatar_url.starts_with("http://");
                if s.account_avatar_url != avatar_url {
                    s.account_avatar_url = avatar_url.clone();
                    s.account_avatar_img = None;
                    s.account_avatar_landed = false;
                    if is_http {
                        s.send(Cmd::FetchRemoteImage { url: avatar_url });
                    }
                } else if is_http && s.account_avatar_img.is_none() {
                    s.send(Cmd::FetchRemoteImage { url: avatar_url });
                }
                save_startup_cache_async(s);
            }
            NetEvent::PinnedSessions(ids) => {
                s.pinned = ids;
                save_startup_cache_async(s);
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
                    s.search_loading = false;
                    match result {
                        Ok((items, has_more)) => {
                            s.search_has_more = has_more;
                            s.search_results = Some((query, items));
                        }
                        Err(e) => {
                            s.search_has_more = false;
                            let msg = if i18n::is_en(&s.locale) {
                                format!("Search failed: {e}")
                            } else {
                                format!("搜索失败：{e}")
                            };
                            s.timeline.push(RowKind::Log, msg);
                        }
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
            // catalog_requested 已纳入保证）；若仅因 writer-held 失败则允许外部释放后重试。
            match result {
                Ok(cmds) => {
                    s.command_catalogs.insert(session_id, cmds);
                }
                Err(ref e) if is_writer_held(e) => {
                    s.catalog_requested.remove(&session_id);
                }
                Err(_) => {}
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
                        if is_writer_held(&e) {
                            let msg = session_in_use_msg(&s.locale);
                            show_toast(s, msg);
                        } else {
                            s.timeline.push(RowKind::Error, format!("命令执行失败: {e}"));
                        }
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
                    if !info.origin.is_empty() {
                        x.origin = info.origin.clone();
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
                    let was_running = x.running;
                    let sess_title = x.title.clone();
                    x.running = running;
                    if running {
                        s.unread_done.remove(&session_id);
                    } else if was_running {
                        if s.selected.as_deref() != Some(session_id.as_str()) {
                            s.unread_done.insert(session_id.clone());
                        }
                        if !rune::is_headless() && !rune_notify::app_focused() {
                            let body = if sess_title.trim().is_empty() {
                                "对话回复已完成".to_string()
                            } else {
                                format!("「{}」回复已完成", sess_title.trim())
                            };
                            let n = rune_notify::Notification::new(
                                format!("done-{session_id}"),
                                "DeepSeek Harness · 回复已完成",
                            )
                            .body(body);
                            let _ = rune_notify::post(&n);
                        }
                    }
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
            NetEvent::SettingsLoaded(res) => match res {
                Ok(snap) => s.apply_settings_snapshot(snap),
                Err(e) => {
                    s.settings_ui.loading = false;
                    s.settings_ui.error = Some(e);
                }
            },
            NetEvent::SettingsMutated { ns, result } => {
                let en = i18n::is_en(&s.locale);
                match result {
                    Ok(view) => {
                        if ns == "permission"
                            && let Some(p) = view.value.get("defaultPreset").and_then(serde_json::Value::as_str)
                            && !p.is_empty()
                        {
                            s.default_permission = p.to_string();
                        }
                        if ns == "ui-settings"
                            && let Some(enabled) = view
                                .user
                                .as_ref()
                                .and_then(|u| u.get("enabled"))
                                .and_then(serde_json::Value::as_bool)
                        {
                            s.developer_tools = enabled;
                        }
                        s.apply_mutated_namespace(view);
                        let ok_msg = if en {
                            format!("Saved {ns} settings")
                        } else {
                            format!("已保存 {ns} 配置")
                        };
                        s.settings_ui.status_notice = Some(ok_msg.clone());
                        if s.view_plugins {
                            s.plugins_ui.notice = Some(Ok(ok_msg));
                        }
                        if ns == "llm" || ns.starts_with("llm-") || ns.contains("model") || ns.contains("provider") {
                            s.send(Cmd::ListConfigurableProviders);
                            s.send(Cmd::RefreshCatalog);
                        }
                        if ns.contains("preset") || ns.contains("agent") {
                            s.send(Cmd::FetchAgentPresets);
                        }
                    }
                    Err(e) => {
                        let err_msg = if en {
                            format!("Save failed ({ns}): {e}")
                        } else {
                            format!("保存失败（{ns}）：{e}")
                        };
                        s.settings_ui.status_notice = Some(err_msg.clone());
                        if s.view_plugins {
                            s.plugins_ui.notice = Some(Err(err_msg));
                        }
                        s.send(Cmd::FetchSettings);
                    }
                }
            }
            NetEvent::SettingsDocOpened(res) => {
                let en = i18n::is_en(&s.locale);
                s.settings_ui.status_notice = Some(match res {
                    Ok(()) => if en {
                        "Opened settings.json in default editor".to_string()
                    } else {
                        "已在默认编辑器中打开 settings.json".to_string()
                    },
                    Err(e) => if en {
                        format!("Failed to open settings file: {e}")
                    } else {
                        format!("打开配置文件失败：{e}")
                    },
                });
            }
            NetEvent::CredentialsLoaded(res) => match res {
                Ok(map) => s.settings_ui.credentials.extend(map),
                Err(e) => {
                    s.settings_ui.status_notice = Some(if i18n::is_en(&s.locale) {
                        format!("Failed to read credential status: {e}")
                    } else {
                        format!("读取密钥状态失败：{e}")
                    });
                }
            },
            NetEvent::CredentialUpdated { cred_ref, result } => {
                let en = i18n::is_en(&s.locale);
                match result {
                    Ok(()) => {
                        let msg = if en {
                            format!("Updated credential: {cred_ref}")
                        } else {
                            format!("已更新密钥凭据：{cred_ref}")
                        };
                        s.settings_ui.status_notice = Some(msg.clone());
                        if s.view_plugins {
                            s.plugins_ui.notice = Some(Ok(msg));
                        }
                        s.send(Cmd::DescribeCredentials { refs: vec![cred_ref] });
                        s.send(Cmd::ListConfigurableProviders);
                        s.send(Cmd::RefreshCatalog);
                    }
                    Err(e) => {
                        let msg = if en {
                            format!("Failed to update credential ({cred_ref}): {e}")
                        } else {
                            format!("更新密钥失败（{cred_ref}）：{e}")
                        };
                        s.settings_ui.status_notice = Some(msg.clone());
                        if s.view_plugins {
                            s.plugins_ui.notice = Some(Err(msg));
                        }
                    }
                }
            }
            NetEvent::ConfigurableProviders(res) => {
                if let Ok(list) = res {
                    s.settings_ui.configurable_providers = list;
                    s.sync_provider_drafts();
                }
            }
            NetEvent::ModelsDiscovered { settings_ns: _, result } => {
                s.settings_ui.discovering = false;
                match result {
                    Ok(models) => {
                        if models.is_empty() {
                            s.settings_ui.discovered_models.clear();
                            s.settings_ui.discover_picker_open = false;
                            s.settings_ui.discover_err = Some(
                                if i18n::is_en(&s.locale) {
                                    "The provider listed no models. Add them by hand."
                                } else {
                                    "该提供商没有列出任何模型，请手动添加。"
                                }
                                .to_string(),
                            );
                        } else {
                            let target_rows = if s.settings_ui.discover_is_custom_new {
                                &s.settings_ui.custom_models
                            } else {
                                &s.settings_ui.edit_models
                            };
                            s.settings_ui.discover_picker_selected = target_rows
                                .iter()
                                .map(|m| m.id.text.trim().to_string())
                                .filter(|id| !id.is_empty())
                                .collect();
                            s.settings_ui.discovered_models = models;
                            s.settings_ui.discover_err = None;
                            s.settings_ui.discover_picker_search = TextEdit::default();
                            s.settings_ui.discover_keep_one_err = false;
                            s.settings_ui.discover_picker_open = true;
                        }
                    }
                    Err(e) => {
                        s.settings_ui.discovered_models.clear();
                        s.settings_ui.discover_picker_open = false;
                        s.settings_ui.discover_err = Some(e);
                    }
                }
            }
            NetEvent::AccountStateUpdated(res) => match res {
                Ok(st) => {
                    let was_signed_in = s
                        .settings_ui
                        .account_state
                        .as_ref()
                        .is_some_and(|p| p.status == "credential-stored");
                    if st.status != "credential-stored" {
                        s.account_name.clear();
                        s.account_contact.clear();
                        s.account_balance.clear();
                        s.account_avatar_url.clear();
                        s.account_avatar_img = None;
                        s.account_avatar_landed = false;
                    } else if !was_signed_in {
                        s.send(Cmd::FetchAccountState);
                        s.send(Cmd::RefreshCatalog);
                    }
                    let is_new_attempt = st.attempt_id.is_some()
                        && s.settings_ui.account_state.as_ref().and_then(|p| p.attempt_id.as_ref())
                            != st.attempt_id.as_ref();
                    if is_new_attempt
                        && st.attempt_phase.as_deref() == Some("waiting-browser")
                        && let Some(url) = st.authorize_url.as_deref()
                        && !url.is_empty()
                    {
                        open_in_browser(url);
                    }
                    s.settings_ui.account_state = Some(st);
                }
                Err(e) => {
                    s.settings_ui.status_notice = Some(if i18n::is_en(&s.locale) {
                        format!("Failed to read account status: {e}")
                    } else {
                        format!("读取账号状态失败：{e}")
                    });
                }
            },
            NetEvent::PluginsLoaded { bundles, plugins, inventory, registries, desktop_extra } => {
                let completed_seq = s.plugins_ui.plugins_fetch_seq;
                s.plugins_ui.loading = false;
                s.plugins_ui.plugins_fetching = false;
                pages::settle_toggles(&mut s.plugins_ui.pending_bundles, completed_seq);
                pages::settle_toggles(&mut s.plugins_ui.pending_plugins, completed_seq);
                s.plugins_ui.desktop_extra = desktop_extra;
                match bundles {
                    Ok(list) => {
                        if let Some(sel) = &s.plugins_ui.selected_bundle
                            && !list.iter().any(|b| &b.name == sel)
                        {
                            s.plugins_ui.selected_bundle = None;
                        }
                        s.plugins_ui.bundles = Some(list);
                        s.plugins_ui.error = None;
                    }
                    Err(e) => {
                        s.plugins_ui.error = Some(e);
                    }
                }
                if let Ok(list) = plugins {
                    s.plugins_ui.plugins = list;
                }
                if let Ok(inv) = inventory {
                    s.plugins_ui.inventory = Some(inv);
                }
                if let Ok(reg) = registries {
                    s.plugins_ui.registries = Some(reg);
                }
                if s.plugins_ui.plugins_fetch_queued {
                    s.plugins_ui.plugins_fetch_queued = false;
                    s.request_plugins_refresh();
                }
            }
            NetEvent::MeterQuota(q) => {
                s.meter_quota = q;
            }
            NetEvent::PluginTabsLoaded {
                meter_providers,
                meter_balances,
                remote_config,
                remote_status,
            } => {
                s.settings_ui.meter_providers = meter_providers;
                s.settings_ui.meter_balances = meter_balances;
                if let Some(rc) = &remote_config {
                    s.settings_ui.populate_remote_from_json(rc);
                }
                s.settings_ui.remote_config = remote_config;
                s.settings_ui.remote_status = remote_status;
            }
            NetEvent::MeterOpResult { ok, message } => {
                s.settings_ui.meter_op_msg = Some((ok, message));
                if ok {
                    s.send(Cmd::FetchPluginTabsData);
                }
            }
            NetEvent::MeterLoginPhase { family, phase, message } => {
                if phase == "bound" {
                    s.settings_ui.meter_op_msg = Some((true, if i18n::is_en(&s.locale) { "Bound".into() } else { "已绑定".into() }));
                    s.send(Cmd::FetchPluginTabsData);
                }
                s.settings_ui.meter_login_phases.insert(family, (phase, message));
            }
            NetEvent::RemoteOpResult { ok, message } => {
                s.settings_ui.remote_op_msg = Some((ok, message));
                s.settings_ui.remote_busy = false;
            }
            NetEvent::PluginOpDone { message } => {
                let localized = message
                    .map(|m| localize_net_status(&s.locale, m))
                    .map_err(|e| localize_net_status(&s.locale, e));
                s.plugins_ui.notice = Some(localized);
                s.request_plugins_refresh();
            }
            NetEvent::PluginToggleDone { is_bundle, target, message } => {
                let localized = message
                    .map(|m| localize_net_status(&s.locale, m))
                    .map_err(|e| localize_net_status(&s.locale, e));
                match &localized {
                    Ok(_) => {
                        s.plugins_ui.notice = Some(localized);
                        let seq = s.plugins_ui.plugins_fetch_seq;
                        if is_bundle {
                            pages::mark_toggle_confirming(&mut s.plugins_ui.pending_bundles, &target, seq);
                        } else {
                            pages::mark_toggle_confirming(&mut s.plugins_ui.pending_plugins, &target, seq);
                        }
                        s.request_plugins_refresh();
                    }
                    Err(err_msg) => {
                        if is_bundle {
                            s.plugins_ui.pending_bundles.remove(&target);
                        } else {
                            s.plugins_ui.pending_plugins.remove(&target);
                        }
                        show_toast(s, err_msg.clone());
                        s.plugins_ui.notice = Some(localized);
                    }
                }
            }
            NetEvent::PluginBundleUpdated { name, message } => {
                s.plugins_ui.updating_bundles.remove(&name);
                if message.is_ok() {
                    s.plugins_ui.bundle_versions.remove(&name);
                }
                let localized = message
                    .map(|m| localize_net_status(&s.locale, m))
                    .map_err(|e| localize_net_status(&s.locale, e));
                s.plugins_ui.notice = Some(localized);
                s.request_plugins_refresh();
            }
            NetEvent::PluginInspected(res) => {
                s.plugins_ui.inspecting = false;
                s.plugins_ui.inspect_result = Some(res);
            }
            NetEvent::PluginInstallFinished { request_id, result } => {
                if !s.plugins_ui.install_req_id.is_empty() && s.plugins_ui.install_req_id != request_id {
                    continue;
                }
                s.plugins_ui.installing = false;
                let ok = result.is_ok();
                s.plugins_ui.install_result = Some(result);
                if ok {
                    s.request_plugins_refresh();
                }
            }
            NetEvent::PluginManagerChanged => {
                let toggling = !s.plugins_ui.pending_bundles.is_empty() || !s.plugins_ui.pending_plugins.is_empty();
                if !toggling && (s.view_plugins || s.settings_open) {
                    s.request_plugins_refresh();
                }
            }
            NetEvent::SettingsDocumentChanged => {
                s.send(Cmd::FetchSettings);
            }
            NetEvent::BundleDetailLoaded { name, result } => {
                s.plugins_ui.bundle_detail_loading.remove(&name);
                s.plugins_ui.bundle_details.insert(name, result);
            }
            NetEvent::BundleVersionsLoaded { name, result } => {
                s.plugins_ui.bundle_version_loading.remove(&name);
                s.plugins_ui.bundle_versions.insert(name, result);
            }
            NetEvent::PluginMarketIndexesLoaded(res) => {
                s.plugins_ui.market_loading = false;
                match res {
                    Ok(list) => {
                        let valid_sel = s
                            .plugins_ui
                            .market_selected_url
                            .as_ref()
                            .is_some_and(|u| list.iter().any(|x| &x.url == u));
                        if !valid_sel {
                            s.plugins_ui.market_selected_url = list.first().map(|x| x.url.clone());
                        }
                        s.plugins_ui.market_indexes = list;
                        s.plugins_ui.market_error = None;
                        if let Some(url) = s.plugins_ui.market_selected_url.clone() {
                            s.plugins_ui.market_loading = true;
                            s.send(Cmd::SearchPluginMarket {
                                url,
                                text: s.plugins_ui.market_search_edit.text.clone(),
                                category: s.plugins_ui.market_category.clone(),
                            });
                        } else {
                            s.plugins_ui.market_results = None;
                        }
                    }
                    Err(e) => {
                        s.plugins_ui.market_error = Some(e);
                    }
                }
            }
            NetEvent::PluginMarketSearchLoaded { url, result } => {
                if s.plugins_ui.market_selected_url.as_deref() == Some(url.as_str()) {
                    s.plugins_ui.market_loading = false;
                    s.plugins_ui.market_results = Some(result);
                }
            }
            NetEvent::PluginMarketIndexesSaved(res) => {
                match res {
                    Ok(_) => {
                        s.plugins_ui.market_sources_open = false;
                        s.plugins_ui.market_error = None;
                        s.plugins_ui.market_loading = true;
                        s.send(Cmd::FetchPluginMarketIndexes);
                    }
                    Err(e) => {
                        s.plugins_ui.market_error = Some(e);
                    }
                }
            }
            NetEvent::SchedulesLoaded(res) => {
                s.schedule_ui.loading = false;
                match res {
                    Ok(list) => {
                        let keep_sel = s
                            .schedule_ui
                            .selected_id
                            .as_ref()
                            .is_some_and(|sid| list.iter().any(|it| &it.id == sid));
                        if !keep_sel {
                            s.schedule_ui.selected_id = list.first().map(|it| it.id.clone());
                        }
                        if s.view_schedules
                            && let Some(sel_id) = s.schedule_ui.selected_id.clone()
                            && let Some(it) = list.iter().find(|x| x.id == sel_id)
                        {
                            s.schedule_ui.history_loading.insert(it.id.clone());
                            s.schedule_ui.history_errors.remove(&it.id);
                            s.send(Cmd::FetchScheduleHistory {
                                session_id: it.session_id.clone(),
                                id: it.id.clone(),
                                limit: 20,
                                before: None,
                                append: false,
                            });
                        }
                        s.schedule_ui.items = Some(list);
                        s.schedule_ui.error = None;
                    }
                    Err(e) => {
                        s.schedule_ui.error = Some(e);
                    }
                }
            }
            NetEvent::ScheduleHistoryLoaded { id, append, result } => {
                s.schedule_ui.history_loading.remove(&id);
                match result {
                    Ok(page) => {
                        if append && let Some(prev) = s.schedule_ui.history.get_mut(&id) {
                            for rec in page.records {
                                let dup = prev.records.iter().any(|r| {
                                    r.message_id == rec.message_id
                                        && r.scheduled_at == rec.scheduled_at
                                        && r.delivered_at == rec.delivered_at
                                });
                                if !dup {
                                    prev.records.push(rec);
                                }
                            }
                            prev.earlier_unavailable = page.earlier_unavailable;
                            prev.earlier_pruned = page.earlier_pruned;
                            prev.retention_days = page.retention_days;
                            prev.retention_records = page.retention_records;
                            prev.next_before = page.next_before;
                        } else {
                            s.schedule_ui.history.insert(id.clone(), page);
                        }
                        s.schedule_ui.history_errors.remove(&id);
                    }
                    Err(e) => {
                        s.schedule_ui.history_errors.insert(id, e);
                    }
                }
            }
            NetEvent::ScheduleMutated { id, result } => {
                let ok = result.is_ok();
                let localized = result
                    .map(|m| localize_net_status(&s.locale, m))
                    .map_err(|e| localize_net_status(&s.locale, e));
                s.schedule_ui.edit_saving = false;
                if let Err(err) = &localized
                    && s.schedule_ui.editing
                {
                    s.schedule_ui.edit_error = Some(err.clone());
                }
                s.schedule_ui.notice = Some(localized);
                if ok {
                    s.schedule_ui.editing = false;
                    s.schedule_ui.edit_error = None;
                    s.schedule_ui.delete_confirm_id = None;
                    s.send(Cmd::FetchSchedules);
                    if s.schedule_ui.selected_id.as_deref() == Some(id.as_str())
                        && let Some(sess_id) = s
                            .schedule_ui
                            .items
                            .as_ref()
                            .and_then(|v| v.iter().find(|x| x.id == id))
                            .map(|x| x.session_id.clone())
                    {
                        s.send(Cmd::FetchScheduleHistory {
                            session_id: sess_id,
                            id,
                            limit: 20,
                            before: None,
                            append: false,
                        });
                    }
                }
            }
            NetEvent::ScheduleChanged => {
                if s.view_schedules {
                    s.send(Cmd::FetchSchedules);
                }
            }
            NetEvent::SchedulesCleared(res) => {
                s.schedule_ui.clear_ended_confirm = false;
                match res {
                    Ok(n) => {
                        let msg = if i18n::is_en(&s.locale) {
                            format!("Cleared {n} ended schedules")
                        } else {
                            format!("已清除 {n} 个已结束任务")
                        };
                        s.schedule_ui.notice = Some(Ok(msg));
                        s.send(Cmd::FetchSchedules);
                    }
                    Err(e) => {
                        s.schedule_ui.notice = Some(Err(localize_net_status(&s.locale, e)));
                    }
                }
            }
            NetEvent::DirPickerListed(res) => {
                s.dir_picker.loading = false;
                s.dir_picker.preview_loading = false;
                match res {
                    Ok(listing) => {
                        s.dir_picker.selected_path = listing.path.clone();
                        s.dir_picker.listing = Some(listing);
                        s.dir_picker.error = None;
                    }
                    Err(e) => {
                        s.dir_picker.error = Some(localize_net_status(&s.locale, e));
                    }
                }
            }
            NetEvent::DirPickerPreviewLoaded { path, result } => {
                s.dir_picker.preview_loading = false;
                if s.dir_picker.selected_path == path {
                    match result {
                        Ok(entries) => {
                            s.dir_picker.preview_children = Some((path, entries));
                        }
                        Err(_) => {
                            s.dir_picker.preview_children = None;
                        }
                    }
                }
            }
            NetEvent::DirPickerCreated(res) => match res {
                Ok(path) => {
                    s.dir_picker.creating_folder = false;
                    s.dir_picker.loading = true;
                    s.dir_picker.error = None;
                    s.send(Cmd::DirPickerList { path: Some(path) });
                }
                Err(e) => {
                    s.dir_picker.error = Some(localize_net_status(&s.locale, e));
                }
            },
            NetEvent::AgentPresetDetail { preset_id, result } => {
                s.settings_ui.preset_loading.remove(&preset_id);
                s.settings_ui.preset_details.insert(preset_id, result);
            }
            NetEvent::LlmProvidersLoaded(res) => {
                if let Ok(list) = res {
                    s.settings_ui.llm_providers = list;
                }
            }
            NetEvent::SessionAttachmentLoaded { session_id, attachment_id, result } => {
                let key = format!("{session_id}:{attachment_id}");
                s.attachment_loading.remove(&key);
                match result {
                    Ok((_, bytes)) => {
                        if let Ok(img) = image::load_from_memory(&bytes) {
                            let rgba = img.to_rgba8();
                            let (w, h) = rgba.dimensions();
                            let px = rune::Pixels::new();
                            px.set(w, h, rgba.into_raw());
                            s.attachment_pixels.insert(key, (px, (w, h), bytes.len()));
                        } else {
                            s.attachment_errors.insert(key);
                        }
                    }
                    Err(_) => {
                        s.attachment_errors.insert(key);
                    }
                }
            }
        }
    }

    // 历史图片附件懒加载：首次在 timeline 中见到未缓存的 attachmentId 时发起读取
    // （覆盖用户消息图片、助手图片块及 read_image 等工具结果图片）。
    if let Some(sid) = s.selected.clone() {
        let mut to_fetch = Vec::new();
        for r in &s.timeline.rows {
            if matches!(r.kind, RowKind::User | RowKind::Assistant) {
                for att in &r.attachments {
                    if att.kind != "image" {
                        continue;
                    }
                    if let Some(aid) = att.attachment_id.as_deref().filter(|a| !a.is_empty()) {
                        let key = format!("{sid}:{aid}");
                        if !s.attachment_pixels.contains_key(&key)
                            && !s.attachment_loading.contains(&key)
                            && !s.attachment_errors.contains(&key)
                        {
                            to_fetch.push((key, aid.to_string()));
                        }
                    }
                }
            }
            if let Some(ti) = &r.tool {
                for att in &ti.result_images {
                    if att.kind != "image" {
                        continue;
                    }
                    if let Some(aid) = att.attachment_id.as_deref().filter(|a| !a.is_empty()) {
                        let key = format!("{sid}:{aid}");
                        if !s.attachment_pixels.contains_key(&key)
                            && !s.attachment_loading.contains(&key)
                            && !s.attachment_errors.contains(&key)
                        {
                            to_fetch.push((key, aid.to_string()));
                        }
                    }
                }
            }
        }
        for (key, aid) in to_fetch {
            s.attachment_loading.insert(key);
            s.send(Cmd::ReadSessionAttachment {
                session_id: sid.clone(),
                attachment_id: aid,
            });
        }
        // 自动预拉取本会话内有编辑的变更文件摘要，避免用户必须先点开才看到文件数与增删行数。
        let cf_seqs: Vec<u64> = s
            .timeline
            .rows
            .iter()
            .filter(|r| r.kind == RowKind::ChangedFiles)
            .filter_map(|r| r.changed_files.map(|cf| cf.seq))
            .filter(|seq| !s.changes_summaries.contains_key(seq) && !s.changes_loading.contains(seq))
            .collect();
        for seq in cf_seqs {
            s.changes_loading.insert(seq);
            s.send(Cmd::FetchChangesSummary {
                session_id: sid.clone(),
                seq,
            });
        }
        // 助手 Markdown 内嵌本地/data-URI/远程图片懒解码与加载。
        let mut md_data_uris: Vec<(String, String)> = Vec::new();
        let mut md_local_imgs: Vec<String> = Vec::new();
        let mut md_remote_imgs: Vec<String> = Vec::new();
        for r in &s.timeline.rows {
            if r.kind != RowKind::Assistant && r.kind != RowKind::Reasoning {
                continue;
            }
            for src in extract_md_image_srcs(&r.text) {
                if s.md_image_cache.contains_key(&src)
                    || s.md_image_loading.contains(&src)
                    || s.md_image_errors.contains(&src)
                {
                    continue;
                }
                let lower = src.to_ascii_lowercase();
                if lower.starts_with("data:image/") {
                    if let Some((_, b64)) = src.split_once(";base64,") {
                        let b64_owned = b64.to_string();
                        md_data_uris.push((src, b64_owned));
                    } else {
                        s.md_image_errors.insert(src);
                    }
                } else if lower.starts_with("http://") || lower.starts_with("https://") {
                    md_remote_imgs.push(src);
                } else {
                    md_local_imgs.push(src);
                }
            }
        }
        if let Some(dock) = s.right_dock.sessions.get(&sid) {
            for pane in &dock.panes {
                for tab in &pane.tabs {
                    if let right_sidebar::DockPanelKind::DocumentPreview(doc) = &tab.panel
                        && doc.viewer == files_panel::DocViewerKind::Markdown
                        && !doc.source_mode
                        && !doc.text_content.is_empty()
                    {
                        let resolved_md = files_panel::resolve_md_relative_images(&doc.path, &doc.text_content);
                        for src in extract_md_image_srcs(&resolved_md) {
                            if s.md_image_cache.contains_key(&src)
                                || s.md_image_loading.contains(&src)
                                || s.md_image_errors.contains(&src)
                            {
                                continue;
                            }
                            let lower = src.to_ascii_lowercase();
                            if lower.starts_with("data:image/") {
                                if let Some((_, b64)) = src.split_once(";base64,") {
                                    let b64_owned = b64.to_string();
                                    md_data_uris.push((src, b64_owned));
                                } else {
                                    s.md_image_errors.insert(src);
                                }
                            } else if lower.starts_with("http://") || lower.starts_with("https://") {
                                md_remote_imgs.push(src);
                            } else {
                                md_local_imgs.push(src);
                            }
                        }
                    }
                }
            }
        }
        for (src, b64) in md_data_uris {
            if let Some(bytes) = base64_decode(&b64)
                && let Some(img) = s.image_cache.as_ref().map(|c| c.load(bytes))
            {
                s.md_image_landed.remove(&src);
                s.md_image_cache.insert(src, img);
            } else {
                s.md_image_errors.insert(src);
            }
        }
        for path in md_local_imgs {
            if s.md_image_loading.insert(path.clone()) {
                s.send(Cmd::WorkspaceFilesReadBytes {
                    session_id: sid.clone(),
                    path,
                });
            }
        }
        for url in md_remote_imgs {
            if s.md_image_loading.insert(url.clone()) {
                s.send(Cmd::FetchRemoteImage { url });
            }
        }
    }

    // 会话内 Ctrl+F 搜索同步、折叠自动展开与滚动跳转。
    if s.chat_find_open {
        let q = s.chat_find_edit.text.trim().to_lowercase();
        let text_bytes: usize = s
            .timeline
            .rows
            .iter()
            .map(|r| {
                r.text.len()
                    + r.tool.as_ref().map_or(0, |ti| {
                        ti.args_full.len()
                            + ti.result_full.as_ref().map_or(0, |(t, _)| t.len())
                            + ti.sub_calls.len() * 16
                    })
            })
            .sum();
        let row_sig = format!("{}|{}|{}", q, s.timeline.rows.len(), text_bytes);
        if row_sig != s.chat_find_last_query {
            s.chat_find_last_query = row_sig;
            if q.is_empty() {
                s.chat_find_matches.clear();
                s.chat_find_idx = 0;
            } else {
                let prev_rid = s.chat_find_matches.get(s.chat_find_idx).copied();
                let matches: Vec<u64> = s
                    .timeline
                    .rows
                    .iter()
                    .filter(|r| row_matches_find(r, &q))
                    .map(|r| r.id)
                    .collect();
                s.chat_find_matches = matches;
                if let Some(pr) = prev_rid
                    && let Some(pos) = s.chat_find_matches.iter().position(|&id| id == pr)
                {
                    s.chat_find_idx = pos;
                } else {
                    s.chat_find_idx = 0;
                    s.focus_chat_find_match(0);
                }
            }
            changed = true;
        }
    }
    if let Some(rid) = s.pending_scroll_row.take() {
        tx.scroll_into_view(format!("tl-{rid}"));
    }
    if let Some(eid) = s.pending_traj_scroll.take() {
        tx.scroll_into_view(format!("traj-row-{eid}"));
    }
    if let Some(fkey) = s.pending_focus_key.take() {
        tx.focus(&fkey, true);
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

    if let Some(due) = s.search_debounce_due {
        if clock >= due {
            s.search_debounce_due = None;
            let q = s.search_edit.text.trim().to_string();
            if q.is_empty() {
                s.search_results = None;
                s.search_loading = false;
                s.search_has_more = false;
            } else {
                s.search_loading = true;
                s.search_has_more = false;
                s.send(Cmd::SearchSessions { query: q });
            }
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(((due - clock) * 1000.0).ceil().clamp(20.0, 200.0) as u64));
        }
    }

    if let Some((_, _, expires_at)) = &s.archive_toast {
        let exp = *expires_at;
        if clock >= exp {
            s.archive_toast = None;
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(((exp - clock) * 1000.0).ceil().clamp(100.0, 1000.0) as u64));
        }
    }

    if let Some((_, exp)) = &s.job_kill_armed {
        if clock >= *exp {
            s.job_kill_armed = None;
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(((*exp - clock) * 1000.0).ceil().clamp(100.0, 1000.0) as u64));
        }
    }

    if let Some(arm_at) = s.esc_stop_armed_at
        && clock >= arm_at + 0.5
    {
        s.esc_stop_armed_at = None;
        changed = true;
    }

    if let Some((_, exp)) = &s.toast_msg {
        let exp = *exp;
        if clock >= exp {
            s.toast_msg = None;
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(((exp - clock) * 1000.0).ceil().clamp(100.0, 1000.0) as u64));
        }
    }

    if let Some((_, exp)) = &s.copied_feedback {
        let exp = *exp;
        if clock >= exp {
            s.copied_feedback = None;
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(((exp - clock) * 1000.0).ceil().clamp(100.0, 1000.0) as u64));
        }
    }

    if changed {
        s.right_dock.for_each_doc_mut(|_, doc| {
            let _ = doc.sync_state(dark, dev_tools, &engine);
        });
    }

    changed
}

/// 设置持久化：`%APPDATA%/dsh-shell/settings.json`（Windows）或 `~/.config/dsh-shell/`。
/// 手写 JSON——单字段 schema，引入 serde derive 不值。
struct AppSettings {
    compat_enabled: bool,
    open_groups: std::collections::HashSet<String>,
    collapsed_groups: std::collections::HashSet<String>,
    group_by: WorkspaceGroupBy,
    order_by: SessionOrderBy,
    archived_filter: ArchivedFilter,
    sidebar_width: f32,
    right_sidebar_width: f32,
    right_sidebar_width_user: Option<f32>,
    content_width: f32,
    content_width_user: Option<f32>,
    manual_session_order: Vec<String>,
    manual_workspace_order: Vec<String>,
    open_in_app_choice: String,
    busy_enter_mode: String,
    theme_mode: String,
    font_size: f32,
    code_font_size: f32,
    terminal_font_size: f32,
    text_font_family: String,
    code_font_family: String,
    terminal_font_family: String,
    locale: String,
    transcript_view: String,
    collapse_timing: String,
    folded_replies: String,
    developer_tools: bool,
    link_opening: String,
    performance_usage: String,
    default_permission: String,
    custom_shortcuts: std::collections::HashMap<String, String>,
    pin_plugins_nav: bool,
    pin_schedules_nav: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            compat_enabled: true,
            open_groups: Default::default(),
            collapsed_groups: Default::default(),
            group_by: WorkspaceGroupBy::Workspace,
            order_by: SessionOrderBy::Updated,
            archived_filter: ArchivedFilter::Default,
            sidebar_width: 288.0,
            right_sidebar_width: 460.0,
            right_sidebar_width_user: None,
            content_width: 748.0,
            content_width_user: None,
            manual_session_order: Vec::new(),
            manual_workspace_order: Vec::new(),
            open_in_app_choice: String::new(),
            busy_enter_mode: "queue".to_string(),
            theme_mode: "system".to_string(),
            font_size: 14.0,
            code_font_size: 13.0,
            terminal_font_size: 13.0,
            text_font_family: String::new(),
            code_font_family: String::new(),
            terminal_font_family: String::new(),
            locale: "zh".to_string(),
            transcript_view: "standard".to_string(),
            collapse_timing: "completion".to_string(),
            folded_replies: "all".to_string(),
            developer_tools: true,
            link_opening: "sidebar".to_string(),
            performance_usage: "detailed".to_string(),
            default_permission: "workspace-write".to_string(),
            custom_shortcuts: Default::default(),
            pin_plugins_nav: true,
            pin_schedules_nav: true,
        }
    }
}

fn parse_app_settings_json(v: &serde_json::Value) -> AppSettings {
    let strings = |key: &str| -> std::collections::HashSet<String> {
        v.get(key)
            .and_then(serde_json::Value::as_array)
            .map(|a| a.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let string_vec = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(serde_json::Value::as_array)
            .map(|a| a.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let pick_enum = |key: &str, allowed: &[&str], def: &str| -> String {
        v.get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|s| allowed.contains(s))
            .unwrap_or(def)
            .to_string()
    };
    AppSettings {
        compat_enabled: v.get("compat_enabled").and_then(serde_json::Value::as_bool).unwrap_or(true),
        open_groups: strings("open_groups"),
        collapsed_groups: strings("collapsed_groups"),
        group_by: v
            .get("group_by")
            .and_then(serde_json::Value::as_str)
            .map(WorkspaceGroupBy::parse)
            .unwrap_or(WorkspaceGroupBy::Workspace),
        order_by: v
            .get("order_by")
            .and_then(serde_json::Value::as_str)
            .map(SessionOrderBy::parse)
            .unwrap_or(SessionOrderBy::Updated),
        archived_filter: v
            .get("archived_filter")
            .and_then(serde_json::Value::as_str)
            .map(ArchivedFilter::parse)
            .unwrap_or(ArchivedFilter::Default),
        sidebar_width: v
            .get("sidebar_width")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).clamp(264.0, 420.0))
            .unwrap_or(288.0),
        right_sidebar_width: v
            .get("right_sidebar_width")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).max(right_sidebar::RIGHT_MIN_W))
            .unwrap_or(460.0),
        right_sidebar_width_user: v
            .get("right_sidebar_width_user")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).max(right_sidebar::RIGHT_MIN_W)),
        content_width: v
            .get("content_width")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).max(640.0))
            .unwrap_or(748.0),
        content_width_user: v
            .get("content_width_user")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).max(640.0)),
        manual_session_order: string_vec("manual_session_order"),
        manual_workspace_order: string_vec("manual_workspace_order"),
        open_in_app_choice: v.get("open_in_app_choice").and_then(serde_json::Value::as_str).unwrap_or("").to_string(),
        busy_enter_mode: pick_enum("busy_enter_mode", &["queue", "steer"], "queue"),
        theme_mode: pick_enum("theme_mode", &["system", "light", "dark"], "system"),
        font_size: v
            .get("font_size")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).clamp(10.0, 22.0))
            .unwrap_or(14.0),
        code_font_size: v
            .get("code_font_size")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).clamp(10.0, 22.0))
            .unwrap_or(13.0),
        terminal_font_size: v
            .get("terminal_font_size")
            .and_then(serde_json::Value::as_f64)
            .map(|x| (x as f32).clamp(10.0, 22.0))
            .unwrap_or(13.0),
        text_font_family: v
            .get("text_font_family")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        code_font_family: v
            .get("code_font_family")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        terminal_font_family: v
            .get("terminal_font_family")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        locale: pick_enum("locale", &["zh", "en"], "zh"),
        transcript_view: pick_enum(
            "transcript_view",
            &["compact", "standard", "detailed", "verbose"],
            "standard",
        ),
        collapse_timing: pick_enum("collapse_timing", &["completion", "next-input"], "completion"),
        folded_replies: pick_enum("folded_replies", &["all", "final"], "all"),
        developer_tools: v.get("developer_tools").and_then(serde_json::Value::as_bool).unwrap_or(true),
        link_opening: match v.get("link_opening").and_then(serde_json::Value::as_str) {
            Some("browser") | Some("new-tab") => "browser".to_string(),
            _ => "sidebar".to_string(),
        },
        performance_usage: pick_enum("performance_usage", &["compact", "detailed"], "detailed"),
        default_permission: v
            .get("default_permission")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace-write")
            .to_string(),
        custom_shortcuts: v
            .get("custom_shortcuts")
            .and_then(serde_json::Value::as_object)
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, val)| {
                        val.as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| (k.clone(), s.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        pin_plugins_nav: v.get("pin_plugins_nav").and_then(serde_json::Value::as_bool).unwrap_or(true),
        pin_schedules_nav: v.get("pin_schedules_nav").and_then(serde_json::Value::as_bool).unwrap_or(true),
    }
}

fn settings_path() -> Option<std::path::PathBuf> {
    let base = std::env::var("APPDATA").map(std::path::PathBuf::from).ok()
        .or_else(|| std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".config")).ok())?;
    Some(base.join("dsh-shell").join("settings.json"))
}

fn load_settings() -> AppSettings {
    let Some(path) = settings_path() else { return AppSettings::default() };
    let Ok(text) = std::fs::read_to_string(&path) else { return AppSettings::default() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return AppSettings::default() };
    parse_app_settings_json(&v)
}

pub(crate) fn save_settings(s: &State) {
    let Some(path) = settings_path() else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut open: Vec<&String> = s.open_groups.iter().collect();
    let mut collapsed: Vec<&String> = s.collapsed_groups.iter().collect();
    open.sort();
    collapsed.sort();
    let v = json!({
        "compat_enabled": s.compat_enabled,
        "open_groups": open,
        "collapsed_groups": collapsed,
        "group_by": s.group_by.as_str(),
        "order_by": s.order_by.as_str(),
        "archived_filter": s.archived_filter.as_str(),
        "sidebar_width": s.sidebar_width.clamp(264.0, 420.0),
        "right_sidebar_width": s.right_dock.width.max(right_sidebar::RIGHT_MIN_W),
        "right_sidebar_width_user": s.right_dock.width_user.map(|w| w.max(right_sidebar::RIGHT_MIN_W)),
        "content_width": s.content_width.max(640.0),
        "content_width_user": s.content_width_user.map(|w| w.max(640.0)),
        "manual_session_order": s.manual_session_order,
        "manual_workspace_order": s.manual_workspace_order,
        "open_in_app_choice": s.open_in_app_choice,
        "busy_enter_mode": s.busy_enter_mode,
        "theme_mode": s.theme_mode,
        "font_size": s.font_size.clamp(10.0, 22.0),
        "code_font_size": s.code_font_size.clamp(10.0, 22.0),
        "terminal_font_size": s.terminal_font_size.clamp(10.0, 22.0),
        "text_font_family": s.text_font_family,
        "code_font_family": s.code_font_family,
        "terminal_font_family": s.terminal_font_family,
        "locale": s.locale,
        "transcript_view": s.transcript_view,
        "collapse_timing": s.collapse_timing,
        "folded_replies": s.folded_replies,
        "developer_tools": s.developer_tools,
        "link_opening": s.link_opening,
        "performance_usage": s.performance_usage,
        "default_permission": s.default_permission,
        "custom_shortcuts": s.custom_shortcuts,
        "pin_plugins_nav": s.pin_plugins_nav,
        "pin_schedules_nav": s.pin_schedules_nav,
    });
    if let Err(e) = std::fs::write(&path, v.to_string()) {
        eprintln!("[dsh-shell] settings 写入失败: {e}");
    }
}

fn startup_cache_path() -> Option<std::path::PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("APPDATA").map(std::path::PathBuf::from))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
    }?;
    Some(base.join("dsh-shell").join("startup-cache.json"))
}

fn startup_cache_allowed() -> bool {
    !rune::is_headless()
        && !smoke_enabled()
        && std::env::var_os("DSH_SHELL_FOLLOW").is_none()
        && std::env::var_os("DSH_HOME").is_none()
        && std::env::var("DSH_NO_CACHE").as_deref() != Ok("1")
        && !std::env::args().any(|a| a == "--snap" || a == "--smoke")
}

fn serialize_startup_cache_json(s: &State) -> serde_json::Value {
    let sessions: Vec<serde_json::Value> = s
        .sessions
        .iter()
        .take(80)
        .map(|si| {
            json!({
                "id": si.id,
                "title": si.title,
                "blank": si.blank,
                "cwd": si.cwd,
                "updated_at": si.updated_at,
                "parent_id": si.parent_id,
                "origin": si.origin,
            })
        })
        .collect();
    let workspaces: Vec<serde_json::Value> = s
        .workspaces
        .iter()
        .map(|w| {
            json!({
                "id": w.id,
                "path": w.path,
                "title": w.title,
                "session_ids": w.session_ids,
            })
        })
        .collect();
    let catalog = s.catalog.as_ref().map(|c| {
        let groups: Vec<serde_json::Value> = c
            .groups
            .iter()
            .map(|g| {
                let models: Vec<serde_json::Value> = g
                    .models
                    .iter()
                    .map(|m| {
                        let efforts: Vec<serde_json::Value> =
                            m.efforts.iter().map(|(id, name)| json!([id, name])).collect();
                        json!({
                            "id": m.id,
                            "name": m.name,
                            "efforts": efforts,
                            "default_effort": m.default_effort,
                        })
                    })
                    .collect();
                json!({
                    "id": g.id,
                    "name": g.name,
                    "models": models,
                })
            })
            .collect();
        json!({
            "default_spec": c.default_spec,
            "groups": groups,
        })
    });
    json!({
        "v": 1,
        "sessions": sessions,
        "workspaces": workspaces,
        "pinned": s.pinned,
        "account_name": s.account_name,
        "account_contact": s.account_contact,
        "account_balance": s.account_balance,
        "account_avatar_url": s.account_avatar_url,
        "catalog": catalog,
    })
}

fn apply_startup_cache_json(s: &mut State, v: &serde_json::Value) {
    if v.get("v").and_then(|x| x.as_u64()) != Some(1) {
        return;
    }
    if let Some(arr) = v.get("sessions").and_then(|x| x.as_array()) {
        s.sessions = arr
            .iter()
            .filter_map(|item| {
                Some(SessionInfo {
                    id: item.get("id")?.as_str()?.to_string(),
                    title: item.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    running: false,
                    blank: item.get("blank").and_then(|x| x.as_bool()).unwrap_or(false),
                    cwd: item.get("cwd").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    updated_at: item.get("updated_at").and_then(|x| x.as_u64()).unwrap_or(0),
                    parent_id: item.get("parent_id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    origin: item.get("origin").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                })
            })
            .collect();
    }
    if let Some(arr) = v.get("workspaces").and_then(|x| x.as_array()) {
        s.workspaces = arr
            .iter()
            .filter_map(|item| {
                Some(net::WorkspaceInfo {
                    id: item.get("id")?.as_str()?.to_string(),
                    path: item.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    title: item.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    session_ids: item
                        .get("session_ids")
                        .and_then(|x| x.as_array())
                        .map(|ids| ids.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
                        .unwrap_or_default(),
                })
            })
            .collect();
        if !s.workspaces.is_empty() {
            s.workspaces_ready = true;
        }
    }
    if let Some(arr) = v.get("pinned").and_then(|x| x.as_array()) {
        s.pinned = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
    }
    if let Some(name) = v.get("account_name").and_then(|x| x.as_str()) {
        s.account_name = name.to_string();
    }
    if let Some(contact) = v.get("account_contact").and_then(|x| x.as_str()) {
        s.account_contact = contact.to_string();
    }
    if let Some(balance) = v.get("account_balance").and_then(|x| x.as_str()) {
        s.account_balance = balance.to_string();
    }
    if let Some(url) = v.get("account_avatar_url").and_then(|x| x.as_str()) {
        s.account_avatar_url = url.to_string();
    }
    if let Some(cat) = v.get("catalog").filter(|x| x.is_object()) {
        let default_spec = cat.get("default_spec").and_then(|x| x.as_str()).map(str::to_string);
        let groups = cat
            .get("groups")
            .and_then(|x| x.as_array())
            .map(|gs| {
                gs.iter()
                    .filter_map(|g| {
                        let id = g.get("id")?.as_str()?.to_string();
                        let name = g.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string();
                        let models = g
                            .get("models")
                            .and_then(|x| x.as_array())
                            .map(|ms| {
                                ms.iter()
                                    .filter_map(|m| {
                                        let mid = m.get("id")?.as_str()?.to_string();
                                        let mname = m.get("name").and_then(|x| x.as_str()).unwrap_or(&mid).to_string();
                                        let efforts = m
                                            .get("efforts")
                                            .and_then(|x| x.as_array())
                                            .map(|es| {
                                                es.iter()
                                                    .filter_map(|pair| {
                                                        let a = pair.as_array()?;
                                                        Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string()))
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        let default_effort = m.get("default_effort").and_then(|x| x.as_str()).map(str::to_string);
                                        Some(net::CatalogModel { id: mid, name: mname, efforts, default_effort })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(net::CatalogGroup { id, name, models })
                    })
                    .collect()
            })
            .unwrap_or_default();
        s.catalog = Some(net::CatalogInfo { default_spec, groups });
    }
}

fn load_startup_cache(s: &mut State) {
    let Some(path) = startup_cache_path() else { return };
    let Ok(txt) = std::fs::read_to_string(&path) else { return };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
        apply_startup_cache_json(s, &v);
    }
}

fn save_startup_cache_async(s: &State) {
    if !startup_cache_allowed() {
        return;
    }
    let Some(path) = startup_cache_path() else { return };
    static LAST_WRITE: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    let gate = LAST_WRITE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut g) = gate.lock() {
        let now = std::time::Instant::now();
        if let Some(prev) = *g
            && now.duration_since(prev) < std::time::Duration::from_millis(800)
        {
            return;
        }
        *g = Some(now);
    }
    let payload = serialize_startup_cache_json(s).to_string();
    let _ = std::thread::Builder::new()
        .name("dsh-cache-save".into())
        .spawn(move || {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, payload).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        });
}

pub(crate) fn normalize_slash_command(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix('/')?;
    if body.is_empty() {
        return None;
    }
    let split = body.find(char::is_whitespace).unwrap_or(body.len());
    let tok = &body[..split];
    let rest = body[split..].trim().to_string();
    let canonical = match tok {
        "计划" => "plan".to_string(),
        "目标" => "goal".to_string(),
        "反馈" => "feedback".to_string(),
        "压缩" => "compact".to_string(),
        "权限" => "permission".to_string(),
        "导出" => "export".to_string(),
        "模型" => "model".to_string(),
        _ => {
            if tok
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && tok
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                tok.to_ascii_lowercase()
            } else {
                return None;
            }
        }
    };
    Some((canonical, rest))
}

/// 活动 @ token 检测：支持 `@path` 与未闭合的 `@"quoted path`。
pub(crate) fn active_at_token(text: &str) -> Option<String> {
    let mut prev_ws = true;
    let mut last_unclosed: Option<String> = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        if ch == '@' && prev_ws {
            let rest = &text[byte_idx + 1..];
            if let Some(after_q) = rest.strip_prefix('"') {
                if let Some(close_rel) = after_q.find('"') {
                    let close_byte = byte_idx + 2 + close_rel + 1;
                    while i < chars.len() && chars[i].0 < close_byte {
                        i += 1;
                    }
                    prev_ws = false;
                    continue;
                } else {
                    last_unclosed = Some(text[byte_idx..].to_string());
                    break;
                }
            } else if !rest.chars().any(char::is_whitespace) && !rest.contains('@') {
                last_unclosed = Some(text[byte_idx..].to_string());
                break;
            }
        }
        prev_ws = ch.is_whitespace();
        i += 1;
    }
    last_unclosed
}

/// 附件入库共享逻辑（+ picker 与拖拽同路径）：图片上限 20 张 / 20MB / 200MB 总计；目录转桌面 `@folder/` 引用。
pub(crate) fn attach_pending(s: &mut State, path: &std::path::Path) {
    let subagent_offline_or_locked = s.timeline.subagent_mode.is_some();
    if subagent_offline_or_locked {
        show_toast(
            s,
            i18n::tr(&s.locale, "当前子会话不支持附加文件", "Attachments are unavailable in this subagent view"),
        );
        return;
    }
    if path.is_dir() {
        let full = path.to_string_lossy().replace('\\', "/");
        let cwd = s.current_cwd().replace('\\', "/");
        let cwd_trimmed = cwd.trim_end_matches('/');
        let rel = if !cwd_trimmed.is_empty()
            && full
                .to_ascii_lowercase()
                .starts_with(&format!("{}/", cwd_trimmed.to_ascii_lowercase()))
        {
            full[cwd_trimmed.len() + 1..].to_string()
        } else {
            full
        };
        let mention = format_mention(&rel, true);
        let cur = s.input.text.clone();
        let next = if cur.is_empty() || cur.ends_with(char::is_whitespace) {
            format!("{cur}{mention} ")
        } else {
            format!("{cur} {mention} ")
        };
        let mut ed = TextEdit::default();
        ed.insert(&next);
        s.input = ed;
        s.at_token.clear();
        s.at_candidates.clear();
        s.session_ref_candidates.clear();
        return;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let image_mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Ok(bytes) = std::fs::read(path) {
        if let Some(mime) = image_mime {
            if bytes.len() > 20 * 1024 * 1024 {
                let msg = if i18n::is_en(&s.locale) {
                    format!("Image exceeds 20 MB: {}", path.display())
                } else {
                    format!("图片过大（>20MB）：{}", path.display())
                };
                show_toast(s, msg);
                return;
            }
            let size = image::load_from_memory(&bytes)
                .map(|img| (img.width(), img.height()))
                .unwrap_or((0, 0));
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("image.{ext}"));
            attach_image_with_meta(s, bytes, mime, name, size);
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file.bin".into());
        let local_id = s.next_upload_id;
        s.next_upload_id += 1;
        let raw_arc: std::sync::Arc<[u8]> = bytes.clone().into();
        let status = if let Some(sid) = s.selected.clone() {
            s.send(Cmd::UploadFileBinary {
                session_id: sid,
                local_id,
                name: name.clone(),
                bytes,
            });
            UploadStatus::Uploading
        } else {
            UploadStatus::PendingLocal
        };
        s.pending_uploads.push(PendingUpload {
            local_id,
            name,
            bytes: raw_arc,
            status,
        });
    }
}

pub(crate) fn attach_image(s: &mut State, png: Vec<u8>, size: (u32, u32)) {
    let idx = s.pending_images.len() + 1;
    attach_image_with_meta(s, png, "image/png", format!("paste-{idx}.png"), size);
}

pub(crate) fn attach_image_with_meta(
    s: &mut State,
    bytes: Vec<u8>,
    media_type: &str,
    name: String,
    size: (u32, u32),
) {
    if s.pending_images.len() >= 20 {
        show_toast(
            s,
            i18n::tr(&s.locale, "单次最多附加 20 张图片", "Up to 20 images per message"),
        );
        return;
    }
    if bytes.len() > 20 * 1024 * 1024 {
        show_toast(
            s,
            i18n::tr(&s.locale, "单张图片大小不能超过 20MB", "Single image cannot exceed 20 MB"),
        );
        return;
    }
    let total_bytes: usize = s.pending_images.iter().map(|i| i.data.len()).sum::<usize>() + bytes.len();
    if total_bytes > 200 * 1024 * 1024 {
        show_toast(
            s,
            i18n::tr(&s.locale, "图片总大小不能超过 200MB", "Total images cannot exceed 200 MB"),
        );
        return;
    }
    let data_arc: std::sync::Arc<[u8]> = bytes.into();
    let pixels = decode_thumb(&data_arc).unwrap_or_else(rune::Pixels::new);
    s.pending_images.push(PendingImage {
        data: data_arc,
        media_type: media_type.to_string(),
        name,
        size,
        pixels,
    });
}

/// mention 格式化（formatFileMention 规则实证）：目录补尾斜杠、含空格引号包裹。
pub(crate) fn format_mention(path: &str, is_dir: bool) -> String {
    let mut p = path.to_string();
    if is_dir && !p.ends_with('/') {
        p.push('/');
    }
    if p.contains(' ') { format!("@\"{p}\"") } else { format!("@{p}") }
}

fn cli_theme_override() -> Option<bool> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if let Some(val) = arg.strip_prefix("--theme=") {
            if val.eq_ignore_ascii_case("dark") {
                return Some(true);
            }
            if val.eq_ignore_ascii_case("light") {
                return Some(false);
            }
        } else if arg == "--theme" {
            if let Some(val) = args.next() {
                if val.eq_ignore_ascii_case("dark") {
                    return Some(true);
                }
                if val.eq_ignore_ascii_case("light") {
                    return Some(false);
                }
            }
        }
    }
    if let Ok(v) = std::env::var("DSH_SHELL_THEME") {
        if v.eq_ignore_ascii_case("dark") {
            return Some(true);
        }
        if v.eq_ignore_ascii_case("light") {
            return Some(false);
        }
    }
    None
}

/// Windows 系统主题检测：HKCU\…\Personalize\AppsUseLightTheme（rune 内部 titlebar
/// 同款真相源）。读失败/非 Windows 默认 dark（保守回归）。
pub(crate) fn detect_system_dark() -> bool {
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

pub(crate) fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            buf[len] = 64;
            len += 1;
        } else {
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            buf[len] = val;
            len += 1;
        }
        if len == 4 {
            if buf[0] >= 64 || buf[1] >= 64 {
                return None;
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if buf[2] < 64 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
                if buf[3] < 64 {
                    out.push((buf[2] << 6) | buf[3]);
                }
            }
            len = 0;
        }
    }
    Some(out)
}

fn extract_md_image_srcs(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i + 4 < bytes.len() {
        if bytes[i] == b'!' && bytes[i + 1] == b'[' {
            if let Some(close_br) = src[i + 2..].find("](") {
                let url_start = i + 2 + close_br + 2;
                if let Some(close_p) = src[url_start..].find(')') {
                    let raw = src[url_start..url_start + close_p].trim();
                    let url = if let Some(rest) = raw.strip_prefix('<') {
                        rest.split('>').next().unwrap_or(rest).trim()
                    } else {
                        raw.split_whitespace().next().unwrap_or("")
                    };
                    if !url.is_empty() && !out.iter().any(|x| x == url) {
                        out.push(url.to_string());
                    }
                    i = url_start + close_p + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// 待发送图片附件：原始编码字节 + MIME + 文件名 + 解码后的 Pixels 缩略图句柄。
pub(crate) struct PendingImage {
    pub(crate) data: std::sync::Arc<[u8]>,
    pub(crate) media_type: String,
    pub(crate) name: String,
    pub(crate) size: (u32, u32),
    pub(crate) pixels: rune::Pixels,
}

/// 图片字节 → Pixels 缩略图句柄；支持 PNG/JPEG/GIF/WebP 解码。
pub(crate) fn decode_thumb(bytes: &[u8]) -> Option<rune::Pixels> {
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let p = rune::Pixels::new();
    p.set(img.width(), img.height(), img.into_raw());
    Some(p)
}

pub(crate) fn show_toast(s: &mut State, msg: impl Into<String>) {
    s.toast_msg = Some((msg.into(), s.last_clock + 3.5));
}

fn is_writer_held(err: &str) -> bool {
    err.contains("session/writer-held")
}

fn session_in_use_msg(locale: &str) -> &'static str {
    crate::i18n::tr(
        locale,
        "当前会话已被占用，可能是其他正在运行的 DSH 导致的（如其他 dsh web、桌面端），请退出其他正在运行的 DSH 后重试。",
        "This session is already in use, possibly by another running DSH instance (such as dsh web or the desktop app). Quit other running DSH instances and try again.",
    )
}

pub(crate) fn localize_net_status(locale: &str, msg: String) -> String {
    if !i18n::is_en(locale) {
        return msg;
    }
    match msg.as_str() {
        "更改已保存，将在下次启动时生效" => {
            "Saved. Changes will take effect on next restart.".to_string()
        }
        "已保存，但当前被更高优先级配置覆盖" => {
            "Saved, but overridden by higher-priority settings.".to_string()
        }
        "操作未能应用" => "Change could not be applied.".to_string(),
        "操作已取消" => "Operation cancelled.".to_string(),
        "已更新插件开关" => "Plugin setting updated".to_string(),
        "已更新组件开关" => "Component setting updated".to_string(),
        "已取消安装" => "Installation cancelled".to_string(),
        "正在应用安装包，无法取消" => "Applying package, cannot cancel".to_string(),
        "安装任务已结束" => "Installation task ended".to_string(),
        "已卸载插件" => "Plugin uninstalled".to_string(),
        "规则未变更" => "Schedule unchanged".to_string(),
        "自动化任务已更新" => "Schedule updated".to_string(),
        "自动化任务已删除" => "Schedule deleted".to_string(),
        "请输入合法的文件夹名称" => "Please enter a valid folder name".to_string(),
        _ => {
            if let Some(rest) = msg.strip_prefix("删除失败：") {
                format!("Delete failed: {rest}")
            } else if let Some(rest) = msg.strip_prefix("创建文件夹失败：") {
                format!("Failed to create folder: {rest}")
            } else if let Some(rest) = msg.strip_prefix("无法读取目录 ") {
                format!("Cannot read directory {rest}")
            } else {
                msg
            }
        }
    }
}

pub(crate) fn open_reveal_path(path: &str) {
    if path.trim().is_empty() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let native = path.replace('/', "\\");
        let p = std::path::Path::new(&native);
        let r = if p.is_file() {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{native}"))
                .spawn()
        } else {
            std::process::Command::new("explorer.exe").arg(&native).spawn()
        };
        if let Err(e) = r {
            eprintln!("[dsh-shell] 打开文件管理器失败: {e}");
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub(crate) fn open_in_app_dispatch(s: &mut State, app_id: &str, path: Option<String>) {
    let target = path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| {
            let cwd = s.current_cwd();
            if !cwd.is_empty() {
                cwd
            } else {
                s.new_session_cwd.text.trim().to_string()
            }
        });
    if target.is_empty() {
        show_toast(s, "当前会话没有工作区目录");
        return;
    }
    if s.open_in_apps.iter().any(|a| a.id == app_id) {
        s.send(Cmd::OpenInApp {
            app_id: app_id.to_string(),
            path: target,
        });
    } else {
        open_reveal_path(&target);
    }
}

pub(crate) fn open_in_browser(url: &str) {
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

pub(crate) fn conn_label(s: &State) -> String {
    match &s.conn {
        Conn::Booting => i18n::tr(&s.locale, "连接 host 中…", "Connecting to host…").to_string(),
        Conn::Ready(_) => i18n::tr(&s.locale, "已连接", "Connected").to_string(),
        Conn::Reconnecting(_) => i18n::tr(&s.locale, "连接中断 · 自动重连中…", "Disconnected · Reconnecting…").to_string(),
        Conn::Failed(e) => {
            if i18n::is_en(&s.locale) {
                format!("Connection failed: {e}")
            } else {
                format!("连接失败: {e}")
            }
        }
    }
}

/// composer 历史召回（shell 语义改造的输入框安全版）：
/// - 触发门槛：输入框为空时 ↑ 才进召回——多行光标导航权不被劫持（核心冲突回避）；
/// - 进入后 ↑/↓ 自由走位（此刻输入框内容是历史条目，光标导航价值让位）；
/// - 进入瞬间草稿入 stash，↓ 越过最新条恢复草稿并退出召回；
/// - 返回 true = 键已消费。文本替换整体重置 TextEdit，光标落末尾（召回的自然位）。
pub(crate) fn history_key(s: &mut State, up: bool) -> bool {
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
pub(crate) fn commit_rename(s: &mut State, session_id: &str) {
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
pub(crate) fn commit_ws_rename(s: &mut State, workspace_id: &str) {
    let title = s.rename_edit.text.trim().to_string();
    s.renaming_ws = None;
    s.rename_edit = TextEdit::default();
    if title.is_empty() {
        return;
    }
    let dup = s.workspaces.iter().any(|w| {
        w.id != workspace_id
            && w.title.trim().eq_ignore_ascii_case(&title)
    });
    if dup {
        show_toast(
            s,
            i18n::tr(&s.locale, "工作区名称已存在", "Workspace name already exists"),
        );
        return;
    }
    s.send(Cmd::RenameWorkspace { workspace_id: workspace_id.to_string(), title });
}

/// 全局快捷键族：同时兼容桌面默认（Ctrl+N/B/K/O/,// 等）与右侧栏快捷键。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shortcut {
    NewSession,
    ToggleSidebar,
    ToggleRightSidebar,
    RenameSession,
    ForkSession,
    ArchiveSession,
    FocusGuide,
    SplitRightPane,
    ToggleRightFullscreen,
    CloseRightTab,
    RefreshRightTab,
    OpenWorkspaceFiles,
    NewTerminal,
    NewBrowser,
    FocusSearch,
    FindInChat,
    AddWorkspace,
    ToggleSettings,
    OpenExplorer,
    OpenShortcuts,
}

impl Shortcut {
    pub(crate) const ALL: [Shortcut; 20] = [
        Shortcut::NewSession,
        Shortcut::FocusSearch,
        Shortcut::FindInChat,
        Shortcut::RenameSession,
        Shortcut::ForkSession,
        Shortcut::ArchiveSession,
        Shortcut::ToggleSidebar,
        Shortcut::ToggleRightSidebar,
        Shortcut::FocusGuide,
        Shortcut::OpenExplorer,
        Shortcut::AddWorkspace,
        Shortcut::OpenWorkspaceFiles,
        Shortcut::NewTerminal,
        Shortcut::NewBrowser,
        Shortcut::SplitRightPane,
        Shortcut::ToggleRightFullscreen,
        Shortcut::CloseRightTab,
        Shortcut::RefreshRightTab,
        Shortcut::ToggleSettings,
        Shortcut::OpenShortcuts,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Shortcut::NewSession => "new_session",
            Shortcut::ToggleSidebar => "toggle_sidebar",
            Shortcut::ToggleRightSidebar => "toggle_right_sidebar",
            Shortcut::RenameSession => "rename_session",
            Shortcut::ForkSession => "fork_session",
            Shortcut::ArchiveSession => "archive_session",
            Shortcut::FocusGuide => "focus_guide",
            Shortcut::SplitRightPane => "split_right_pane",
            Shortcut::ToggleRightFullscreen => "toggle_right_fullscreen",
            Shortcut::CloseRightTab => "close_right_tab",
            Shortcut::RefreshRightTab => "refresh_right_tab",
            Shortcut::OpenWorkspaceFiles => "open_workspace_files",
            Shortcut::NewTerminal => "new_terminal",
            Shortcut::NewBrowser => "new_browser",
            Shortcut::FocusSearch => "focus_search",
            Shortcut::FindInChat => "find_in_chat",
            Shortcut::AddWorkspace => "add_workspace",
            Shortcut::ToggleSettings => "toggle_settings",
            Shortcut::OpenExplorer => "open_explorer",
            Shortcut::OpenShortcuts => "open_shortcuts",
        }
    }

    pub(crate) fn label_in(self, locale: &str) -> &'static str {
        let en = i18n::is_en(locale);
        match self {
            Shortcut::NewSession => if en { "New chat" } else { "新建会话" },
            Shortcut::ToggleSidebar => if en { "Toggle left sidebar" } else { "切换左侧栏" },
            Shortcut::ToggleRightSidebar => if en { "Toggle right sidebar" } else { "切换右侧栏" },
            Shortcut::RenameSession => if en { "Rename current chat" } else { "重命名当前会话" },
            Shortcut::ForkSession => if en { "Branch current chat" } else { "分叉当前会话" },
            Shortcut::ArchiveSession => if en { "Archive current chat" } else { "归档当前会话" },
            Shortcut::FocusGuide => if en { "Open Start panel" } else { "打开开始面板" },
            Shortcut::SplitRightPane => if en { "Split right sidebar" } else { "分栏预览右侧栏" },
            Shortcut::ToggleRightFullscreen => if en { "Toggle right sidebar fullscreen" } else { "右侧栏全屏切换" },
            Shortcut::CloseRightTab => if en { "Close right sidebar tab" } else { "关闭右侧栏标签" },
            Shortcut::RefreshRightTab => if en { "Refresh right sidebar tab" } else { "刷新右侧栏标签" },
            Shortcut::OpenWorkspaceFiles => if en { "Open workspace files" } else { "打开工作区文件" },
            Shortcut::NewTerminal => if en { "New terminal tab" } else { "新建终端标签" },
            Shortcut::NewBrowser => if en { "New browser tab" } else { "新建浏览器标签" },
            Shortcut::FocusSearch => if en { "Search chats" } else { "搜索会话" },
            Shortcut::FindInChat => if en { "Find in chat" } else { "会话内搜索" },
            Shortcut::AddWorkspace => if en { "Add workspace" } else { "添加工作区" },
            Shortcut::ToggleSettings => if en { "Open settings" } else { "打开设置" },
            Shortcut::OpenExplorer => if en { "Open in file manager" } else { "在资源管理器打开" },
            Shortcut::OpenShortcuts => if en { "Open keyboard shortcuts" } else { "打开快捷键" },
        }
    }

    pub(crate) fn default_chord(self) -> &'static str {
        match self {
            Shortcut::NewSession => "Ctrl+N",
            Shortcut::ToggleSidebar => "Ctrl+B",
            Shortcut::ToggleRightSidebar => "Ctrl+Alt+B",
            Shortcut::RenameSession => "Ctrl+Alt+G",
            Shortcut::ForkSession => "Ctrl+Alt+F",
            Shortcut::ArchiveSession => "Ctrl+Shift+A",
            Shortcut::FocusGuide => "Ctrl+Shift+G",
            Shortcut::SplitRightPane => "Ctrl+\\",
            Shortcut::ToggleRightFullscreen => "Ctrl+Alt+Enter",
            Shortcut::CloseRightTab => "Ctrl+W",
            Shortcut::RefreshRightTab => "Ctrl+R",
            Shortcut::OpenWorkspaceFiles => "Ctrl+P",
            Shortcut::NewTerminal => "Ctrl+`",
            Shortcut::NewBrowser => "Ctrl+T",
            Shortcut::FocusSearch => "Ctrl+K",
            Shortcut::FindInChat => "Ctrl+F",
            Shortcut::AddWorkspace => "Ctrl+O",
            Shortcut::ToggleSettings => "Ctrl+,",
            Shortcut::OpenExplorer => "Ctrl+Alt+O",
            Shortcut::OpenShortcuts => "Ctrl+/",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "new_session" => Some(Shortcut::NewSession),
            "toggle_sidebar" => Some(Shortcut::ToggleSidebar),
            "toggle_right_sidebar" => Some(Shortcut::ToggleRightSidebar),
            "rename_session" => Some(Shortcut::RenameSession),
            "fork_session" => Some(Shortcut::ForkSession),
            "archive_session" => Some(Shortcut::ArchiveSession),
            "focus_guide" => Some(Shortcut::FocusGuide),
            "split_right_pane" => Some(Shortcut::SplitRightPane),
            "toggle_right_fullscreen" => Some(Shortcut::ToggleRightFullscreen),
            "close_right_tab" => Some(Shortcut::CloseRightTab),
            "refresh_right_tab" => Some(Shortcut::RefreshRightTab),
            "open_workspace_files" => Some(Shortcut::OpenWorkspaceFiles),
            "new_terminal" => Some(Shortcut::NewTerminal),
            "new_browser" => Some(Shortcut::NewBrowser),
            "focus_search" => Some(Shortcut::FocusSearch),
            "find_in_chat" => Some(Shortcut::FindInChat),
            "add_workspace" => Some(Shortcut::AddWorkspace),
            "toggle_settings" => Some(Shortcut::ToggleSettings),
            "open_explorer" => Some(Shortcut::OpenExplorer),
            "open_shortcuts" => Some(Shortcut::OpenShortcuts),
            _ => None,
        }
    }
}

pub(crate) fn format_key_chord(ev: &rune::KeyEvent) -> Option<String> {
    if matches!(ev.key, rune::Key::Escape) {
        return None;
    }
    let has_primary = ev.mods.ctrl || ev.mods.cmd || ev.mods.alt;
    let key_tok: String = match &ev.key {
        rune::Key::Function(n) => format!("F{n}"),
        _ if !has_primary => return None,
        rune::Key::Enter => "Enter".to_string(),
        rune::Key::Tab => "Tab".to_string(),
        rune::Key::Backspace => "Backspace".to_string(),
        rune::Key::Delete => "Delete".to_string(),
        rune::Key::Up => "Up".to_string(),
        rune::Key::Down => "Down".to_string(),
        rune::Key::Left => "Left".to_string(),
        rune::Key::Right => "Right".to_string(),
        rune::Key::Home => "Home".to_string(),
        rune::Key::End => "End".to_string(),
        rune::Key::PageUp => "PageUp".to_string(),
        rune::Key::PageDown => "PageDown".to_string(),
        rune::Key::Insert => "Insert".to_string(),
        rune::Key::Command(c) => {
            if *c == ' ' {
                "Space".to_string()
            } else {
                c.to_ascii_uppercase().to_string()
            }
        }
        rune::Key::Text(s) => {
            if s == " " {
                "Space".to_string()
            } else if s.chars().count() == 1 {
                let ch = s.chars().next()?;
                if ch.is_ascii() && !ch.is_ascii_control() {
                    ch.to_ascii_uppercase().to_string()
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let mut parts = Vec::new();
    if ev.mods.ctrl || ev.mods.cmd {
        parts.push("Ctrl".to_string());
    }
    if ev.mods.alt {
        parts.push("Alt".to_string());
    }
    if ev.mods.shift {
        parts.push("Shift".to_string());
    }
    parts.push(key_tok);
    Some(parts.join("+"))
}

pub(crate) fn is_reserved_shortcut_chord(chord: &str) -> bool {
    matches!(
        chord.to_ascii_lowercase().as_str(),
        "ctrl+c"
            | "ctrl+v"
            | "ctrl+x"
            | "ctrl+z"
            | "ctrl+y"
            | "ctrl+a"
            | "enter"
            | "escape"
            | "up"
            | "down"
            | "left"
            | "right"
            | "tab"
    )
}

pub(crate) fn shortcut_of(ev: &rune::KeyEvent) -> Option<Shortcut> {
    let alt = ev.mods.alt;
    let shift = ev.mods.shift;
    if ev.key == rune::Key::Enter && ev.mods.cmd && alt && !shift {
        Some(Shortcut::ToggleRightFullscreen)
    } else if ev.is_command('b') && alt && !shift {
        Some(Shortcut::ToggleRightSidebar)
    } else if ev.is_command('b') && !alt && !shift {
        Some(Shortcut::ToggleSidebar)
    } else if ev.is_command('g') && alt && !shift {
        Some(Shortcut::RenameSession)
    } else if ev.is_command('g') && !alt && shift {
        Some(Shortcut::FocusGuide)
    } else if ev.is_command('f') && alt && !shift {
        Some(Shortcut::ForkSession)
    } else if ev.is_command('f') && !alt && !shift {
        Some(Shortcut::FindInChat)
    } else if ev.is_command('a') && !alt && shift {
        Some(Shortcut::ArchiveSession)
    } else if ev.is_command('\\') && !alt && !shift {
        Some(Shortcut::SplitRightPane)
    } else if ev.is_command('w') && !alt && !shift {
        Some(Shortcut::CloseRightTab)
    } else if ev.is_command('r') && !alt && !shift {
        Some(Shortcut::RefreshRightTab)
    } else if ev.is_command('p') && !alt && !shift {
        Some(Shortcut::OpenWorkspaceFiles)
    } else if ev.is_command('`') && !alt && !shift {
        Some(Shortcut::NewTerminal)
    } else if ev.is_command('t') && !alt && !shift {
        Some(Shortcut::NewBrowser)
    } else if ev.is_command('n') && !alt && !shift {
        Some(Shortcut::NewSession)
    } else if ev.is_command('k') && !alt && !shift {
        Some(Shortcut::FocusSearch)
    } else if ev.is_command(',') && !alt && !shift {
        Some(Shortcut::ToggleSettings)
    } else if ev.is_command('o') && !alt && !shift {
        Some(Shortcut::AddWorkspace)
    } else if ev.is_command('o') && alt && !shift {
        Some(Shortcut::OpenExplorer)
    } else if ev.is_command('/') && !alt && !shift {
        Some(Shortcut::OpenShortcuts)
    } else {
        None
    }
}

pub(crate) fn shortcut_of_with_overrides(
    ev: &rune::KeyEvent,
    overrides: &std::collections::HashMap<String, String>,
) -> Option<Shortcut> {
    if !overrides.is_empty()
        && let Some(chord) = format_key_chord(ev)
    {
        for (id, custom) in overrides {
            if !custom.trim().is_empty()
                && !custom.eq_ignore_ascii_case("NONE")
                && custom.eq_ignore_ascii_case(&chord)
                && let Some(sc) = Shortcut::from_id(id)
            {
                return Some(sc);
            }
        }
    }
    let def = shortcut_of(ev)?;
    if overrides.contains_key(def.id()) {
        None
    } else {
        Some(def)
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

pub(crate) fn format_session_ref_mention(session_id: &str, label: &str) -> String {
    format!("@[{}]({})", escape_ref_label(label), encode_session_ref_uri(session_id))
}

/// 相对时间（官方侧栏行形态：12min/2d——中文化）：epoch millis → 刚刚/N 分钟前…
/// 消息行绝对时刻（官方 `14:27` 形态）——epoch ms 经本地时区偏移转 HH:MM。
pub(crate) fn abs_time(epoch_ms: u64) -> String {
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

/// 侧栏紧凑时间（官方 `2天/刚刚/2个月/1年` 形态——无「前」字无空格）。
pub(crate) fn rel_time_compact(epoch_ms: u64) -> String {
    rel_time(epoch_ms)
        .replace(" 分钟前", "分钟")
        .replace(" 小时前", "小时")
        .replace(" 天前", "天")
        .replace(" 个月前", "个月")
        .replace(" 年前", "年")
}

pub(crate) fn rel_time_compact_in(epoch_ms: u64, locale: &str) -> String {
    if !i18n::is_en(locale) {
        return rel_time_compact(epoch_ms);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if epoch_ms == 0 || epoch_ms > now {
        return String::new();
    }
    let mins = (now - epoch_ms) / 60_000;
    let days = mins / (60 * 24);
    if mins < 1 {
        "now".to_string()
    } else if mins < 60 {
        format!("{mins}m")
    } else if mins < 60 * 24 {
        format!("{}h", mins / 60)
    } else if days < 30 {
        format!("{days}d")
    } else if days < 365 {
        format!("{}mo", days / 30)
    } else {
        format!("{}y", days / 365)
    }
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
    let days = mins / (60 * 24);
    if mins < 1 {
        "刚刚".to_string()
    } else if mins < 60 {
        format!("{mins} 分钟前")
    } else if mins < 60 * 24 {
        format!("{} 小时前", mins / 60)
    } else if days < 30 {
        format!("{days} 天前")
    } else if days < 365 {
        format!("{} 个月前", days / 30)
    } else {
        format!("{} 年前", days / 365)
    }
}

/// token 数紧凑格式化（官方 2M/125K 形态）。
pub(crate) fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{}K", n / 1_000)
    } else {
        n.to_string()
    }
}

fn main_area(s: &State, layers: &mut Vec<El>, safe: [f32; 4]) -> El {
    let d = dsw(s.dark);

    settings_view::settings_dialog(s, layers, safe);
    settings_view::shortcuts_dialog(s, layers);
    settings_view::dir_picker_dialog(s, layers);
    pages::install_plugin_dialog(s, layers);
    preview_dialog(s, layers);
    workspace_delete_dialog(s, layers);
    perm_risk_dialog(s, layers);
    sign_out_dialog(s, layers);
    feedback_dialog(s, layers);
    timeline::message_feedback_dialog(s, layers);
    image_lightbox_dialog(s, layers);

    let center_min_w = if s.right_sidebar_expanded() && !s.right_sidebar_fullscreen() {
        400.0
    } else {
        0.0
    };

    if s.is_hero_mode() {
        return col()
            .grow(1.0)
            .h_full()
            .min_w(center_min_w)
            .clip_rounded(0.0)
            .fill(d.base)
            .on_layout(|s: &mut State, [_, _, w, _]| {
                if w > 1.0 && (s.center_width - w).abs() > 1.0 {
                    s.center_width = w;
                }
            })
            .child(header::hero_view(s, layers))
            .into();
    }

    let full_page = s.view_schedules || s.view_plugins;
    let is_traj = !full_page && s.developer_tools && s.view_tab() == ViewTab::Trajectory;
    let center: El = if s.view_schedules {
        pages::schedule_page(s, layers)
    } else if s.view_plugins {
        pages::plugins_page(s, layers)
    } else if is_traj {
        trajectory::trajectory_view(s, layers)
    } else {
        timeline::conversation_view(s, layers)
    };

    let mut root = col()
        .key("main-area-shell")
        .hold_landing_width()
        .grow(1.0)
        .h_full()
        .min_w(center_min_w)
        .clip_rounded(0.0)
        .fill(d.base)
        .on_layout(|s: &mut State, [_, _, w, _]| {
            if w > 1.0 && (s.center_width - w).abs() > 1.0 {
                s.center_width = w;
            }
        });
    if !full_page {
        root = root.child(header::session_header(s, layers));
    }
    root = root.child(center);
    if !full_page && !is_traj {
        root = root.child(composer::composer_area(s, layers, false));
    }
    root.into()
}

fn cached_dsh_version() -> &'static str {
    static VER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VER.get_or_init(|| {
        let mut candidates = Vec::new();
        if let Ok(p) = std::env::var("DSH_BIN_JS") {
            if let Some(root) = std::path::Path::new(&p).parent().and_then(|d| d.parent()) {
                candidates.push(root.join("package.json"));
            }
        }
        if let Some(root) = std::path::Path::new(net::DSH_BIN).parent().and_then(|d| d.parent()) {
            candidates.push(root.join("package.json"));
        }
        for path in candidates {
            if let Ok(txt) = std::fs::read_to_string(&path)
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt)
                && let Some(ver) = v.get("version").and_then(serde_json::Value::as_str)
                && !ver.trim().is_empty()
            {
                return ver.trim().to_string();
            }
        }
        "0.2.2-rc.5".to_string()
    })
}

fn about_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let title = i18n::tr(&s.locale, "关于 DeepSeek Harness", "About DeepSeek Harness");
    if !s.about_dialog_open {
        Dialog::new("about-dialog", title).open(false).build(&kit, layers);
        return;
    }
    let host_ver = cached_dsh_version();
    let shell_ver = env!("CARGO_PKG_VERSION");
    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(el().w(28.0).h(20.6).pixels_fit(&icons::deepseek_logo(s.dark), rune::SurfaceFit::Fit))
                .child(el().w(143.0).h(22.0).pixels_fit(&icons::deepseek_wordmark(s.dark), rune::SurfaceFit::Fit)),
        )
        .child(
            text(format!("DSH Desktop · Shell v{shell_ver} · Host v{host_ver}"))
                .font(type_xs13(400.0))
                .color(d.secondary),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .child(
                    row()
                        .key("about-close-btn")
                        .role("button")
                        .label(i18n::tr(&s.locale, "关闭", "Close"))
                        .focusable(true)
                        .h(32.0)
                        .px(14.0)
                        .radius(8.0)
                        .center_y()
                        .border(0.8, d.border_l2)
                        .hover_fill(d.hover)
                        .child(text(i18n::tr(&s.locale, "关闭", "Close")).font(type_xs13(500.0)).color(d.text))
                        .on_press(|s: &mut State| s.about_dialog_open = false),
                ),
        );
    Dialog::new("about-dialog", title)
        .open(true)
        .fit()
        .width(420.0)
        .close_label(i18n::tr(&s.locale, "关闭", "Close"))
        .on_close(|s: &mut State| s.about_dialog_open = false)
        .child(body)
        .build(&kit, layers);
}

fn desktop_titlebar(s: &State, insets: rune::ChromeInsets, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let collapsed = s.is_sidebar_collapsed();
    let toggle_lbl = if collapsed {
        i18n::tr(&s.locale, "打开侧边栏", "Open sidebar")
    } else {
        i18n::tr(&s.locale, "收起侧边栏", "Collapse sidebar")
    };

    let mut bar = row()
        .key("desktop-titlebar")
        .w_full()
        .h(40.0)
        .pl(12.0)
        .pr(insets.trailing.max(12.0))
        .center_y()
        .gap(0.0)
        .fill(d.sidebar)
        .window_drag()
        .child(
            row()
                .key("sidebar-toggle")
                .role("button")
                .label(toggle_lbl)
                .focusable(true)
                .no_window_drag()
                .w(28.0)
                .h(28.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::PANEL_LEFT, 16.0).color(d.secondary))
                .on_press_tx(|s: &mut State, tx: &mut Tx| {
                    close_all_popovers(s);
                    if s.uses_phone_drawers() {
                        if s.toggle_phone_left() {
                            arm_phone_settle(tx);
                        }
                        return;
                    }
                    let next = !s.is_sidebar_collapsed();
                    s.sidebar_collapsed = next;
                    s.narrow_sidebar_expanded = !next;
                }),
        );

    if collapsed {
        bar = bar
            .child(el().w(8.0))
            .child(
                row()
                    .key("titlebar-new-session")
                    .role("button")
                    .label(i18n::tr(&s.locale, "新建会话", "New session"))
                    .focusable(true)
                    .no_window_drag()
                    .w(28.0)
                    .h(28.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::NEW_CHAT_REGULAR, 16.0).color(d.secondary))
                    .on_press(|s: &mut State| {
                        close_all_popovers(s);
                        let cwd = s.new_session_cwd.text.trim().to_string();
                        s.create_or_reuse_blank_session(cwd);
                    }),
            );
    }

    let app_lbl = i18n::tr(&s.locale, "应用", "App");
    let app_trigger = row()
        .key("desktop-app-menu-visual")
        .h(28.0)
        .px(10.0)
        .radius(6.0)
        .center_y()
        .fill(if s.app_menu_open { d.hover } else { rune::Color::TRANSPARENT })
        .hover_fill(d.hover)
        .child(
            text(app_lbl)
                .font(type_s14(400.0))
                .color(if s.app_menu_open { d.text } else { d.secondary }),
        );
    let app_menu = Menu::new("desktop-app-menu")
        .label(app_lbl)
        .trigger(app_trigger)
        .open(s.app_menu_open)
        .placement(Placement::BottomStart)
        .min_width(210.0)
        .item(
            MenuItem::new(i18n::tr(&s.locale, "关于 DeepSeek Harness", "About DeepSeek Harness"))
                .key("app-menu-about")
                .on_select(|s: &mut State| {
                    s.app_menu_open = false;
                    s.about_dialog_open = true;
                }),
        )
        .separator_keyed("app-menu-sep-1")
        .item(
            MenuItem::new(i18n::tr(&s.locale, "设置", "Settings"))
                .key("app-menu-settings")
                .shortcut("Ctrl+,")
                .on_select(|s: &mut State| {
                    s.app_menu_open = false;
                    s.open_settings("通用设置");
                }),
        )
        .item(
            MenuItem::new(i18n::tr(&s.locale, "键盘快捷键", "Keyboard Shortcuts"))
                .key("app-menu-shortcuts")
                .shortcut("Ctrl+/")
                .on_select(|s: &mut State| {
                    s.app_menu_open = false;
                    s.shortcuts_ui.open = true;
                }),
        )
        .separator_keyed("app-menu-sep-2")
        .item(
            MenuItem::new(i18n::tr(&s.locale, "重新加载", "Reload"))
                .key("app-menu-reload")
                .shortcut("Ctrl+R")
                .on_select(|s: &mut State| {
                    s.app_menu_open = false;
                    s.send(Cmd::RefreshSessions);
                    if let Some(sid) = s.selected.clone() {
                        let pid = s
                            .sessions
                            .iter()
                            .find(|x| x.id == sid && x.is_subagent())
                            .map(|x| x.parent_id.clone());
                        s.select_session_with_parent(&sid, pid);
                    }
                }),
        )
        .item(
            MenuItem::new(i18n::tr(&s.locale, "退出 DeepSeek Harness", "Exit DeepSeek Harness"))
                .key("app-menu-exit")
                .on_select_tx(|s: &mut State, tx| {
                    s.app_menu_open = false;
                    tx.close_window();
                }),
        )
        .on_close(|s: &mut State| s.app_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(app_lbl)
        .focusable(true)
        .no_window_drag()
        .on_press(|s: &mut State| {
            let was = s.app_menu_open;
            close_all_popovers(s);
            s.app_menu_open = !was;
        });

    let cmd_ev = |c: char| rune::KeyEvent {
        key: rune::Key::Command(c),
        mods: rune::Mods {
            cmd: true,
            ctrl: !cfg!(target_os = "macos"),
            ..rune::Mods::default()
        },
    };
    let edit_cmd = |label: &'static str, key_str: &'static str, sc: &'static str, ev: rune::KeyEvent| -> MenuItem {
        MenuItem::new(label)
            .key(key_str)
            .shortcut(sc)
            .on_select_tx(move |s: &mut State, tx| {
                s.edit_menu_open = false;
                if let Some(target) = s.edit_focus_return.clone() {
                    tx.focus(target, false);
                } else if !s.settings_open {
                    tx.focus("composer", false);
                }
                tx.send_key(ev.clone());
            })
    };
    let edit_lbl = i18n::tr(&s.locale, "编辑", "Edit");
    let edit_trigger = row()
        .key("desktop-edit-menu-visual")
        .h(28.0)
        .px(10.0)
        .radius(6.0)
        .center_y()
        .fill(if s.edit_menu_open { d.hover } else { rune::Color::TRANSPARENT })
        .hover_fill(d.hover)
        .child(
            text(edit_lbl)
                .font(type_s14(400.0))
                .color(if s.edit_menu_open { d.text } else { d.secondary }),
        );
    let edit_menu = Menu::new("desktop-edit-menu")
        .label(edit_lbl)
        .trigger(edit_trigger)
        .open(s.edit_menu_open)
        .placement(Placement::BottomStart)
        .min_width(180.0)
        .item(edit_cmd(i18n::tr(&s.locale, "撤销", "Undo"), "edit-menu-undo", "Ctrl+Z", cmd_ev('z')))
        .item(edit_cmd(i18n::tr(&s.locale, "重做", "Redo"), "edit-menu-redo", "Ctrl+Y", cmd_ev('y')))
        .separator_keyed("edit-menu-sep-1")
        .item(edit_cmd(i18n::tr(&s.locale, "剪切", "Cut"), "edit-menu-cut", "Ctrl+X", cmd_ev('x')))
        .item(edit_cmd(i18n::tr(&s.locale, "复制", "Copy"), "edit-menu-copy", "Ctrl+C", cmd_ev('c')))
        .item(edit_cmd(i18n::tr(&s.locale, "粘贴", "Paste"), "edit-menu-paste", "Ctrl+V", cmd_ev('v')))
        .item(edit_cmd(
            i18n::tr(&s.locale, "删除", "Delete"),
            "edit-menu-delete",
            "Delete",
            rune::KeyEvent { key: rune::Key::Delete, mods: rune::Mods::default() },
        ))
        .separator_keyed("edit-menu-sep-2")
        .item(edit_cmd(i18n::tr(&s.locale, "全选", "Select All"), "edit-menu-select-all", "Ctrl+A", cmd_ev('a')))
        .on_close(|s: &mut State| s.edit_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(edit_lbl)
        .focusable(true)
        .no_window_drag()
        .on_press_tx(|s: &mut State, tx| {
            let cur = tx.focused().map(str::to_string).filter(|k| !k.starts_with("desktop-"));
            let was = s.edit_menu_open;
            close_all_popovers(s);
            if !was && cur.is_some() {
                s.edit_focus_return = cur;
            }
            s.edit_menu_open = !was;
        });

    bar = bar
        .child(el().w(8.0))
        .child(app_menu)
        .child(el().w(2.0))
        .child(edit_menu)
        .child(spacer());

    bar.into()
}

fn remote_client() -> bool {
    cfg!(target_os = "android")
}

fn submit_link(s: &mut State) {
    match dsh_wire::parse_link(s.link_edit.text.trim()) {
        Ok(link) => {
            s.saved_link = Some(link.clone());
            s.session = net::Session::Opening;
            s.send(Cmd::Connect(link));
        }
        Err(message) => {
            s.saved_link = None;
            s.session = net::Session::Failed { message };
        }
    }
}

fn saved_link_line(link: &dsh_wire::Link) -> String {
    match link {
        dsh_wire::Link::Direct { origin, .. } => format!("已保存直连 {}", origin.authority()),
        dsh_wire::Link::Frp { mode, server, control_port, name, .. } => {
            let mode = match mode {
                dsh_wire::FrpMode::Punch => "punch",
                dsh_wire::FrpMode::Relay => "relay",
            };
            format!("已保存 FRP {mode} {name} @ {server}:{control_port}")
        }
    }
}

fn connect_view(s: &State, cx: &mut Cx<State>) -> El {
    let d = dsw(s.dark);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom = bottom.max(cx.keyboard_inset());
    let status = match &s.session {
        net::Session::Idle => "还没有连接".to_string(),
        net::Session::Opening => "正在连接…".to_string(),
        net::Session::Ready { origin, .. } => format!("已连接 {origin}"),
        net::Session::Failed { message } => message.clone(),
    };
    let note = |line: &str| {
        text(line.to_string())
            .font(type_xs13(400.0))
            .color(d.secondary)
            .w_full()
            .wrap()
    };
    let mut body = col()
        .w_full()
        .max_w(420.0)
        .gap(12.0)
        .child(text("连接你的 Node").font(type_s16(600.0)).color(d.text))
        .child(note("粘贴电脑上 Node 启动时打印的整行地址，形如 http://127.0.0.1:端口/?token=…"))
        .child(note(
            "真机和那台电脑要在同一个 Wi-Fi。把 127.0.0.1 换成电脑的局域网地址，并让 Node 监听 0.0.0.0。手机上的 127.0.0.1 是手机自己。",
        ))
        .child(note("模拟器先把端口反向到电脑，adb reverse tcp:端口 tcp:端口，地址里的 127.0.0.1 不用改。"))
        .child(note("不在同一网络时，粘贴 dsh-remote://visitor?… 这种访客链接。"))
        .child(
            text_input(&s.link_edit, type_s14(400.0))
                .key("connect-link")
                .label("连接地址")
                .placeholder("http://电脑地址:端口/?token= 或 dsh-remote://visitor?…", d.tertiary)
                .color(d.text)
                .w_full()
                .h(44.0)
                .padding(12.0)
                .radius(10.0)
                .fill(d.elevated_fill)
                .on_edit(|s: &mut State| &mut s.link_edit),
        )
        .child(
            row()
                .key("connect-submit")
                .role("button")
                .label("连接")
                .focusable(true)
                .w_full()
                .h(44.0)
                .px(16.0)
                .radius(10.0)
                .center()
                .fill(d.blue)
                .child(text("连接").font(type_s14(500.0)).color(d.text))
                .on_press(|s: &mut State| submit_link(s)),
        )
        .child(text(status).key("connect-status").font(type_xs13(400.0)).color(d.secondary));
    if let Some(link) = &s.saved_link {
        body = body.child(text(saved_link_line(link)).font(type_xs13(400.0)).color(d.secondary));
    }
    col()
        .key("connect-screen")
        .w_full()
        .h_full()
        .pt(24.0 + top)
        .pr(24.0 + right)
        .pb(24.0 + bottom)
        .pl(24.0 + left)
        .center()
        .fill(d.base)
        .child(body)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    if remote_client() && !matches!(s.session, net::Session::Ready { .. }) {
        return connect_view(s, cx);
    }
    let d = dsw(s.dark);
    cx.caption_color(d.text);
    let insets = cx.chrome_insets();
    let mut layers = Vec::new();
    let mut split = row().w_full().grow(1.0).min_h(0.0);
    let cols = column_layout(s.window_width, s.is_sidebar_collapsed(), s.right_sidebar_expanded());
    let left_collapsed = !cols.show_sidebar;
    let left_shell_w = if left_collapsed { 0.0 } else { s.sidebar_width + 4.0 };
    let mut left_shell = col()
        .key("sidebar-shell")
        .animated_changes()
        .h_full()
        .min_h(0.0)
        .w(left_shell_w)
        .fill(d.sidebar)
        .clip_rounded(0.0)
        .frame_motion(if s.sidebar_dragging {
            rune::Anim::INSTANT
        } else {
            rune::Curve::tween(0.20, crate::theme::DS_EASE).into()
        });
    if !left_collapsed {
        let resize_handle = el()
            .key("sidebar-resize")
            .w(4.0)
            .h_full()
            .fill(d.sidebar)
            .cursor(Cursor::ResizeEw)
            .on_drag(|s: &mut State, drag: &mut Drag, _tx| match drag.phase {
                Phase::Down => {
                    s.sidebar_dragging = true;
                    s.sidebar_drag_start_w = s.sidebar_width;
                }
                Phase::Move => {
                    s.sidebar_width = (s.sidebar_drag_start_w + drag.dx).clamp(264.0, 420.0);
                }
                Phase::Up => {
                    s.sidebar_dragging = false;
                    if drag.cancelled() {
                        s.sidebar_width = s.sidebar_drag_start_w;
                    } else {
                        s.sidebar_width = (s.sidebar_drag_start_w + drag.dx).clamp(264.0, 420.0);
                        save_settings(s);
                    }
                }
            });
        left_shell = left_shell.child(
            row()
                .instant_changes()
                .w(s.sidebar_width + 4.0)
                .h_full()
                .min_h(0.0)
                .child(sidebar::sidebar(s, &mut layers))
                .child(resize_handle),
        );
    }
    split = split.child(left_shell);

    let mut right_pane = row().grow(1.0).h_full().min_w(0.0);
    let right_open = cols.show_right && !s.right_sidebar_fullscreen();
    let right_fs = cols.show_right && s.right_sidebar_fullscreen();
    if !right_fs {
        right_pane = right_pane.child(main_area(s, &mut layers, cx.safe_area()));
        let right_shell_w = if right_open { 4.0 + s.effective_right_width() } else { 0.0 };
        let mut right_shell = col()
            .key("right-sidebar-shell")
            .animated_changes()
            .h_full()
            .min_h(0.0)
            .w(right_shell_w)
            .fill(d.base)
            .clip_rounded(0.0)
            .frame_motion(if s.right_dock.dragging {
                rune::Anim::INSTANT
            } else {
                rune::Curve::tween(0.20, crate::theme::DS_EASE).into()
            });
        if right_open {
            right_shell = right_shell.child(
                row()
                    .instant_changes()
                    .w(4.0 + s.effective_right_width())
                    .h_full()
                    .min_h(0.0)
                    .child(right_sidebar::right_resize_handle(s))
                    .child(right_sidebar::right_sidebar_view(s, &mut layers)),
            );
        }
        right_pane = right_pane.child(right_shell);
    } else if right_open {
        right_pane = right_pane.child(
            col()
                .key("right-sidebar-shell")
                .animated_changes()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .fill(d.base)
                .clip_rounded(0.0)
                .frame_motion(rune::Curve::tween(0.20, crate::theme::DS_EASE))
                .child(right_sidebar::right_sidebar_view(s, &mut layers)),
        );
    }
    let center_shell = col()
        .key("center-shell")
        .hold_landing_width()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(d.base)
        .corners([16.0, 0.0, 0.0, 0.0])
        .clip_corners([16.0, 0.0, 0.0, 0.0]);
    split = split.child(center_shell.child(right_pane));
    if let Some((sid, stopped, _)) = &s.archive_toast {
        let undo_id = sid.clone();
        let archived_msg = if *stopped {
            i18n::tr(&s.locale, "已停止并归档会话", "Stopped and archived chat")
        } else {
            i18n::tr(&s.locale, "会话已归档", "Chat archived")
        };
        let pill = row()
            .key("archive-toast")
            .animated_changes()
            .h(38.0)
            .px(14.0)
            .gap(10.0)
            .radius(12.0)
            .center_y()
            .fill(d.toast_bg)
            .border(0.5, d.border_l2)
            .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
            .transition(rune::Transition::offset(0.0, 10.0).combined(rune::Transition::opacity()))
            .transition_motion(
                rune::Curve::tween(crate::theme::DS_BASE, crate::theme::DS_EASE),
                rune::Curve::tween(0.14, rune::Easing::EXIT),
            )
            .child(text(archived_msg).font(type_xs13(400.0)).color(d.toast_label))
            .child(
                row()
                    .key("archive-toast-undo")
                    .role("button")
                    .label(i18n::tr(&s.locale, "撤销归档", "Undo archive"))
                    .focusable(true)
                    .h(24.0)
                    .px(6.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(i18n::tr(&s.locale, "撤销", "Undo")).font(type_xs13(500.0)).color(d.blue))
                    .on_press(move |s: &mut State| {
                        s.archive_toast = None;
                        s.send(Cmd::UnarchiveSession { session_id: undo_id.clone() });
                    }),
            )
            .child(
                row()
                    .key("archive-toast-filter")
                    .role("button")
                    .label(i18n::tr(&s.locale, "筛选已归档会话", "Filter archived sessions"))
                    .focusable(true)
                    .h(24.0)
                    .px(6.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(
                        text(i18n::tr(&s.locale, "筛选已归档会话", "Filter archived"))
                            .font(type_xs13(400.0))
                            .color(d.toast_label),
                    )
                    .on_press(|s: &mut State| {
                        s.archive_toast = None;
                        s.archived_filter = ArchivedFilter::Only;
                        save_settings(s);
                    }),
            )
            .child(
                row()
                    .key("archive-toast-close")
                    .role("button")
                    .label(i18n::tr(&s.locale, "关闭提示", "Dismiss"))
                    .focusable(true)
                    .w(22.0)
                    .h(22.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 12.0).color(d.toast_label))
                    .on_press(|s: &mut State| s.archive_toast = None),
            );
        layers.push(
            row()
                .w_full()
                .pin(Some(0.0), Some(16.0), Some(0.0), None)
                .center()
                .child(pill)
                .into(),
        );
    }
    if let Some((msg, _)) = &s.toast_msg {
        let bottom = if s.archive_toast.is_some() { 62.0 } else { 16.0 };
        let pill = row()
            .key("status-toast")
            .animated_changes()
            .h(34.0)
            .px(14.0)
            .radius(10.0)
            .center_y()
            .fill(d.toast_bg)
            .border(0.5, d.border_l2)
            .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
            .transition(rune::Transition::offset(0.0, 10.0).combined(rune::Transition::opacity()))
            .transition_motion(
                rune::Curve::tween(crate::theme::DS_BASE, crate::theme::DS_EASE),
                rune::Curve::tween(0.14, rune::Easing::EXIT),
            )
            .child(text(msg.clone()).font(type_xs13(400.0)).color(d.toast_label));
        layers.push(
            row()
                .w_full()
                .pin(Some(0.0), Some(bottom), Some(0.0), None)
                .center()
                .child(pill)
                .into(),
        );
    }
    let modal_open = s.settings_open
        || s.shortcuts_ui.open
        || s.dir_picker.open
        || s.plugins_ui.install_open
        || s.plugins_ui.market_sources_open
        || s.schedule_ui.clear_ended_confirm
        || s.sign_out_dialog_open
        || s.settings_ui.perm_danger_confirm
        || s.delete_workspace.is_some()
        || s.perm_risk_pending.is_some()
        || s.preview.is_some()
        || s.feedback_dialog_open
        || s.msg_feedback_target.is_some()
        || s.image_lightbox.is_some()
        || s.lightbox_attachment.is_some()
        || s.about_dialog_open;
    if s.file_drop_hover && !modal_open {
        let overlay = row()
            .key("file-drop-overlay")
            .w_full()
            .h_full()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(d.mask_1)
            .child(
                col()
                    .px(28.0)
                    .py(22.0)
                    .gap(8.0)
                    .radius(18.0)
                    .center()
                    .fill(d.elevated_fill)
                    .border(1.5, d.blue)
                    .shadow(10.0, 28.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                    .child(icon(&icons::PAPERCLIP, 24.0).color(d.blue))
                    .child(
                        text(i18n::tr(
                            &s.locale,
                            "松开以添加附件或文件夹引用",
                            "Drop files to attach or folders to mention",
                        ))
                        .font(type_s14(500.0))
                        .color(d.text),
                    ),
            );
        layers.push(overlay.into());
    }
    about_dialog(s, &mut layers);
    let base = col()
        .key(if cols.drawers { "phone-drawers" } else { "tablet-columns" })
        .w_full()
        .h_full()
        .fill(d.sidebar)
        .on_layout(|s: &mut State, [_, _, w, h]| {
            if w > 1.0 && (s.window_width - w).abs() > 1.0 {
                let was_wide = s.window_width == 0.0 || s.window_width >= 1024.0;
                s.window_width = w;
                if was_wide && w < 1024.0 && !s.phone_left_open {
                    s.narrow_sidebar_expanded = false;
                }
            }
            if h > 1.0 && (s.window_height - h).abs() > 1.0 {
                s.window_height = h;
            }
        })
        // 拖拽附件（官方同形 UX）：文件拖入窗口任意处即入 pending_uploads——
        // 与 + picker 同 attach_pending 路径；folder 转桌面 `@folder/` 引用。
        .on_drop_hover(move |s: &mut State, hovering, _tx| {
            if modal_open {
                s.file_drop_hover = false;
            } else {
                s.file_drop_hover = hovering;
            }
        })
        .on_drop_files(move |s: &mut State, paths, _tx| {
            s.file_drop_hover = false;
            if modal_open {
                return;
            }
            for path in paths {
                attach_pending(s, path);
            }
        });
    let base = if cols.drawers {
        base
    } else {
        base.child(desktop_titlebar(s, insets, &mut layers))
    };
    let base = base
        .child(split)
        .on_key_preview(move |s: &mut State, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            if tx.key_repeat() {
                return false;
            }
            if s.shortcuts_ui.open
                && let Some(rec_id) = s.shortcuts_ui.recording_id.clone()
            {
                if matches!(ev.key, rune::Key::Escape) {
                    s.shortcuts_ui.recording_id = None;
                    s.shortcuts_ui.conflict_msg = None;
                    return true;
                }
                if matches!(ev.key, rune::Key::Backspace | rune::Key::Delete)
                    && !ev.mods.ctrl
                    && !ev.mods.alt
                    && !ev.mods.cmd
                    && !ev.mods.shift
                {
                    s.shortcuts_ui.conflict_msg = None;
                    s.custom_shortcuts.insert(rec_id, "NONE".to_string());
                    s.shortcuts_ui.recording_id = None;
                    save_settings(s);
                    let msg = i18n::tr(&s.locale, "已移除快捷键绑定", "Shortcut unbound");
                    show_toast(s, msg);
                    return true;
                }
                if let Some(chord) = format_key_chord(ev) {
                    if is_reserved_shortcut_chord(&chord) {
                        s.shortcuts_ui.conflict_msg = Some(if i18n::is_en(&s.locale) {
                            format!("{chord} is a reserved editor/system shortcut and cannot be reassigned")
                        } else {
                            format!("快捷键 {chord} 为系统/编辑保留按键，无法重新绑定")
                        });
                        return true;
                    }
                    if let Some(conflict_lbl) = Shortcut::ALL.iter().find_map(|sc| {
                        if sc.id() == rec_id {
                            return None;
                        }
                        let active = s
                            .custom_shortcuts
                            .get(sc.id())
                            .map(String::as_str)
                            .unwrap_or(sc.default_chord());
                        if !active.eq_ignore_ascii_case("NONE")
                            && active.eq_ignore_ascii_case(&chord)
                        {
                            Some(sc.label_in(&s.locale))
                        } else {
                            None
                        }
                    }) {
                        s.shortcuts_ui.conflict_msg = Some(if i18n::is_en(&s.locale) {
                            format!("{chord} conflicts with “{conflict_lbl}”; unbind or choose another combo")
                        } else {
                            format!("快捷键 {chord} 与“{conflict_lbl}”冲突，请先移除原绑定或更换组合")
                        });
                        return true;
                    }
                    s.shortcuts_ui.conflict_msg = None;
                    s.custom_shortcuts.insert(rec_id, chord.clone());
                    s.shortcuts_ui.recording_id = None;
                    save_settings(s);
                    let ok_msg = if i18n::is_en(&s.locale) {
                        format!("Shortcut updated to {chord}")
                    } else {
                        format!("快捷键已更新为 {chord}")
                    };
                    show_toast(s, ok_msg);
                }
                return true;
            }
            if !matches!(ev.key, rune::Key::Escape) {
                s.esc_stop_armed_at = None;
            }
            if let Some(sc) = shortcut_of_with_overrides(ev, &s.custom_shortcuts) {
                match sc {
                    Shortcut::ToggleSettings => {
                        if s.settings_open {
                            s.settings_open = false;
                        } else {
                            let nav = s.settings_nav.clone();
                            s.open_settings(&nav);
                        }
                        return true;
                    }
                    Shortcut::OpenShortcuts => {
                        s.shortcuts_ui.open = !s.shortcuts_ui.open;
                        s.shortcuts_ui.recording_id = None;
                        s.shortcuts_ui.conflict_msg = None;
                        s.shortcuts_ui.confirm_reset_all = false;
                        if s.shortcuts_ui.open {
                            s.shortcuts_ui.search_edit = TextEdit::default();
                        }
                        return true;
                    }
                    Shortcut::CloseRightTab if modal_open => {
                        if s.lightbox_attachment.is_some() {
                            s.lightbox_attachment = None;
                        } else if s.image_lightbox.is_some() {
                            s.image_lightbox = None;
                        } else if s.perm_risk_pending.is_some() || s.settings_ui.perm_danger_confirm {
                            s.perm_risk_ack = false;
                            s.perm_risk_pending = None;
                            s.settings_ui.perm_danger_confirm = false;
                        } else if s.delete_workspace.is_some() {
                            s.delete_workspace = None;
                            s.delete_workspace_pending = false;
                            s.delete_workspace_error = None;
                        } else if s.sign_out_dialog_open {
                            s.sign_out_dialog_open = false;
                        } else if s.msg_feedback_target.is_some() {
                            s.msg_feedback_target = None;
                        } else if s.feedback_dialog_open {
                            s.feedback_dialog_open = false;
                        } else if s.preview.is_some() {
                            s.preview = None;
                        } else if s.plugins_ui.install_open {
                            s.plugins_ui.install_open = false;
                        } else if s.plugins_ui.market_sources_open {
                            s.plugins_ui.market_sources_open = false;
                        } else if s.schedule_ui.clear_ended_confirm {
                            s.schedule_ui.clear_ended_confirm = false;
                        } else if s.dir_picker.open {
                            s.dir_picker.open = false;
                            s.dir_picker.creating_folder = false;
                        } else if s.shortcuts_ui.open {
                            s.shortcuts_ui.recording_id = None;
                            s.shortcuts_ui.conflict_msg = None;
                            s.shortcuts_ui.confirm_reset_all = false;
                            s.shortcuts_ui.open = false;
                        } else if s.about_dialog_open {
                            s.about_dialog_open = false;
                        } else if s.settings_ui.discover_picker_open {
                            s.settings_ui.discover_picker_open = false;
                        } else if s.settings_ui.preset_guide_dialog {
                            s.settings_ui.preset_guide_dialog = false;
                        } else if s.settings_ui.preset_yaml_dialog.is_some() {
                            s.settings_ui.preset_yaml_dialog = None;
                        } else if s.settings_open {
                            s.settings_open = false;
                        }
                        return true;
                    }
                    _ => {}
                }
            }
            if modal_open {
                return false;
            }
            if matches!(ev.key, rune::Key::Escape) {
                if s.phone_left_open || s.phone_right_open || s.phone_drag.is_some() {
                    let drag = s.phone_drag.take();
                    let left_moving = s.phone_left_open || matches!(drag, Some(d) if d.kind.is_left());
                    let right_moving = s.phone_right_open || matches!(drag, Some(d) if d.kind.is_right());
                    if left_moving {
                        s.phone_left_open = false;
                        s.narrow_sidebar_expanded = false;
                        if s.uses_phone_drawers() {
                            s.phone_left_settle = true;
                        }
                    }
                    if right_moving {
                        s.phone_right_open = false;
                        if s.uses_phone_drawers() {
                            s.phone_right_settle = true;
                            if matches!(drag, Some(d) if d.kind.is_right() && !d.right_was_expanded) {
                                s.phone_right_collapse_on_settle = true;
                            }
                        }
                    }
                    if s.phone_left_settle || s.phone_right_settle {
                        s.phone_settle_until = 0.0;
                        arm_phone_settle(tx);
                    }
                    return true;
                }
                if s.cmd_popup.is_some() {
                    s.cmd_popup = None;
                    return true;
                }
                if s.plus_menu_open {
                    s.plus_menu_open = false;
                    return true;
                }
                if s.model_open {
                    if s.model_menu_pane != ModelMenuPane::Root {
                        s.model_menu_pane = ModelMenuPane::Root;
                        s.model_search_edit = TextEdit::default();
                        s.model_highlight = 0;
                    } else {
                        close_all_popovers(s);
                    }
                    return true;
                }
                if s.account_menu_open
                    || s.app_menu_open
                    || s.edit_menu_open
                    || s.sidebar_more_menu_open
                    || s.view_options_open
                    || s.session_menu_open.is_some()
                    || s.workspace_menu_open.is_some()
                    || s.perm_menu_open
                    || s.preset_menu_open
                    || s.hero_workspace_open
                    || s.hero_preset_open
                    || s.subagent_popover_open
                    || s.jobs_popover_open
                    || s.open_in_app_open
                    || s.header_more_open
                    || s.stats_popover.is_some()
                    || s.turn_usage_popover.is_some()
                    || s.turn_nav_open
                {
                    close_all_popovers(s);
                    return true;
                }
                if s.right_dock.has_open_menu() {
                    s.right_dock.close_all_menus();
                    return true;
                }
                if s.workspace_search_open {
                    s.workspace_search_open = false;
                    s.search_edit = TextEdit::default();
                    s.search_results = None;
                    s.search_debounce_due = None;
                    return true;
                }
                if s.chat_find_open {
                    s.chat_find_open = false;
                    s.chat_find_matches.clear();
                    s.chat_find_last_query.clear();
                    return true;
                }
                if s.queue_editing.is_some() {
                    s.queue_editing = None;
                    return true;
                }
                if s.goal_editing {
                    s.goal_editing = false;
                    return true;
                }
                if s.renaming.is_some() || s.renaming_ws.is_some() || s.archive_armed.is_some() {
                    s.renaming = None;
                    s.renaming_ws = None;
                    s.archive_armed = None;
                    s.rename_edit = TextEdit::default();
                    return true;
                }
                if s.view_schedules && !s.schedule_ui.detail_dismissed {
                    s.schedule_ui.detail_dismissed = true;
                    return true;
                }
                let slash_active = {
                    let t = s.input.text.trim_start();
                    t.starts_with('/')
                        && !t.contains(char::is_whitespace)
                        && s.slash_dismissed_text.as_deref() != Some(s.input.text.as_str())
                };
                if tx.focused() == Some("composer") && (!s.at_token.is_empty() || slash_active) {
                    if slash_active {
                        s.slash_dismissed_text = Some(s.input.text.clone());
                    }
                    s.at_token.clear();
                    s.at_candidates.clear();
                    s.session_ref_candidates.clear();
                    return true;
                }
                if tx
                    .focused()
                    .is_some_and(|k| {
                        k.starts_with("term-grid-")
                            || k.starts_with("browser-surface-")
                            || k.starts_with("html-preview-surface-")
                    })
                {
                    return false;
                }
                let has_pending_interaction = s.waterfalls.iter().any(|w| w.answered.is_none())
                    || s.question_cards.iter().any(|c| !c.submitted);
                if has_pending_interaction {
                    s.esc_stop_armed_at = None;
                    return false;
                }
                if s.current_session_running() && let Some(sid) = s.selected.clone() {
                    if s.esc_stop_armed_at.is_some_and(|t0| s.last_clock - t0 <= 0.5) {
                        s.esc_stop_armed_at = None;
                        s.toast_msg = None;
                        s.send(Cmd::CancelSession { session_id: sid });
                    } else {
                        s.esc_stop_armed_at = Some(s.last_clock);
                        let msg = crate::i18n::tr(&s.locale, "再按一次 Esc 停止生成", "Press Esc again to stop");
                        s.toast_msg = Some((msg.into(), s.last_clock + 0.5));
                        tx.wake_after(std::time::Duration::from_millis(500));
                    }
                    return true;
                }
                return false;
            }
            let matched = shortcut_of_with_overrides(ev, &s.custom_shortcuts).filter(|sc| {
                if tx.focused().is_some_and(|k| k.starts_with("term-grid-")) {
                    matches!(
                        sc,
                        Shortcut::NewTerminal
                            | Shortcut::ToggleSettings
                            | Shortcut::OpenShortcuts
                            | Shortcut::ToggleRightSidebar
                            | Shortcut::ToggleRightFullscreen
                    )
                } else {
                    true
                }
            });
            match matched {
                Some(Shortcut::NewSession) => {
                    let cwd = s.new_session_cwd.text.trim().to_string();
                    s.create_or_reuse_blank_session(cwd);
                    true
                }
                Some(Shortcut::ToggleSidebar) => {
                    if s.is_sidebar_collapsed() {
                        s.sidebar_collapsed = false;
                        s.narrow_sidebar_expanded = true;
                    } else {
                        s.sidebar_collapsed = true;
                        s.narrow_sidebar_expanded = false;
                    }
                    true
                }
                Some(Shortcut::ToggleRightSidebar) => {
                    s.toggle_right_sidebar();
                    if s.phone_left_settle || s.phone_right_settle {
                        arm_phone_settle(tx);
                    }
                    true
                }
                Some(Shortcut::RenameSession) => {
                    let Some(sid) = s.selected.clone() else { return false };
                    let Some(info) = s.sessions.iter().find(|x| x.id == sid && !x.blank) else { return false };
                    if s.archived.contains(&sid) {
                        return false;
                    }
                    let title = info.title.clone();
                    if s.is_sidebar_collapsed() {
                        s.sidebar_collapsed = false;
                        s.narrow_sidebar_expanded = true;
                    }
                    s.renaming = Some(sid.clone());
                    s.renaming_ws = None;
                    s.archive_armed = None;
                    let mut edit = TextEdit::default();
                    edit.insert(&title);
                    let len = edit.text.len();
                    edit.set_selection(0, len);
                    s.rename_edit = edit;
                    s.pending_focus_key = Some(format!("rename-input-{sid}"));
                    true
                }
                Some(Shortcut::ForkSession) => {
                    let Some(sid) = s.selected.clone() else { return false };
                    if s.sessions.iter().any(|x| x.id == sid && x.blank) || s.timeline.rows.is_empty() {
                        return false;
                    }
                    s.send(Cmd::ForkSession { session_id: sid, at_seq: None });
                    true
                }
                Some(Shortcut::ArchiveSession) => {
                    let Some(sid) = s.selected.clone() else { return false };
                    let Some(info) = s.sessions.iter().find(|x| x.id == sid && !x.blank) else { return false };
                    let sub_running = s.sessions.iter().any(|c| c.is_subagent() && c.parent_id == sid && c.running);
                    let jobs_running = s.selected.as_deref() == Some(sid.as_str())
                        && s.jobs.iter().any(|j| j.status == "running" || j.status == "stopping");
                    let running = info.running || sub_running || jobs_running;
                    if s.archived.contains(&sid) {
                        s.send(Cmd::UnarchiveSession { session_id: sid });
                    } else if running {
                        if s.is_sidebar_collapsed() {
                            s.sidebar_collapsed = false;
                            s.narrow_sidebar_expanded = true;
                        }
                        s.archive_armed = Some(sid);
                    } else {
                        s.pending_archive_stopped = false;
                        s.pending_archive_toast = Some(sid.clone());
                        s.send(Cmd::ArchiveSession { session_id: sid, stop_activity: false });
                    }
                    true
                }
                Some(Shortcut::FocusGuide) => {
                    s.open_guide_tab();
                    true
                }
                Some(Shortcut::SplitRightPane) => {
                    s.split_right_pane();
                    true
                }
                Some(Shortcut::ToggleRightFullscreen) => {
                    s.toggle_right_fullscreen();
                    true
                }
                Some(Shortcut::CloseRightTab) => {
                    if !s.right_sidebar_expanded() {
                        return false;
                    }
                    s.close_active_right_tab();
                    true
                }
                Some(Shortcut::RefreshRightTab) => {
                    if tx.focused().is_some_and(|k| k.starts_with("term-grid-")) || !s.right_sidebar_expanded() {
                        return false;
                    }
                    s.refresh_active_right_tab();
                    true
                }
                Some(Shortcut::OpenWorkspaceFiles) => {
                    s.open_files_tab();
                    true
                }
                Some(Shortcut::NewTerminal) => {
                    s.open_new_terminal_tab(None);
                    true
                }
                Some(Shortcut::NewBrowser) => {
                    s.open_browser_tab(None);
                    true
                }
                Some(Shortcut::FocusSearch) => {
                    if s.is_sidebar_collapsed() {
                        s.sidebar_collapsed = false;
                        s.narrow_sidebar_expanded = true;
                    }
                    s.workspace_search_open = true;
                    tx.focus("session-search", false);
                    true
                }
                Some(Shortcut::FindInChat) => {
                    if tx
                        .focused()
                        .is_some_and(|k| k.starts_with("term-grid-") || k.starts_with("doc-preview-"))
                    {
                        return false;
                    }
                    let full_page = s.view_schedules || s.view_plugins;
                    if !full_page && s.developer_tools && s.view_tab() == ViewTab::Trajectory {
                        tx.focus("traj-search", false);
                        return true;
                    }
                    s.chat_find_open = true;
                    tx.focus("chat-find-input", false);
                    true
                }
                Some(Shortcut::AddWorkspace) => {
                    s.open_dir_picker(settings_view::DirPickerTarget::AddWorkspace);
                    true
                }
                Some(Shortcut::ToggleSettings) | Some(Shortcut::OpenShortcuts) => false,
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
                    let choice = if !s.open_in_app_choice.is_empty() {
                        s.open_in_app_choice.clone()
                    } else {
                        s.open_in_apps
                            .first()
                            .map(|a| a.id.clone())
                            .unwrap_or_else(|| "explorer".to_string())
                    };
                    header::launch_open_in_app(s, &choice, &cwd);
                    true
                }
                None => false,
            }
        });
    let mut base = base;
    if remote_client() {
        let [t, r, b, l] = cx.safe_area();
        base = base.pt(t).pr(r).pb(b.max(cx.keyboard_inset())).pl(l);
    }
    if cols.drawers {
        base = phone_edge_drags(base);
        let [t, r, b, l] = cx.safe_area();
        push_phone_drawers(s, &mut layers, [t, r, b.max(cx.keyboard_inset()), l]);
    }
    rune_kit::root(base, layers)
        .instant_changes()
        .motion(rune::Spring::NONE)
        .hover_motion_within(
            rune::Anim::INSTANT,
            rune::Curve::tween(0.08, crate::theme::DS_EASE),
        )
}


/// 模型选择下拉（rune-kit Select）：catalog 未到/无会话时降级为空占位。
/// 选项值 = "provider/model" 组合串（唯一且能拆回 selectModel 的两半实参），
/// 按 provider 组分组显示。当前值 = 会话投影（timeline.model_spec）或 catalog default。
/// 文件预览 overlay：官方右侧栏资源预览的内联等价（Dialog 模态复用设置面板模式）。
/// 文本走 markdown 围栏（语法高亮零成本）；错误/二进制给引导文案。
/// danger-full-access 风险门：上游 confirm.title "Enable Full access?" 的等价确认。
/// 确认 = 执行挂起的 /permission 命令；取消 = 丢弃。
fn workspace_delete_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let Some((ws_id, title)) = &s.delete_workspace else {
        Dialog::new("workspace-delete-dialog", i18n::tr(&s.locale, "删除工作区", "Remove workspace"))
            .open(false)
            .build(&kit, layers);
        return;
    };
    let confirm_id = ws_id.clone();
    let msg = if i18n::is_en(&s.locale) {
        format!("“{title}” will be removed from the workspaces list. Its folder and conversation history stay intact, and sessions will appear under Ungrouped.")
    } else {
        format!("将把“{title}”从工作区列表中移除。文件夹与会话记录会保留，其会话将显示在“未分组”下。")
    };
    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0)
        .child(
            text(msg)
                .font(type_s14(400.0))
                .color(d.secondary)
                .w_full()
                .wrap(),
        );
    let body = if s.delete_workspace_pending {
        body.child(
            text(i18n::tr(&s.locale, "正在删除工作区…", "Removing workspace…"))
                .font(type_xxs12(400.0))
                .color(d.tertiary),
        )
    } else if let Some(error) = &s.delete_workspace_error {
        let err_msg = if i18n::is_en(&s.locale) {
            format!("Removal failed: {error}")
        } else {
            format!("删除失败：{error}")
        };
        body.child(text(err_msg).font(type_xxs12(400.0)).color(d.error))
    } else {
        body
    };
    let body = body
        .child(
            row()
                .w_full()
                .pt(4.0)
                .gap(8.0)
                .child(spacer())
                .child(
                    row()
                        .key("workspace-delete-cancel")
                        .role("button")
                        .label(i18n::tr(&s.locale, "取消删除工作区", "Cancel workspace removal"))
                        .focusable(!s.delete_workspace_pending)
                        .h(36.0)
                        .px(14.0)
                        .radius(10.0)
                        .center()
                        .border(0.8, d.border_l2)
                        .hover_fill(d.hover)
                        .child(text(i18n::tr(&s.locale, "取消", "Cancel")).font(type_xs13(500.0)).color(d.text))
                        .on_press(|s: &mut State| {
                            if !s.delete_workspace_pending {
                                s.delete_workspace = None;
                                s.delete_workspace_error = None;
                            }
                        }),
                )
                .child(
                    row()
                        .key("workspace-delete-confirm")
                        .role("button")
                        .label(i18n::tr(&s.locale, "确认删除工作区", "Confirm remove workspace"))
                        .focusable(!s.delete_workspace_pending)
                        .h(36.0)
                        .px(14.0)
                        .radius(10.0)
                        .center()
                        .border(0.8, d.border_l2)
                        .hover_fill(d.hover_danger)
                        .child(
                            text(if s.delete_workspace_pending {
                                i18n::tr(&s.locale, "删除中…", "Removing…")
                            } else {
                                i18n::tr(&s.locale, "删除工作区", "Remove workspace")
                            })
                            .font(type_xs13(500.0))
                            .color(if s.delete_workspace_pending { d.tertiary } else { d.error }),
                        )
                        .on_press(move |s: &mut State| {
                            if !s.delete_workspace_pending {
                                s.delete_workspace_pending = true;
                                s.delete_workspace_error = None;
                                s.send(Cmd::DeleteWorkspace { workspace_id: confirm_id.clone() });
                            }
                        }),
                ),
        );
    Dialog::new("workspace-delete-dialog", i18n::tr(&s.locale, "删除工作区", "Remove workspace"))
        .open(true)
        .fit()
        .width(380.0)
        .close_label(i18n::tr(&s.locale, "关闭工作区删除确认", "Close workspace removal dialog"))
        .on_close(|s: &mut State| {
            if !s.delete_workspace_pending {
                s.delete_workspace = None;
                s.delete_workspace_error = None;
            }
        })
        .child(body)
        .build(&kit, layers);
}

pub(crate) fn push_headless_modal<F>(
    key: &str,
    label: &str,
    width: f32,
    radius: f32,
    click_outside: bool,
    panel_content: El,
    on_close: F,
    dark: bool,
    layers: &mut Vec<El>,
) where
    F: Fn(&mut State) + Clone + 'static,
{
    push_headless_modal_pad(
        key,
        label,
        width,
        radius,
        click_outside,
        panel_content,
        on_close,
        dark,
        [24.0, 24.0, 24.0, 24.0],
        layers,
    );
}

pub(crate) fn push_headless_modal_pad<F>(
    key: &str,
    label: &str,
    width: f32,
    radius: f32,
    click_outside: bool,
    panel_content: El,
    on_close: F,
    dark: bool,
    pad: [f32; 4],
    layers: &mut Vec<El>,
) where
    F: Fn(&mut State) + Clone + 'static,
{
    let d = dsw(dark);
    let kit = dsw_kit(dark);
    let panel = kit.elevate(
        panel_content
            .key(format!("{key}-dialog"))
            .role("dialog")
            .label(label.to_string())
            .w_full()
            .max_w(width)
            .shrink()
            .min_h(0.0)
            .radius(radius)
            .clip_rounded(radius)
            .fill(d.layer_2)
            .border(0.5, d.border_l4)
            .animated_changes()
            .transition(rune::Transition::opacity())
            .transition_motion(
                rune::Curve::tween(0.10, crate::theme::DS_EASE),
                rune::Curve::tween(0.06, rune::Easing::EXIT),
            ),
        &kit.elevation.overlay,
    );
    let panel = panel.modal(true, on_close).modal_click_outside(click_outside);
    layers.push(
        el().key(format!("{key}-scrim"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(kit.c.scrim)
            .animated_changes()
            .transition(rune::Transition::opacity())
            .transition_motion(
                rune::Curve::tween(0.10, crate::theme::DS_EASE),
                rune::Curve::tween(0.06, rune::Easing::EXIT),
            )
            .a11y_hidden(),
    );
    layers.push(
        col()
            .key(format!("{key}-layer"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .pt(pad[0])
            .pr(pad[1])
            .pb(pad[2])
            .pl(pad[3])
            .center()
            .child(panel),
    );
}

fn perm_risk_dialog(s: &State, layers: &mut Vec<El>) {
    let from_settings = s.settings_ui.perm_danger_confirm;
    let line_opt = s.perm_risk_pending.clone();
    if !from_settings && line_opt.is_none() {
        return;
    }
    let is_auto = line_opt
        .as_deref()
        .is_some_and(|l| l.ends_with(" auto") || l == "__default_auto__");
    let from_default_preset = from_settings
        || line_opt.as_deref() == Some("__default__")
        || line_opt.as_deref() == Some("__default_auto__");
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let ack = s.perm_risk_ack;
    let perm_rev = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("permission"))
        .map(|v| v.revision);
    let title_copy = if is_auto {
        i18n::tr(&s.locale, "确认启用自动审查（实验）？", "Enable Auto review (experimental)?")
    } else {
        i18n::tr(&s.locale, "确认启用完全权限？", "Enable Full access?")
    };
    let body_copy = if is_auto {
        i18n::tr(
            &s.locale,
            "自动审查不使用沙箱。每次原生工具调用和 PTC 内层调用前，都会由与当前 agent 相同的模型进行审查；审查拒绝的调用由你批准或拒绝。此功能仍属实验性，可能误放行或误拒绝，并会消耗额外 token。",
            "Auto review runs without a sandbox. Every native tool call and nested PTC call is reviewed by the same model as the current agent; denied calls wait for your approval or rejection. This feature is experimental, may allow or deny inaccurately, and consumes extra tokens.",
        )
    } else if from_default_preset && matches!(line_opt.as_deref(), None | Some("__default__")) {
        i18n::tr(
            &s.locale,
            "启用完全权限后，新会话将减少确认步骤，并且可以直接执行更多操作，包括敏感操作、文件修改或外部命令。仅建议在你信任后续任务时使用。",
            "With Full access enabled, new sessions will require fewer confirmations and can directly perform sensitive operations, file edits, or external commands. Recommended only when you trust upcoming tasks.",
        )
    } else {
        i18n::tr(
            &s.locale,
            "启用完全权限后，智能体将减少确认步骤，并且可以直接执行更多操作，包括敏感操作、文件修改或外部命令。仅建议在你信任当前任务时使用。",
            "With Full access enabled, the agent will require fewer confirmations and can directly perform sensitive operations, file edits, or external commands. Recommended only when you trust the current task.",
        )
    };
    let ack_copy = if is_auto {
        i18n::tr(&s.locale, "我已了解这些风险，并愿意继续", "I understand these risks and want to proceed")
    } else {
        i18n::tr(&s.locale, "我已了解风险，并愿意继续", "I understand the risks and want to proceed")
    };
    let enable_copy = if is_auto {
        i18n::tr(&s.locale, "启用自动审查", "Enable Auto review")
    } else {
        i18n::tr(&s.locale, "启用完全权限", "Enable Full access")
    };

    let header = row()
        .w_full()
        .pt(22.0)
        .pr(14.0)
        .pb(12.0)
        .pl(24.0)
        .center_y()
        .child(text(title_copy).font(type_s16(500.0)).color(d.text))
        .child(spacer())
        .child(
            row()
                .key("perm-risk-close")
                .role("button")
                .label(i18n::tr(&s.locale, "关闭风险确认", "Close risk confirmation"))
                .focusable(true)
                .w(28.0)
                .h(28.0)
                .radius(8.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 14.0).color(d.secondary))
                .on_press(|s: &mut State| {
                    s.perm_risk_ack = false;
                    s.perm_risk_pending = None;
                    s.settings_ui.perm_danger_confirm = false;
                }),
        );

    let warning = row()
        .w_full()
        .gap(10.0)
        .child(el().pt(2.0).child(icon(&icons::WARNING_TRIANGLE, 18.0).color(d.error)))
        .child(
            text(body_copy)
                .font(type_s14(400.0))
                .color(d.secondary)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );

    let checkbox = row().w_full().pt(20.0).child(
        rune_kit::Checkbox::new(ack)
            .label(ack_copy)
            .on_toggle(|s: &mut State| s.perm_risk_ack = !s.perm_risk_ack)
            .build(&kit),
    );

    let line_c = line_opt.clone();
    let footer = row()
        .w_full()
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .gap(8.0)
        .center_y()
        .child(spacer())
        .child(
            row()
                .key("perm-risk-cancel")
                .role("button")
                .label(i18n::tr(&s.locale, "取消权限切换", "Cancel permission change"))
                .focusable(true)
                .h(36.0)
                .min_w(72.0)
                .px(14.0)
                .radius(12.0)
                .center()
                .border(0.5, d.border_l3)
                .hover_fill(d.hover)
                .child(text(i18n::tr(&s.locale, "取消", "Cancel")).font(type_s14(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.perm_risk_ack = false;
                    s.perm_risk_pending = None;
                    s.settings_ui.perm_danger_confirm = false;
                }),
        )
        .child(
            row()
                .key("perm-risk-confirm")
                .role("button")
                .label(if i18n::is_en(&s.locale) {
                    format!("Confirm {enable_copy}")
                } else {
                    format!("确认{enable_copy}")
                })
                .focusable(ack)
                .h(36.0)
                .min_w(136.0)
                .px(14.0)
                .radius(12.0)
                .center()
                .fill(if ack { d.brand_primary } else { d.brand_primary.alpha(0.35) })
                .hover_fill(if ack { d.brand_primary_hover } else { d.brand_primary.alpha(0.35) })
                .child(
                    text(enable_copy)
                        .font(type_s14(500.0))
                        .color(d.inverted_fg),
                )
                .on_press(move |s: &mut State| {
                    if !s.perm_risk_ack {
                        return;
                    }
                    let target_preset = if is_auto { "auto" } else { "danger-full-access" };
                    if from_default_preset && matches!(line_c.as_deref(), None | Some("__default__") | Some("__default_auto__")) {
                        s.default_permission = target_preset.to_string();
                        save_settings(s);
                        s.send(Cmd::MutateSettings {
                            ns: "permission".into(),
                            ops: json!([{"op": "set", "path": ["defaultPreset"], "value": target_preset}]),
                            expected_revision: perm_rev,
                        });
                    } else if let Some(line) = &line_c
                        && let Some(sid) = s.selected.clone()
                    {
                        s.send(Cmd::RunCommand { session_id: sid, line: line.clone() });
                    }
                    s.perm_risk_ack = false;
                    s.perm_risk_pending = None;
                    s.settings_ui.perm_danger_confirm = false;
                }),
        );

    let panel_content = col()
        .w_full()
        .child(header)
        .child(col().w_full().px(24.0).pt(8.0).child(warning).child(checkbox))
        .child(footer);

    push_headless_modal(
        "perm-risk",
        title_copy,
        440.0,
        28.0,
        true,
        panel_content.into(),
        |s: &mut State| {
            s.perm_risk_ack = false;
            s.perm_risk_pending = None;
            s.settings_ui.perm_danger_confirm = false;
        },
        s.dark,
        layers,
    );
}

fn sign_out_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.sign_out_dialog_open {
        return;
    }
    let d = dsw(s.dark);
    let header = row()
        .w_full()
        .pt(22.0)
        .pr(14.0)
        .pb(12.0)
        .pl(24.0)
        .center_y()
        .child(text(i18n::tr(&s.locale, "退出登录", "Log out")).font(type_s16(500.0)).color(d.text))
        .child(spacer())
        .child(
            row()
                .key("sign-out-close")
                .role("button")
                .label(i18n::tr(&s.locale, "关闭退出登录确认", "Close log out confirmation"))
                .focusable(true)
                .w(28.0)
                .h(28.0)
                .radius(8.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 14.0).color(d.secondary))
                .on_press(|s: &mut State| s.sign_out_dialog_open = false),
        );
    let mut body = col()
        .w_full()
        .px(24.0)
        .pt(4.0)
        .gap(10.0)
        .child(
            text(i18n::tr(
                &s.locale,
                "退出登录不会丢失任何数据，你仍可以登录此账号。",
                "Logging out won't lose any data. You can always sign back into this account.",
            ))
            .font(type_s14(400.0))
            .color(d.secondary)
            .w_full()
            .wrap(),
        );
    if s.sign_out_has_running_tasks == Some(Some(true)) {
        body = body.child(
            row()
                .key("sign-out-running-warn")
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.8, d.warn.alpha(0.35))
                .child(icon(&icons::WARNING_TRIANGLE, 15.0).color(d.warn_label))
                .child(
                    text(i18n::tr(
                        &s.locale,
                        "当前仍有正在运行的任务在使用此 DeepSeek 账号，退出登录将导致这些任务中断或失败。",
                        "Active tasks are still using this DeepSeek account. Logging out will interrupt or fail them.",
                    ))
                    .font(type_xxs12(500.0))
                    .color(d.warn_label)
                    .w_full()
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
    } else if s.sign_out_has_running_tasks == Some(None) {
        body = body.child(
            row()
                .key("sign-out-running-unknown")
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.8, d.warn.alpha(0.35))
                .child(icon(&icons::WARNING_TRIANGLE, 15.0).color(d.warn_label))
                .child(
                    text(i18n::tr(
                        &s.locale,
                        "无法确认是否有正在运行的任务，退出登录可能中断正在进行的任务。",
                        "Unable to confirm whether tasks are running. Logging out may interrupt active tasks.",
                    ))
                    .font(type_xxs12(500.0))
                    .color(d.warn_label)
                    .w_full()
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
    } else if s.sign_out_has_running_tasks.is_none() {
        body = body.child(
            row()
                .key("sign-out-running-checking")
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.layer_2)
                .border(0.8, d.border_l2)
                .child(icon(&icons::CLOCK, 15.0).color(d.secondary))
                .child(
                    text(i18n::tr(
                        &s.locale,
                        "正在检查运行中的任务…",
                        "Checking running tasks…",
                    ))
                    .font(type_xxs12(400.0))
                    .color(d.secondary)
                    .w_full()
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
    }
    let footer = row()
        .w_full()
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .gap(8.0)
        .center_y()
        .child(spacer())
        .child(
            row()
                .key("sign-out-cancel")
                .role("button")
                .label(i18n::tr(&s.locale, "取消退出登录", "Cancel log out"))
                .focusable(true)
                .h(36.0)
                .min_w(72.0)
                .px(14.0)
                .radius(12.0)
                .center()
                .border(0.5, d.border_l3)
                .hover_fill(d.hover)
                .child(text(i18n::tr(&s.locale, "取消", "Cancel")).font(type_s14(400.0)).color(d.text))
                .on_press(|s: &mut State| s.sign_out_dialog_open = false),
        )
        .child(
            row()
                .key("sign-out-confirm")
                .role("button")
                .label(i18n::tr(&s.locale, "确认退出登录", "Confirm log out"))
                .focusable(true)
                .h(36.0)
                .min_w(88.0)
                .px(14.0)
                .radius(12.0)
                .center()
                .fill(d.brand_primary)
                .hover_fill(d.brand_primary_hover)
                .child(text(i18n::tr(&s.locale, "退出登录", "Log out")).font(type_s14(500.0)).color(d.inverted_fg))
                .on_press(|s: &mut State| {
                    s.sign_out_dialog_open = false;
                    s.send(Cmd::AccountSignOut);
                }),
        );
    let panel_content = col().w_full().child(header).child(body).child(footer);
    push_headless_modal(
        "sign-out",
        i18n::tr(&s.locale, "退出登录", "Log out"),
        380.0,
        28.0,
        true,
        panel_content.into(),
        |s: &mut State| s.sign_out_dialog_open = false,
        s.dark,
        layers,
    );
}

fn feedback_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let dialog_title = i18n::tr(&s.locale, "提交反馈", "Submit feedback");
    if !s.feedback_dialog_open {
        Dialog::new("feedback-dialog", dialog_title).open(false).build(&kit, layers);
        return;
    }
    let mut cats = row().w_full().gap(6.0).flex_wrap().center_y();
    for (val, zh, en) in [
        ("task-result", "任务效果", "Task result"),
        ("tool-call", "工具调用", "Tool call"),
        ("ui", "界面交互", "UI & interaction"),
        ("other", "其他", "Other"),
    ] {
        let label = i18n::tr(&s.locale, zh, en);
        let on = s.feedback_category == val;
        let val_s = val.to_string();
        let cat_a11y = if i18n::is_en(&s.locale) {
            format!("Feedback category {label}")
        } else {
            format!("反馈分类 {label}")
        };
        cats = cats.child(
            row()
                .key(format!("feedback-cat-{val}"))
                .role("button")
                .label(cat_a11y)
                .focusable(true)
                .h(26.0)
                .px(10.0)
                .radius(13.0)
                .center_y()
                .fill(if on { d.blue.alpha(0.16) } else { d.hover })
                .border(0.8, if on { d.blue } else { d.border_l2 })
                .child(
                    text(label)
                        .font(type_xxs12(if on { 500.0 } else { 400.0 }))
                        .color(if on { d.blue } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    s.feedback_category = val_s.clone();
                }),
        );
    }

    let input_box = col()
        .w_full()
        .px(10.0)
        .py(10.0)
        .radius(10.0)
        .fill(d.input)
        .border(0.8, d.border_l2)
        .child(
            text_input(&s.feedback_edit, type_xs13(400.0))
                .key("feedback-input")
                .label(i18n::tr(&s.locale, "反馈内容", "Feedback message"))
                .w_full()
                .min_h(88.0)
                .color(d.text)
                .placeholder(
                    i18n::tr(&s.locale, "描述你遇到的问题或建议…", "Describe the issue or suggestion…"),
                    d.caption,
                )
                .on_edit(|s: &mut State| &mut s.feedback_edit),
        );

    let actions = row()
        .w_full()
        .gap(8.0)
        .child(spacer())
        .child(
            row()
                .key("feedback-cancel")
                .role("button")
                .label(i18n::tr(&s.locale, "取消反馈", "Cancel feedback"))
                .focusable(true)
                .h(30.0)
                .px(12.0)
                .radius(8.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l2)
                .child(text(i18n::tr(&s.locale, "取消", "Cancel")).font(type_xs13(500.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.feedback_dialog_open = false;
                }),
        )
        .child(
            row()
                .key("feedback-submit")
                .role("button")
                .label(dialog_title)
                .focusable(true)
                .h(30.0)
                .px(14.0)
                .radius(8.0)
                .center_y()
                .fill(d.blue)
                .child(text(i18n::tr(&s.locale, "提交", "Submit")).font(type_xs13(500.0)).color(d.inverted_fg))
                .on_press(|s: &mut State| {
                    let Some(session_id) = s.selected.clone() else {
                        show_toast(
                            s,
                            i18n::tr(&s.locale, "请先打开一个会话再提交反馈", "Open a chat session first to submit feedback"),
                        );
                        return;
                    };
                    let trimmed = s.feedback_edit.text.trim().to_string();
                    let text_opt = if trimmed.is_empty() { None } else { Some(trimmed) };
                    let cat_opt = if s.feedback_category.is_empty() {
                        None
                    } else {
                        Some(s.feedback_category.clone())
                    };
                    s.send(Cmd::SessionFeedback {
                        session_id,
                        category: cat_opt,
                        text: text_opt,
                    });
                    s.feedback_edit = TextEdit::default();
                    s.feedback_dialog_open = false;
                }),
        );

    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0)
        .child(
            text(i18n::tr(&s.locale, "帮助我们改进 DeepSeek Harness。", "Help us improve DeepSeek Harness."))
                .font(type_xs13(400.0))
                .color(d.secondary),
        )
        .child(cats)
        .child(input_box)
        .child(actions);

    Dialog::new("feedback-dialog", dialog_title)
        .open(true)
        .fit()
        .width(440.0)
        .close_label(i18n::tr(&s.locale, "关闭反馈", "Close feedback"))
        .on_close(|s: &mut State| s.feedback_dialog_open = false)
        .child(body)
        .build(&kit, layers);
}

fn image_lightbox_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let close_img_lbl = i18n::tr(&s.locale, "关闭图片预览", "Close image preview");
    let img_title = i18n::tr(&s.locale, "图片预览", "Image preview");
    if let Some((key, att_name)) = s.lightbox_attachment.clone() {
        if let Some((px, size, byte_len)) = s.attachment_pixels.get(&key) {
            let (w, h) = if size.0 == 0 || size.1 == 0 {
                (240.0, 240.0)
            } else {
                let fw = size.0 as f32;
                let fh = size.1 as f32;
                let scale = (640.0 / fw).min(440.0 / fh).min(1.0);
                ((fw * scale).max(64.0), (fh * scale).max(64.0))
            };
            let mut frame = el().size(w, h).radius(8.0).clip_rounded(8.0).fill(d.hover);
            if px.size() != (0, 0) {
                frame = frame.pixels(px);
            }
            let meta = format!("{}×{} · {:.1} KB", size.0, size.1, *byte_len as f64 / 1024.0);
            let body = col()
                .w_full()
                .px(20.0)
                .pb(20.0)
                .gap(10.0)
                .child(row().w_full().center().child(frame))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text(meta).font(type_xxs12(400.0)).color(d.tertiary)),
                );
            Dialog::new("image-lightbox-dialog", att_name)
                .open(true)
                .fit()
                .width(680.0)
                .close_label(close_img_lbl)
                .on_close(|s: &mut State| s.lightbox_attachment = None)
                .child(body)
                .build(&kit, layers);
            return;
        }
        Dialog::new("image-lightbox-dialog", att_name)
            .open(false)
            .build(&kit, layers);
        return;
    }
    let Some(idx) = s.image_lightbox else {
        Dialog::new("image-lightbox-dialog", img_title).open(false).build(&kit, layers);
        return;
    };
    let Some(pi) = s.pending_images.get(idx) else {
        Dialog::new("image-lightbox-dialog", img_title).open(false).build(&kit, layers);
        return;
    };
    let (w, h) = if pi.size.0 == 0 || pi.size.1 == 0 {
        (240.0, 240.0)
    } else {
        let fw = pi.size.0 as f32;
        let fh = pi.size.1 as f32;
        let scale = (640.0 / fw).min(440.0 / fh).min(1.0);
        ((fw * scale).max(64.0), (fh * scale).max(64.0))
    };
    let mut frame = el().size(w, h).radius(8.0).clip_rounded(8.0).fill(d.hover);
    if pi.pixels.size() != (0, 0) {
        frame = frame.pixels(&pi.pixels);
    }
    let meta = format!(
        "{}×{} · {:.1} KB",
        pi.size.0,
        pi.size.1,
        pi.data.len() as f64 / 1024.0
    );
    let remove_lbl = i18n::tr(&s.locale, "移除图片", "Remove image");
    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(10.0)
        .child(row().w_full().center().child(frame))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(meta).font(type_xxs12(400.0)).color(d.tertiary))
                .child(spacer())
                .child(
                    row()
                        .key("lightbox-remove-image")
                        .role("button")
                        .label(remove_lbl)
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(8.0)
                        .center_y()
                        .hover_fill(d.hover_danger)
                        .border(0.8, d.border_l2)
                        .child(text(remove_lbl).font(type_xs13(500.0)).color(d.error))
                        .on_press(move |s: &mut State| {
                            if idx < s.pending_images.len() {
                                s.pending_images.remove(idx);
                            }
                            s.image_lightbox = None;
                        }),
                ),
        );
    Dialog::new("image-lightbox-dialog", img_title)
        .open(true)
        .fit()
        .width(680.0)
        .close_label(close_img_lbl)
        .on_close(|s: &mut State| s.image_lightbox = None)
        .child(body)
        .build(&kit, layers);
}

fn preview_dialog(s: &State, layers: &mut Vec<El>) {
    let t = tok::theme(s.dark);
    let kit = dsw_kit(s.dark);
    let pv_title = i18n::tr(&s.locale, "文件预览", "File preview");
    let Some((path, content, truncated)) = &s.preview else {
        Dialog::new("preview-dialog", pv_title).open(false).build(&kit, layers);
        return;
    };
    let body_content = match content {
        Ok(body_text) => {
            let lang = files_panel::ext_lang(path);
            let fence = format!("```{lang}
{body_text}
```");
            let style = timeline::md_style(s.dark);
            let rendered = Markdown::new(fence.as_str())
                .selectable(true)
                .wrap_anywhere(true)
                .render(&style)
                .min_w(0.0);
            let mut c = col().w_full().child(rendered);
            if *truncated {
                c = c.child(
                    text(i18n::tr(
                        &s.locale,
                        "—— 512KB 截断，完整内容请在文件夹中打开 ——",
                        "— Truncated at 512 KB. Open in folder to view full file —",
                    ))
                    .font(type_::LABEL)
                    .color(tok::accent(3, s.dark)),
                );
            }
            c
        }
        Err(msg) => col().w_full().child(text(msg.clone()).font(type_::BODY).color(tok::accent(2, s.dark))),
    };
    let path_c = path.clone();
    let reveal_lbl = i18n::tr(&s.locale, "在文件夹中显示", "Reveal in folder");
    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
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
                        .label(reveal_lbl)
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(4.0)
                        .center_y()
                        .fill(t.control_off.alpha(0.5))
                        .child(text(reveal_lbl).font(type_::LABEL).color(t.text))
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
    Dialog::new("preview-dialog", pv_title)
        .open(true)
        .fit()
        .width(680.0)
        .close_label(i18n::tr(&s.locale, "关闭预览", "Close preview"))
        .on_close(|s: &mut State| s.preview = None)
        .child(body)
        .build(&kit, layers);
}

/// modelCatalog 搜索的 ordered-subsequence 命中位置（上游 rankByName 的简化等价面）。
/// 返回（是否前缀命中，首字符命中位置）：排序时前缀优先、越早命中越前、目录序兜底。
pub(crate) fn model_query_rank(name: &str, query: &str) -> Option<(u8, usize)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some((0, 0));
    }
    let n = name.to_lowercase();
    let prefix = n.starts_with(&q);
    let mut qc = q.chars().peekable();
    let mut first = None;
    for (pos, ch) in n.chars().enumerate() {
        if Some(&ch) == qc.peek() {
            if first.is_none() {
                first = Some(pos);
            }
            qc.next();
            if qc.peek().is_none() {
                break;
            }
        }
    }
    if qc.peek().is_some() {
        None
    } else {
        Some((if prefix { 0 } else { 1 }, first.unwrap_or(usize::MAX)))
    }
}

pub(crate) fn model_nav_cell_in(key: String, label: &str, value: &str, dark: bool, locale: &str) -> El {
    let d = dsw(dark);
    let aria = if i18n::is_en(locale) {
        format!("{label}, current {value}")
    } else {
        format!("{label}，当前 {value}")
    };
    row()
        .key(key)
        .role("menuitem")
        .label(aria)
        .focusable(true)
        .min_w(224.0)
        .h(34.0)
        .px(8.0)
        .gap(6.0)
        .radius(8.0)
        .center_y()
        .hover_fill(d.hover)
        .focus_highlight(d.hover)
        .child(text(label.to_string()).font(type_xs13(400.0)).color(d.text))
        .child(spacer())
        .child(text(value.to_string()).font(type_xs13(400.0)).color(d.tertiary).truncate())
        .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(d.tertiary))
}

/// 官方 model/effort option row：13px 文本 + 右端 14px check。
pub(crate) fn model_option_row(key: String, label: &str, checked: bool, dark: bool) -> El {
    let d = dsw(dark);
    row()
        .key(key)
        .role("menuitemradio")
        .label(label.to_string())
        .focusable(true)
        .checked(checked)
        .min_w(224.0)
        .min_h(34.0)
        .px(7.0)
        .py(5.0)
        .gap(6.0)
        .radius(8.0)
        .center_y()
        .hover_fill(d.hover)
        .focus_highlight(d.hover)
        .child(text(label.to_string()).font(type_xs13(400.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
        .child(
            el()
                .w(14.0)
                .h(14.0)
                .center()
                .child(icon(&icons::CHECK, 14.0).color(d.text).opacity(if checked { 1.0 } else { 0.0 })),
        )
}

/// 回放 smoke 捕获的真实帧（%TEMP%/dsh-shell-capture.jsonl 里 follow 流的 item），
/// 让 headless 快照渲染出与 live 完全一致的时间线，供端到端核对。
fn demo_ago_ms(minutes: u64) -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_millis() as u64).saturating_sub(minutes.saturating_mul(60_000)))
        .unwrap_or(0)
}

fn replay_scene(s: &mut State) {
    s.conn = Conn::Ready(65278);
    s.sessions = vec![
        SessionInfo { id: "session-82fa844f-dc88-45b5-a135-78a9eb08ffd3".into(), title: "Count from 1 to 30".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(12), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "session-207516fa-99f6-44da-9b09-50c9d2864eb4".into(), title: "Ocean essay writing request".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(45), parent_id: String::new(), origin: String::new() },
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
        // 会话时间线帧的判别特征是 payload type ∈ {snapshot, event, assistant-stream, projection}。
        let ty = inner.get("type").and_then(serde_json::Value::as_str).unwrap_or("");
        if !matches!(ty, "snapshot" | "event" | "assistant-stream" | "projection") {
            continue;
        }
        s.timeline.fold(&inner);
    }
}

/// demo 场景：fold 合成事件走真实 reducer 路径，覆盖 round-2 全部视觉要素——
/// 用户/助手/思考/工具合并行、待决+已决审批卡片、工作指示行。
fn collapsed_scene(s: &mut State) {
    demo_scene(s);
    s.sidebar_collapsed = true;
}

fn demo_scene(s: &mut State) {
    use serde_json::json;
    s.conn = Conn::Ready(57760);
    s.sessions = vec![
        SessionInfo { id: "01JZX4A1demo0001".into(), title: "重构 wire 客户端".into(), running: true, blank: false, cwd: "C:/projects/dsh-desktop".into(), updated_at: demo_ago_ms(2), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0sub".into(), title: "探索代码库结构".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(1), parent_id: "01JZX4A1demo0001".into(), origin: "subagent".into() },
        SessionInfo { id: "01JZX4A1demo0002".into(), title: "Rust 里怎么写状态机".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(35), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0003".into(), title: String::new(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(60 * 3), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0004".into(), title: "老标题：布线整理".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(60 * 26), parent_id: String::new(), origin: String::new() },
    ];
    s.selected = Some("01JZX4A1demo0001".into());
    let ev = |ety: &str, data: serde_json::Value| {
        json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
    };
    s.timeline.fold(&json!({
        "type": "snapshot", "header": {"version": 4}, "cursor": 4, "hasMore": true,
        "projections": {"values": {"title": "重构 wire 客户端"}},
        "records": [
            {"type":"event","event":{"type":"turn/start","seq":0,"time":1000,"data":{"turn":1}}},
            {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                "content":[{"type":"text","text":"帮我把这个 RPC 客户端改成复用连接"}],
                "source":{"kind":"user","rpcId":"r1"},"role":"user"}}},
        ],
    }));
    s.timeline.fold(&ev("request/header", json!({"model": "step-5", "provider": "stepfun"})));
    s.timeline.fold(&json!({"type":"event","event":{"type":"step/start","seq":2,"time":1010,"data":{"turn":1,"step":1}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"assistant/message","seq":3,"time":1180,"data":{
        "turn": 1, "step": 1,
        "usage": {"inputTokens": 920, "outputTokens": 110, "cacheReadTokens": 400, "reasoningTokens": 32},
        "message": {"role": "assistant", "id": "demo-msg-step1", "content": [
            {"type": "reasoning", "text": "用户想要复用连接。先看看 http.rs 里现在怎么写的……"},
            {"type": "tool-call", "id": "call-demo-1", "name": "read", "arguments": "{\"file_path\":\"src/http.rs\"}"},
            {"type": "tool-call", "id": "call-demo-ptc", "name": "run_code", "arguments": "{\"language\":\"python\",\"code\":\"grep('TcpStream', 'src/')\"}"}
        ]}
    }}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool/ptc-dispatch-start","seq":4,"time":1220,"data":{
        "parentCallId": "call-demo-ptc", "subCallId": "sub-grep-1", "name": "grep",
        "arguments": {"pattern": "TcpStream", "path": "src/"}
    }}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool/ptc-dispatch","seq":5,"time":1280,"data":{
        "parentCallId": "call-demo-ptc", "subCallId": "sub-grep-1", "name": "grep",
        "arguments": {"pattern": "TcpStream", "path": "src/"},
        "content": "src/http.rs:12: TcpStream::connect"
    }}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool/result","seq":6,"time":1310,"data":{
        "turn": 1, "step": 1,
        "message": {"role": "tool", "toolCallId": "call-demo-ptc",
            "content": [{"type": "text", "text": "Found 1 match in src/http.rs"}], "isError": false}
    }}}));
    // 已决审批（历史）：展示决议态。
    s.timeline.fold(&ev("approval/asked", json!({
        "id": "appr-demo-old", "toolName": "pwsh", "callId": "call-demo-old",
        "reason": "escalate sandbox to danger-full-access: 读取系统时钟",
    })));
    s.timeline.fold(&ev("approval/decided", json!({"id": "appr-demo-old", "outcome": "allowed-once"})));
    // 工具结果并入调用行（实证主路径）。
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool/result","seq":7,"time":1350,"data":{
        "turn": 1, "step": 1,
        "message": {"role": "tool", "toolCallId": "call-demo-1",
            "content": [{"type": "text", "text": "use std::net::TcpStream;\nuse std::io::{Read, Write};\n\n/// 每次调用新建连接的朴素实现。\npub fn get(port: u16, path: &str) -> std::io::Result<String> {\n    let mut stream = TcpStream::connect((\"127.0.0.1\", port))?;\n    let req = format!(\"GET {} HTTP/1.0\\r\\n\\r\\n\", path);\n    stream.write_all(req.as_bytes())?;\n    let mut buf = String::new();\n    stream.read_to_string(&mut buf)?;\n    Ok(buf)\n}"}], "isError": false},
    }}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"step/end","seq":8,"time":1400,"data":{"turn":1,"step":1}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"step/start","seq":9,"time":1420,"data":{"turn":1,"step":2}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"assistant/message","seq":10,"time":1580,"data":{
        "turn": 1, "step": 2,
        "usage": {"inputTokens": 1240, "outputTokens": 260, "cacheReadTokens": 840, "reasoningTokens": 45},
        "message": {"role": "assistant", "id": "demo-msg-1", "content": [
            {"type": "text", "text": "已完成 `http.rs` 连接复用改造分析：单次握手延迟约 $\\Delta t = 1.4\\text{ ms}$，总吞吐按公式估算：\n\n$$T_{\\text{total}} = T_{\\text{TTFT}} + \\frac{N}{v}$$\n\n```mermaid\nflowchart LR\n    Req[\"RPC 请求\"] --> Pool{\"连接池命中?\"}\n    Pool -->|是| Reuse[\"复用长连接\"]\n    Pool -->|否| Dial[\"新建 TcpStream\"]\n```\n\n```rust\npub fn acquire(pool: &mut Pool) -> Conn {\n    pool.pop().unwrap_or_else(Conn::connect)\n}\n```"}
        ]}
    }}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"step/end","seq":11,"time":1820,"data":{"turn":1,"step":2}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool-workflow/run-start","seq":12,"time":1840,"data":{"runId":"wf-demo","name":"代码核验工作流"}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool-workflow/agent-start","seq":13,"time":1850,"data":{"runId":"wf-demo","seq":1,"label":"检查连接池并发安全","phase":"audit","childId":"child-1"}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool-workflow/agent-end","seq":14,"time":1960,"data":{"runId":"wf-demo","seq":1,"outcome":"completed"}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"tool-workflow/run-end","seq":15,"time":1980,"data":{"runId":"wf-demo","stopReason":"completed"}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"llm/retry","seq":16,"time":2000,"data":{"turn":1,"step":2,"retry":1,"maxRetries":3,"delayMs":800,"mode":"backoff","failure":{"message":"transient timeout"}}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"workspace/changes","seq":17,"time":2040,"data":{"turn":1,"files":["src/http.rs","src/pool.rs"]}}}));
    s.timeline.fold(&json!({"type":"event","event":{"type":"turn/end","seq":18,"time":2200,"data":{"turn":1,"reason":{"kind":"completed"}}}}));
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
        answered: Some(true),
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
    s.pending_uploads.push(PendingUpload {
        local_id: 1,
        name: "main.rs".into(),
        bytes: vec![0u8; 42_000].into(),
        status: UploadStatus::Ready("demo-receipt-1".into()),
    });
    s.pending_uploads.push(PendingUpload {
        local_id: 2,
        name: "design.pdf".into(),
        bytes: vec![0u8; 1_280_000].into(),
        status: UploadStatus::Ready("demo-receipt-2".into()),
    });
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
            data: vec![137u8, 80, 78, 71].into(),
            media_type: "image/png".into(),
            name: "demo.png".into(),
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

    // Wave 2 投影视觉实证：GoalBar / Plan / SubagentCatalog / ContextPressure+Breakdown / SessionStats。
    s.goal_armed = true;
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "goal",
        "value": {
            "goal": {
                "id": "g-demo",
                "revision": 1,
                "objective": "重构 wire 客户端为 keep-alive 连接池并补齐回归测试",
                "phase": "running",
                "maxGoalRounds": 10
            },
            "roundsStarted": 2,
            "activation": "armed"
        }
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "plan",
        "value": { "active": true }
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "subagentCatalog",
        "value": [
            { "id": "01JZX4A1demo0sub", "mode": "continuable", "label": "探索代码库结构", "createdAt": 350 }
        ]
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "contextPressure",
        "value": { "projectedTokens": 38400, "contextWindow": 128000 }
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "contextBreakdown",
        "value": { "systemTokens": 6200, "toolsTokens": 8400, "messageTokens": 23800 }
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "tokenUsage",
        "value": {
            "uncachedInputTokens": 24000,
            "outputTokens": 3800,
            "cacheReadTokens": 12000,
            "cacheWriteTokens": 2400
        }
    }));
    s.timeline.fold(&json!({
        "type": "projection",
        "key": "sessionStats",
        "value": {
            "turns": 2,
            "steps": 5,
            "llmMs": 4200,
            "toolMs": 1150,
            "ttftMs": 920,
            "ttftSteps": 2,
            "decodeMs": 3100,
            "decodeTokens": 186
        }
    }));
    s.open_in_apps = vec![
        net::OpenInAppInfo { id: "explorer".into(), icon_png: None },
        net::OpenInAppInfo { id: "vscode".into(), icon_png: None },
        net::OpenInAppInfo { id: "cursor".into(), icon_png: None },
    ];
    s.open_in_app_choice = "explorer".into();
    s.catalog = Some(net::CatalogInfo {
        default_spec: Some("stepfun/step-5".into()),
        groups: vec![
            net::CatalogGroup {
                id: "stepfun".into(),
                name: "StepFun".into(),
                models: vec![
                    net::CatalogModel { id: "step-5".into(), name: "Step 5".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "step-5-preview".into(), name: "Step 5 Preview".into(), efforts: vec![], default_effort: None },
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
        ],
    });
    s.changes_summaries.insert(
        17,
        Ok(net::ChangesSummary {
            seq: 17,
            turn: 1,
            total: 2,
            added: 18,
            deleted: 4,
            files: vec![
                net::ChangedFileEntry {
                    path: "src/http.rs".into(),
                    display: "src/http.rs".into(),
                    added: 12,
                    deleted: 4,
                    binary: false,
                    oversized: false,
                },
                net::ChangedFileEntry {
                    path: "src/pool.rs".into(),
                    display: "src/pool.rs".into(),
                    added: 6,
                    deleted: 0,
                    binary: false,
                    oversized: false,
                },
            ],
        }),
    );
    s.changes_diffs.insert(
        (17, 0),
        Ok(net::ChangesDiff {
            seq: 17,
            index: 0,
            kind: "text".into(),
            path: "src/http.rs".into(),
            display: "src/http.rs".into(),
            before: true,
            after: true,
            coarse: false,
            hunks: vec![net::ChangesDiffHunk {
                old_start: 1,
                old_lines: 4,
                new_start: 1,
                new_lines: 6,
                lines: vec![
                    " pub fn get(pool: &mut Pool, path: &str) -> Result<String> {".into(),
                    "-    let mut stream = TcpStream::connect((\"127.0.0.1\", port))?;".into(),
                    "+    let mut stream = pool.acquire()?;".into(),
                    " }".into(),
                ],
            }],
        }),
    );
}

fn trajectory_scene(s: &mut State) {
    demo_scene(s);
    s.set_view_tab(ViewTab::Trajectory);
    s.traj_selected = s
        .timeline
        .trajectory
        .iter()
        .find(|t| t.kind == reduce::TrajKind::Tool)
        .or_else(|| s.timeline.trajectory.first())
        .map(|t| t.id);
}

fn seed_rightbar_common(s: &mut State, left_tab: usize, right_tab: usize) {
    demo_scene(s);
    s.window_width = 1100.0;
    s.window_height = 760.0;
    let sid = s.selected.clone().unwrap_or_default();
    let root = "C:\\sensorsdata\\main\\program\\DSH-Desktop\\rune".to_string();
    s.right_dock.width_user = None;
    s.right_dock.width = 680.0;

    let mut tree = files_panel::FilesTreeState::new(root.clone());
    tree.expanded_dirs.insert(format!("{root}\\src"));
    tree.listings.insert(
        root.clone(),
        Ok(net::WorkspaceDirListing {
            path: root.clone(),
            truncated: false,
            entries: vec![
                net::WorkspaceDirEntry { name: "src".into(), kind: "directory".into(), size: None },
                net::WorkspaceDirEntry { name: "Cargo.toml".into(), kind: "file".into(), size: Some(1240) },
                net::WorkspaceDirEntry { name: "README.md".into(), kind: "file".into(), size: Some(3480) },
                net::WorkspaceDirEntry { name: "metrics.csv".into(), kind: "file".into(), size: Some(620) },
            ],
        }),
    );
    tree.listings.insert(
        format!("{root}\\src"),
        Ok(net::WorkspaceDirListing {
            path: format!("{root}\\src"),
            truncated: false,
            entries: vec![
                net::WorkspaceDirEntry { name: "http.rs".into(), kind: "file".into(), size: Some(4120) },
                net::WorkspaceDirEntry { name: "pool.rs".into(), kind: "file".into(), size: Some(2950) },
            ],
        }),
    );
    s.right_dock.files_by_session.insert(sid.clone(), tree);

    let mut doc = files_panel::DocPreviewState::new("README.md".into());
    doc.loading = false;
    doc.text_content = "# Keep-Alive HTTP Pool\n\n- 复用长连接降低 TLS / TCP 握手开销\n- 结合健康探活回收空闲句柄\n\n```rust\nlet conn = pool.acquire()?;\n```\n".into();

    let mut term = terminal_panel::TerminalTabState::new(
        "term-demo".into(),
        Some(net::TerminalShell { path: "pwsh.exe".into(), args: vec![], name: "PowerShell 7".into() }),
    );
    term.cwd = root;
    term.state = "running".into();
    term.writable = true;
    term.set_screen(concat!(
        "\x1b[36mPS C:\\sensorsdata\\DSH-Desktop\\rune>\x1b[0m cargo test -p dsh-shell\r\n",
        "\x1b[1;32m   Compiling\x1b[0m dsh-shell v0.1.0\r\n",
        "\x1b[1;32m    Finished\x1b[0m `test` profile in 3.24s\r\n",
        "\x1b[1;32mtest result: ok.\x1b[0m 16 passed; \x1b[93m0 warnings\x1b[0m\r\n",
        "┌──────────────────────────────┐\r\n",
        "│ 中文字符对齐 & GPU Grid OK   │\r\n",
        "└──────────────────────────────┘\r\n"
    ));

    let st = s.right_dock.get_or_insert(&sid);
    st.expanded = true;
    st.split_fraction = 0.46;
    st.panes = vec![
        right_sidebar::DockPane {
            tabs: vec![
                right_sidebar::DockTab { id: 10, panel: right_sidebar::DockPanelKind::Files },
                right_sidebar::DockTab { id: 11, panel: right_sidebar::DockPanelKind::DocumentPreview(doc) },
                right_sidebar::DockTab { id: 12, panel: right_sidebar::DockPanelKind::Guide },
            ],
            active_tab: left_tab,
        },
        right_sidebar::DockPane {
            tabs: vec![
                right_sidebar::DockTab { id: 13, panel: right_sidebar::DockPanelKind::Terminal(term) },
                right_sidebar::DockTab {
                    id: 14,
                    panel: right_sidebar::DockPanelKind::ChangesReview(right_sidebar::ChangesReviewState {
                        seq: 17,
                        turn: 1,
                        selected_index: 0,
                        split_mode: true,
                        wrap: true,
                    }),
                },
                right_sidebar::DockTab {
                    id: 15,
                    panel: right_sidebar::DockPanelKind::Plan(right_sidebar::PlanPreviewState {
                        title: "连接池改造".into(),
                        markdown: "## 计划步骤\n1. 引入连接池\n2. 补齐回归测试".into(),
                    }),
                },
            ],
            active_tab: right_tab,
        },
    ];
    st.active_pane = 1;
}

fn rightbar_scene(s: &mut State) {
    seed_rightbar_common(s, 0, 0);
    s.sidebar_collapsed = true;
    s.right_dock.width = 620.0;
}

fn rightbar_diff_scene(s: &mut State) {
    seed_rightbar_common(s, 1, 1);
    s.sidebar_collapsed = true;
    s.right_dock.width = 620.0;
}

fn rightbar_guide_scene(s: &mut State) {
    seed_rightbar_common(s, 2, 0);
    s.right_dock.width = 460.0;
    if let Some(sid) = s.selected.clone() {
        let st = s.right_dock.get_or_insert(&sid);
        st.panes.truncate(1);
        st.active_pane = 0;
        st.panes[0].active_tab = 2;
    }
}

fn rightbar_term_scene(s: &mut State) {
    seed_rightbar_common(s, 0, 0);
    s.right_dock.width = 460.0;
    if let Some(sid) = s.selected.clone() {
        let st = s.right_dock.get_or_insert(&sid);
        st.panes.remove(0);
        st.active_pane = 0;
        st.panes[0].active_tab = 0;
    }
}

fn rightbar_narrow_scene(s: &mut State) {
    seed_rightbar_common(s, 2, 0);
    s.sidebar_collapsed = false;
    s.right_dock.width = 360.0;
    if let Some(sid) = s.selected.clone() {
        let st = s.right_dock.get_or_insert(&sid);
        st.panes.truncate(1);
        st.active_pane = 0;
        st.panes[0].active_tab = 2;
    }
    s.timeline.turn_count = 5;
    s.timeline.step_count = 60;
    s.timeline.decode_tokens = 12850;
    s.timeline.decode_ms = 100_000;
    s.timeline.context_window = 200_000;
}

fn rightbar_browser_scene(s: &mut State) {
    seed_rightbar_common(s, 0, 0);
    s.right_dock.width = 460.0;
    if let Some(sid) = s.selected.clone() {
        let mut b = right_sidebar::BrowserTabState::new(Some("https://platform.deepseek.com/docs".into()));
        b.title = "DeepSeek API Docs".into();
        let st = s.right_dock.get_or_insert(&sid);
        st.panes.truncate(1);
        st.active_pane = 0;
        st.panes[0].tabs = vec![right_sidebar::DockTab {
            id: 21,
            panel: right_sidebar::DockPanelKind::Browser(b),
        }];
        st.panes[0].active_tab = 0;
    }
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
        SessionInfo { id: "01JZX4A1md000001".into(), title: "keep-alive 改造方案".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(8), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1md000002".into(), title: "海洋长文".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(90), parent_id: String::new(), origin: String::new() },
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
            {"type":"event","event":{"type":"turn/start","seq":0,"time":1000,"data":{"turn":1}}},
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

```mermaid
flowchart LR
    A[请求连接] --> B{空闲池}
    B -->|命中| C[直接复用]
    B -->|为空| D[新建 Dial]
```

$$
T_{\text{eff}} = \frac{C}{t_{\text{rtt}} + t_{\text{work}}}
$$

其中复用率 $\eta = 1 - \frac{1}{k}$ 随池深收敛，推荐配合 `tokio::time::interval` 做惰性回收，**正在展开"#;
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
    s.sessions = vec![SessionInfo { id: "01JZX4A1ms000001".into(), title: "模型选择验证".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(5), parent_id: String::new(), origin: String::new() }];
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

fn hero_scene(s: &mut State) {
    s.conn = Conn::Ready(57760);
    s.selected = None;
    s.workspaces_ready = true;
    s.workspaces = vec![
        net::WorkspaceInfo {
            id: "ws-demo-1".into(),
            path: "C:/projects/dsh-desktop".into(),
            title: "DSH-Desktop".into(),
            session_ids: vec![],
        },
        net::WorkspaceInfo {
            id: "ws-demo-2".into(),
            path: "C:/projects/rune-ui".into(),
            title: "rune-ui".into(),
            session_ids: vec![],
        },
    ];
    let mut cwd = TextEdit::default();
    cwd.insert("C:/projects/dsh-desktop");
    s.new_session_cwd = cwd;
    s.agent_presets = vec![
        net::AgentPresetInfo {
            id: "standard".into(),
            name: "Standard mode".into(),
            description: "日常编码与问答".into(),
            is_default: true,
            broken: None,
        },
        net::AgentPresetInfo {
            id: "planner".into(),
            name: "Plan mode".into(),
            description: "只读分析与方案规划".into(),
            is_default: false,
            broken: None,
        },
    ];
    s.agent_presets_fetched = true;
    s.catalog = Some(net::CatalogInfo {
        default_spec: Some("stepfun/step-5".into()),
        groups: vec![
            net::CatalogGroup {
                id: "stepfun".into(),
                name: "StepFun".into(),
                models: vec![
                    net::CatalogModel { id: "step-5".into(), name: "Step 5".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "step-5-preview".into(), name: "Step 5 Preview".into(), efforts: vec![], default_effort: None },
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
        ],
    });
}

fn seed_non_hero_session(s: &mut State, title: &str) {
    s.sessions = vec![SessionInfo {
        id: "01JZX5WAVE500001".into(),
        title: title.into(),
        running: false,
        blank: false,
        cwd: "C:/projects/dsh-desktop".into(),
        updated_at: demo_ago_ms(15),
        parent_id: String::new(),
        origin: String::new(),
    }];
    s.selected = Some("01JZX5WAVE500001".into());
}

fn settings_scene(s: &mut State) {
    hero_scene(s);
    s.web_url = Some("http://127.0.0.1:57760/?token=wave5-demo".into());
    s.account_name = "Alex Chen".into();
    s.account_contact = "alex@example.com".into();
    s.account_balance = "42.50".into();
    s.settings_open = true;
    s.settings_nav = "通用设置".into();

    let mut namespaces = std::collections::HashMap::new();
    namespaces.insert(
        "permission".into(),
        net::SettingsNamespaceView {
            ns: "permission".into(),
            auto_generate: false,
            schema: serde_json::Value::Null,
            value: json!({"defaultPreset": "workspace-write"}),
            base: None,
            user: Some(json!({"defaultPreset": "workspace-write"})),
            secrets: vec![],
            revision: 3,
        },
    );
    namespaces.insert(
        "ui-settings".into(),
        net::SettingsNamespaceView {
            ns: "ui-settings".into(),
            auto_generate: false,
            schema: serde_json::Value::Null,
            value: json!({"enabled": true}),
            base: None,
            user: Some(json!({"enabled": true})),
            secrets: vec![],
            revision: 2,
        },
    );
    namespaces.insert(
        "llm".into(),
        net::SettingsNamespaceView {
            ns: "llm".into(),
            auto_generate: false,
            schema: serde_json::Value::Null,
            value: json!({
                "deepseek": {"baseURL": "https://api.deepseek.com"},
                "stepfun": {"baseURL": "https://api.stepfun.com/v1"},
                "openai": {"baseURL": "https://api.openai.com/v1"}
            }),
            base: None,
            user: None,
            secrets: vec![],
            revision: 1,
        },
    );
    namespaces.insert(
        "web-search-deepseek".into(),
        net::SettingsNamespaceView {
            ns: "web-search-deepseek".into(),
            auto_generate: false,
            schema: serde_json::Value::Null,
            value: json!({
                "apiKeyEnv": "DEEPSEEK_API_KEY",
                "baseURL": "https://api.deepseek.com",
                "maxUses": 10
            }),
            base: None,
            user: None,
            secrets: vec![],
            revision: 1,
        },
    );
    namespaces.insert(
        "agent-loop".into(),
        net::SettingsNamespaceView {
            ns: "agent-loop".into(),
            auto_generate: false,
            schema: serde_json::Value::Null,
            value: json!({"maxParallelToolCalls": 4}),
            base: None,
            user: None,
            secrets: vec![],
            revision: 1,
        },
    );
    s.settings_ui.snapshot = Some(net::SettingsSnapshot {
        writable: true,
        has_document: true,
        namespaces,
    });
    s.settings_ui.configurable_providers = vec![
        net::ConfigurableProvider {
            provider: "deepseek".into(),
            display_name: "DeepSeek".into(),
            settings_ns: "llm".into(),
            settings_path: vec!["deepseek".into()],
            declared: true,
            error: None,
            default_base_url: Some("https://api.deepseek.com".into()),
            base_url_env: Vec::new(),
            native_auth: None,
        },
        net::ConfigurableProvider {
            provider: "stepfun".into(),
            display_name: "StepFun".into(),
            settings_ns: "llm".into(),
            settings_path: vec!["stepfun".into()],
            declared: true,
            error: None,
            default_base_url: None,
            base_url_env: Vec::new(),
            native_auth: None,
        },
        net::ConfigurableProvider {
            provider: "openai".into(),
            display_name: "OpenAI".into(),
            settings_ns: "llm".into(),
            settings_path: vec!["openai".into()],
            declared: true,
            error: None,
            default_base_url: None,
            base_url_env: Vec::new(),
            native_auth: None,
        },
    ];
    s.settings_ui.credentials.insert(
        "DEEPSEEK_API_KEY".into(),
        net::CredentialStatus {
            configured: true,
            source: Some("keychain".into()),
            writable: true,
        },
    );
    s.settings_ui.credentials.insert(
        "STEPFUN_API_KEY".into(),
        net::CredentialStatus {
            configured: false,
            source: None,
            writable: true,
        },
    );
    s.settings_ui.credentials.insert(
        "OPENAI_API_KEY".into(),
        net::CredentialStatus {
            configured: false,
            source: None,
            writable: true,
        },
    );
    s.plugins_ui.inventory = Some(net::PluginInventorySnapshotDto {
        management_available: true,
        entries: vec![
            net::PluginEntryDto {
                entry_id: "inv-global-web".into(),
                module_name: "@deepseek-ai/dsh-host-web-search".into(),
                title: "网页搜索提供方".into(),
                description: "注册 DeepSeek 网页搜索宿主接口".into(),
                error: None,
                enabled: true,
                fiber_phase: Some("active".into()),
                patch_id: None,
                read_only_reason: None,
            },
            net::PluginEntryDto {
                entry_id: "inv-global-inv".into(),
                module_name: "@deepseek-ai/dsh-host-plugin-inventory".into(),
                title: "插件清单服务".into(),
                description: "向设置与扩展界面公开模块状态".into(),
                error: None,
                enabled: true,
                fiber_phase: Some("active".into()),
                patch_id: None,
                read_only_reason: None,
            },
        ],
        agent_presets: vec![
            net::InventoryPresetDto {
                id: "standard".into(),
                name: "Standard".into(),
                is_default: true,
                broken: None,
                rows: vec![
                    net::InventoryPresetRowDto {
                        entry_id: Some("e-persona".into()),
                        module_name: "@deepseek-ai/dsh-persona".into(),
                        title: String::new(),
                        description: "加载平台内置系统角色与人格设定".into(),
                        error: None,
                        enabled: "true".into(),
                        condition: None,
                        fiber_phase: Some("active".into()),
                    },
                    net::InventoryPresetRowDto {
                        entry_id: Some("e-bash".into()),
                        module_name: "@deepseek-ai/dsh-tool-bash".into(),
                        title: String::new(),
                        description: "POSIX Shell 沙盒执行工具".into(),
                        error: None,
                        enabled: "false".into(),
                        condition: None,
                        fiber_phase: None,
                    },
                    net::InventoryPresetRowDto {
                        entry_id: Some("e-pwsh".into()),
                        module_name: "@deepseek-ai/dsh-tool-pwsh".into(),
                        title: String::new(),
                        description: "Windows PowerShell 命令执行工具".into(),
                        error: None,
                        enabled: "true".into(),
                        condition: None,
                        fiber_phase: Some("active".into()),
                    },
                    net::InventoryPresetRowDto {
                        entry_id: Some("e-fs".into()),
                        module_name: "@deepseek-ai/dsh-tool-fs".into(),
                        title: String::new(),
                        description: "工作区文件读写与增量编辑工具".into(),
                        error: None,
                        enabled: "true".into(),
                        condition: None,
                        fiber_phase: Some("active".into()),
                    },
                ],
            },
            net::InventoryPresetDto {
                id: "ptc".into(),
                name: "PTC".into(),
                is_default: false,
                broken: None,
                rows: vec![],
            },
        ],
    });
    s.settings_ui.account_state = Some(net::AccountStateDto {
        status: "credential-stored".into(),
        usage_url: "https://platform.deepseek.com/usage".into(),
        top_up_url: "https://platform.deepseek.com/top_up".into(),
        attempt_id: None,
        attempt_phase: None,
        authorize_url: None,
        error_code: None,
        bonus_balance: "10.00".into(),
        wallets: vec![
            net::AccountWalletDto { currency: "CNY".into(), balance: "128.50".into() },
            net::AccountWalletDto { currency: "USD".into(), balance: "18.00".into() },
        ],
        bonus_wallets: vec![
            net::AccountWalletDto { currency: "CNY".into(), balance: "10.00".into() },
        ],
    });
}

fn permrisk_scene(s: &mut State) {
    demo_scene(s);
    s.perm_risk_pending = Some("__default__".into());
    s.perm_risk_ack = false;
}

fn modelsel_long_scene(s: &mut State) {
    modelsel_scene(s);
    s.catalog = Some(net::CatalogInfo {
        default_spec: Some("deepseek-account/deepseek-v4-pro".into()),
        groups: vec![
            net::CatalogGroup {
                id: "deepseek-account".into(),
                name: "DeepSeek 账户".into(),
                models: vec![
                    net::CatalogModel { id: "deepseek-v4-pro".into(), name: "DeepSeek V4 Pro".into(), efforts: vec![("low".into(), "低".into()), ("medium".into(), "中".into()), ("high".into(), "高".into())], default_effort: Some("medium".into()) },
                    net::CatalogModel { id: "deepseek-v4-fast".into(), name: "DeepSeek V4 Fast".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "deepseek-r2".into(), name: "DeepSeek R2".into(), efforts: vec![("medium".into(), "中".into()), ("high".into(), "高".into())], default_effort: Some("high".into()) },
                ],
            },
            net::CatalogGroup {
                id: "deepseek-official".into(),
                name: "DeepSeek 官方".into(),
                models: vec![
                    net::CatalogModel { id: "deepseek-chat".into(), name: "DeepSeek Chat".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "deepseek-reasoner".into(), name: "DeepSeek Reasoner".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "deepseek-coder".into(), name: "DeepSeek Coder".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "minimax-cn".into(),
                name: "MiniMax".into(),
                models: vec![
                    net::CatalogModel { id: "MiniMax-M3".into(), name: "MiniMax-M3".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "MiniMax-M2.7".into(), name: "MiniMax-M2.7".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "MiniMax-M3.1-Flash".into(), name: "MiniMax-M3.1-Flash".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "openai".into(),
                name: "OpenAI".into(),
                models: vec![
                    net::CatalogModel { id: "gpt-6-luna".into(), name: "GPT-6 Luna".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "gpt-6.1-sol".into(), name: "GPT-6.1 Sol".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "gpt-6-astra".into(), name: "GPT-6 Astra".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "stepfun".into(),
                name: "StepFun".into(),
                models: vec![
                    net::CatalogModel { id: "step-5".into(), name: "Step 5".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "step-5-preview".into(), name: "Step 5 Preview".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "step-4-turbo".into(), name: "Step 4 Turbo".into(), efforts: vec![], default_effort: None },
                ],
            },
            net::CatalogGroup {
                id: "xiaomi-token-plan-cn".into(),
                name: "xiaomi-token-plan-cn".into(),
                models: vec![
                    net::CatalogModel { id: "mimo-v2.6-flash".into(), name: "MiMo-V2.6-Flash".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "mimo-v2.6-pro".into(), name: "MiMo-V2.6-Pro".into(), efforts: vec![], default_effort: None },
                    net::CatalogModel { id: "mimo-code-2".into(), name: "MiMo-Code-2".into(), efforts: vec![], default_effort: None },
                ],
            },
        ],
    });
    s.model_open = true;
    s.model_menu_pane = ModelMenuPane::Model;
}

fn settings_plugins_scene(s: &mut State) {
    settings_scene(s);
    s.settings_nav = "内置插件".into();
}

fn settings_models_scene(s: &mut State) {
    settings_scene(s);
    s.settings_nav = "模型".into();
    s.settings_ui.editing_provider = Some("deepseek".into());
    s.settings_ui.edit_advanced_open = true;
    s.settings_ui.edit_models_overridden = true;
    s.settings_ui.edit_models = vec![
        settings_view::CustomModelDraft {
            id: right_sidebar::text_edit_from("k3.1-pro"),
            name: right_sidebar::text_edit_from("Kimi K3.1 Pro"),
            context_window: right_sidebar::text_edit_from("256K"),
            max_tokens: right_sidebar::text_edit_from("128K"),
            reasoning_enabled: true,
            reasoning_entries: vec![
                ("off".into(), TextEdit::default()),
                ("low".into(), right_sidebar::text_edit_from("low")),
                ("high".into(), right_sidebar::text_edit_from("high")),
            ],
            supports_text: true,
            supports_image: true,
            expanded: true,
            ..Default::default()
        },
        settings_view::CustomModelDraft {
            id: right_sidebar::text_edit_from("k3-256k"),
            name: right_sidebar::text_edit_from("Kimi K3-256K"),
            context_window: right_sidebar::text_edit_from("256K"),
            max_tokens: right_sidebar::text_edit_from("128K"),
            supports_text: true,
            supports_image: true,
            expanded: false,
            ..Default::default()
        },
    ];
}

fn settings_account_scene(s: &mut State) {
    settings_scene(s);
    s.settings_nav = "账号与余额".into();
}

fn settings_presets_scene(s: &mut State) {
    settings_scene(s);
    s.settings_nav = "Agent 预设".into();
}

fn plugins_scene(s: &mut State) {
    settings_scene(s);
    s.settings_open = false;
    if let Some(sn) = &mut s.settings_ui.snapshot {
        sn.namespaces.insert(
            "pwsh-sandbox".into(),
            net::SettingsNamespaceView {
                ns: "pwsh-sandbox".into(),
                auto_generate: false,
                schema: serde_json::Value::Null,
                value: json!({"timeoutMs": 30000, "maxOutputBytes": 1048576}),
                base: None,
                user: None,
                secrets: vec![],
                revision: 1,
            },
        );
        sn.namespaces.insert(
            "subagent".into(),
            net::SettingsNamespaceView {
                ns: "subagent".into(),
                auto_generate: false,
                schema: serde_json::Value::Null,
                value: json!({"maxDepth": 2, "maxActiveSubagents": 4}),
                base: None,
                user: None,
                secrets: vec![],
                revision: 1,
            },
        );
    }
    seed_non_hero_session(s, "插件管理预览");
    s.view_plugins = true;
    s.plugins_ui.selected_bundle = None;
    s.plugins_ui.selected_official = None;
    s.plugins_ui.bundles = Some(vec![
        net::BundleInfoDto {
            name: "dsh-plugin-git".into(),
            version: Some("1.4.2".into()),
            title: "Git 工作区工具".into(),
            description: "提供状态检查、分支管理与增量 Diff 提交能力".into(),
            meta_error: None,
            enabled: true,
            installed: true,
            optional: false,
            removable: false,
            update: None,
            availability: Some("available".into()),
            install_target: None,
            read_only_reason: None,
            error_code: None,
            error_diagnostic: None,
            rows: vec![net::BundleRowDto {
                row_id: "git-status".into(),
                module_name: "@dsh/plugin-git/status".into(),
                title: "Git 状态与变更检查".into(),
                description: "向 Agent 暴露只读 git status / diff 工具".into(),
                error: None,
                entry_id: Some("entry-git-status".into()),
            }],
            overrides: vec![],
        },
        net::BundleInfoDto {
            name: "dsh-plugin-web-search".into(),
            version: Some("0.9.8".into()),
            title: "联网检索".into(),
            description: "网页检索与文档摘要工具集".into(),
            meta_error: None,
            enabled: true,
            installed: true,
            optional: true,
            removable: true,
            update: Some("registry".into()),
            availability: Some("available".into()),
            install_target: None,
            read_only_reason: None,
            error_code: None,
            error_diagnostic: None,
            rows: vec![net::BundleRowDto {
                row_id: "web-fetch".into(),
                module_name: "@dsh/plugin-web/search".into(),
                title: "DeepSeek 搜索端点".into(),
                description: "执行网页抓取与引用摘录".into(),
                error: None,
                entry_id: Some("entry-web-search".into()),
            }],
            overrides: vec![],
        },
        net::BundleInfoDto {
            name: "dsh-plugin-whale-pet".into(),
            version: Some("0.3.1".into()),
            title: "桌面鲸鱼伙伴".into(),
            description: "在工作间隙展示陪伴动效".into(),
            meta_error: None,
            enabled: false,
            installed: true,
            optional: true,
            removable: true,
            update: Some("registry".into()),
            availability: Some("available".into()),
            install_target: None,
            read_only_reason: None,
            error_code: None,
            error_diagnostic: None,
            rows: vec![],
            overrides: vec![],
        },
    ]);
    s.plugins_ui.selected_bundle = None;
    s.plugins_ui.plugins = vec![
        net::PluginEntryDto {
            entry_id: "entry-git-status".into(),
            module_name: "@dsh/plugin-git/status".into(),
            title: "Git 状态与变更检查".into(),
            description: "向 Agent 暴露只读 git status / diff 工具".into(),
            error: None,
            enabled: true,
            fiber_phase: Some("agent".into()),
            patch_id: None,
            read_only_reason: None,
        },
        net::PluginEntryDto {
            entry_id: "entry-web-search".into(),
            module_name: "@dsh/plugin-web/search".into(),
            title: "DeepSeek 搜索端点".into(),
            description: "执行网页抓取与引用摘录".into(),
            error: None,
            enabled: true,
            fiber_phase: Some("tool".into()),
            patch_id: None,
            read_only_reason: None,
        },
    ];
    s.plugins_ui.registries = Some(net::PluginRegistriesDto {
        registry: Some("https://registry.npmmirror.com".into()),
        fallback_registries: vec![],
        resolved: Some("https://registry.npmmirror.com".into()),
    });
}

fn schedules_scene(s: &mut State) {
    hero_scene(s);
    seed_non_hero_session(s, "自动化任务预览");
    s.view_schedules = true;
    let d1 = net::ScheduleDeliveryDto {
        scheduled_at: "2026-12-01T01:00:00Z".into(),
        delivered_at: "2026-12-01T01:00:03Z".into(),
        message_id: "msg-sch-101".into(),
        prompt: Some("巡检过去 24h 构建日志并总结异常".into()),
    };
    let d2 = net::ScheduleDeliveryDto {
        scheduled_at: "2026-11-30T01:00:00Z".into(),
        delivered_at: "2026-11-30T01:00:02Z".into(),
        message_id: "msg-sch-100".into(),
        prompt: Some("巡检过去 24h 构建日志并总结异常".into()),
    };
    s.schedule_ui.items = Some(vec![
        net::ScheduleEntryDto {
            id: "sch-daily-audit".into(),
            session_id: "01JZX5WAVE500001".into(),
            kind: "daily".into(),
            title: "每日构建巡检日报".into(),
            prompt: "巡检过去 24h 构建日志与单测告警，给出优先级汇总。".into(),
            scheduled_at: String::new(),
            status: "active".into(),
            after_seconds: None,
            every_seconds: None,
            time: "09:00".into(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![],
            expression: String::new(),
            rrule: String::new(),
            target_kind: "session".into(),
            updated_at: None,
            last_delivery: Some(d1.clone()),
            raw_record: json!({"id":"sch-daily-audit","revision":4}),
        },
        net::ScheduleEntryDto {
            id: "sch-pr-watch".into(),
            session_id: "01JZX5WAVE500001".into(),
            kind: "every".into(),
            title: "待审 PR 提醒".into(),
            prompt: "检查未合并分支的状态冲突并提醒处理。".into(),
            scheduled_at: String::new(),
            status: "paused".into(),
            after_seconds: None,
            every_seconds: Some(1800),
            time: String::new(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![],
            expression: String::new(),
            rrule: String::new(),
            target_kind: "session".into(),
            updated_at: None,
            last_delivery: None,
            raw_record: json!({"id":"sch-pr-watch","revision":2}),
        },
        net::ScheduleEntryDto {
            id: "sch-weekly-cleanup".into(),
            session_id: "01JZX5WAVE500001".into(),
            kind: "at".into(),
            title: "历史日志归档".into(),
            prompt: "清理 30 天前的过期日志与临时构建缓存。".into(),
            scheduled_at: "2026-11-28T10:00:00Z".into(),
            status: "ended".into(),
            after_seconds: None,
            every_seconds: None,
            time: String::new(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![],
            expression: String::new(),
            rrule: String::new(),
            target_kind: "session".into(),
            updated_at: None,
            last_delivery: None,
            raw_record: json!({"id":"sch-weekly-cleanup","revision":1}),
        },
    ]);
    s.schedule_ui.selected_id = Some("sch-daily-audit".into());
    s.schedule_ui.history.insert(
        "sch-daily-audit".into(),
        net::ScheduleHistoryPageDto {
            id: "sch-daily-audit".into(),
            records: vec![d1, d2],
            earlier_unavailable: false,
            earlier_pruned: false,
            retention_days: 30,
            retention_records: 200,
            next_before: None,
        },
    );
}

fn shortcuts_scene(s: &mut State) {
    demo_scene(s);
    s.shortcuts_ui.open = true;
}

fn dirpicker_scene(s: &mut State) {
    hero_scene(s);
    s.dir_picker.open = true;
    s.dir_picker.selected_path = "C:/projects/dsh-desktop/apps".into();
    s.dir_picker.preview_children = Some((
        "C:/projects/dsh-desktop/apps".into(),
        vec![
            net::DirPickerEntry {
                name: "dsh-shell".into(),
                path: "C:/projects/dsh-desktop/apps/dsh-shell".into(),
                hidden: false,
            },
            net::DirPickerEntry {
                name: "spike-shell".into(),
                path: "C:/projects/dsh-desktop/apps/spike-shell".into(),
                hidden: false,
            },
        ],
    ));
    s.dir_picker.listing = Some(net::DirPickerListing {
        path: "C:/projects/dsh-desktop".into(),
        home: "C:/Users/demo".into(),
        crumbs: vec![
            net::DirPickerCrumb { name: "C:".into(), path: "C:/".into(), hidden: false },
            net::DirPickerCrumb { name: "projects".into(), path: "C:/projects".into(), hidden: false },
            net::DirPickerCrumb { name: "dsh-desktop".into(), path: "C:/projects/dsh-desktop".into(), hidden: false },
        ],
        entries: vec![
            net::DirPickerEntry { name: "apps".into(), path: "C:/projects/dsh-desktop/apps".into(), hidden: false },
            net::DirPickerEntry { name: "crates".into(), path: "C:/projects/dsh-desktop/crates".into(), hidden: false },
            net::DirPickerEntry { name: "docs".into(), path: "C:/projects/dsh-desktop/docs".into(), hidden: false },
            net::DirPickerEntry { name: ".git".into(), path: "C:/projects/dsh-desktop/.git".into(), hidden: true },
        ],
        truncated: false,
    });
}

fn en_scene(s: &mut State) {
    seed_rightbar_common(s, 2, 0);
    s.locale = "en".into();
    s.right_dock.width = 380.0;
    s.sessions = vec![
        SessionInfo { id: "01JZX4A1demo0001".into(), title: "Refactor wire client".into(), running: true, blank: false, cwd: "C:/projects/dsh-desktop".into(), updated_at: demo_ago_ms(2), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0sub".into(), title: "Explore codebase structure".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(1), parent_id: "01JZX4A1demo0001".into(), origin: "subagent".into() },
        SessionInfo { id: "01JZX4A1demo0002".into(), title: "Rust state machine patterns".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(35), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0003".into(), title: String::new(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(60 * 3), parent_id: String::new(), origin: String::new() },
        SessionInfo { id: "01JZX4A1demo0004".into(), title: "Legacy: wire cleanup".into(), running: false, blank: false, cwd: String::new(), updated_at: demo_ago_ms(60 * 26), parent_id: String::new(), origin: String::new() },
    ];
    if let Some(sid) = s.selected.clone() {
        let st = s.right_dock.get_or_insert(&sid);
        st.panes.truncate(1);
        st.active_pane = 0;
        st.panes[0].active_tab = 2;
    }
}

fn questions_scene(s: &mut State) {
    use serde_json::json;
    demo_scene(s);
    s.timeline.fold(&json!({
        "type": "event",
        "event": {
            "type": "user/message",
            "seq": 30,
            "time": demo_ago_ms(1),
            "data": {
                "content": [{ "type": "text", "text": "Q: 希望默认在哪类场景启用连接复用？ — 仅工作区内部服务" }],
                "source": { "kind": "user-question-reply", "rpcId": "q0" },
                "role": "user"
            }
        }
    }));
    let sid = s.selected.clone().unwrap_or_else(|| "01JZX4A1demo0001".into());
    s.question_cards = vec![QuestionCard {
        event_id: "q-evt-1".into(),
        session_id: sid,
        questions: vec![
            Question {
                id: "q-auth".into(),
                question: "希望连接复用池支持哪类认证凭据？".into(),
                header: Some("鉴权范围".into()),
                detail: Some("默认仅缓存工作区级会话凭据。".into()),
                options: vec![
                    ("工作区凭据 (Recommended)".into(), Some("仅对当前项目生效".into())),
                    ("全局凭据".into(), Some("跨所有工作区共享".into())),
                    ("无认证直连".into(), None),
                ],
                multi_select: false,
                intent: None,
            },
            Question {
                id: "q-checks".into(),
                question: "需要补充哪些自动化检查？".into(),
                header: Some("验证项".into()),
                detail: None,
                options: vec![
                    ("单元测试".into(), Some("覆盖连接复用与超时恢复".into())),
                    ("集成冒烟".into(), Some("验证真实 Host 通信".into())),
                ],
                multi_select: true,
                intent: None,
            },
        ],
        selections: vec![
            vec!["工作区凭据 (Recommended)".into()],
            vec!["单元测试".into()],
        ],
        customs: vec![TextEdit::default(), TextEdit::default()],
        skipped: vec![false, false],
        current_index: 0,
        minimized: false,
        submitted: false,
        answer_error: None,
    }];
}

fn subagent_scene(s: &mut State) {
    use serde_json::json;
    demo_scene(s);
    let ev = |seq: u64, time: u64, ety: &str, data: serde_json::Value| {
        json!({"type":"event","event":{"type":ety,"seq":seq,"time":time,"data":data}})
    };
    s.timeline.fold(&ev(29, 1900, "turn/end", json!({"turn": 1, "durationMs": 900, "reason": {"kind": "completed"}})));
    s.timeline.fold(&ev(30, 2000, "turn/start", json!({"turn": 2})));
    s.timeline.fold(&ev(31, 2005, "user/message", json!({
        "content": [{"type":"text","text":"请顺便梳理子代理并行调度与轨迹折叠逻辑"}],
        "source": {"kind":"user","rpcId":"r2"},
        "role": "user"
    })));
    s.timeline.fold(&ev(32, 2010, "step/start", json!({"turn": 2, "step": 1})));
    s.timeline.fold(&ev(33, 2200, "assistant/message", json!({
        "turn": 2, "step": 1,
        "message": {"role": "assistant", "id": "demo-msg-turn2", "content": [
            {"type":"text","text":"已补充子代理派发与状态折算逻辑的梳理说明。"}
        ]}
    })));
    s.timeline.fold(&ev(34, 2210, "step/end", json!({"turn": 2, "step": 1})));
    s.timeline.fold(&ev(35, 2220, "turn/end", json!({"turn": 2, "durationMs": 220, "reason": {"kind": "completed"}})));
    s.timeline.fold(&ev(36, 2300, "turn/start", json!({"turn": 3})));
    s.timeline.fold(&ev(37, 2305, "user/message", json!({
        "content": [{"type":"text","text":"启动研究和实现两个子代理并行核对细节"}],
        "source": {"kind":"user","rpcId":"r3"},
        "role": "user"
    })));
    s.timeline.fold(&ev(38, 2310, "tool-workflow/run-start", json!({"runId":"wf-sub-1","name":"并行代码调研与实现"})));
    s.timeline.fold(&ev(39, 2320, "tool-workflow/agent-start", json!({"runId":"wf-sub-1","seq":1,"label":"Explorer · 架构检索","phase":"research","childId":"child-sub-1"})));
    s.timeline.fold(&ev(40, 2330, "tool-workflow/agent-start", json!({"runId":"wf-sub-1","seq":2,"label":"Coder · 实现补丁","phase":"implement","childId":"child-sub-2"})));
    s.timeline.fold(&ev(41, 2400, "step/start", json!({"turn": 3, "step": 1})));
    s.timeline.fold(&ev(42, 2550, "assistant/message", json!({
        "turn": 3, "step": 1,
        "message": {"role": "assistant", "id": "demo-msg-turn3", "content": [
            {"type":"text","text":"正在等待两个并行子代理回传检索结果并交叉核对修改范围。"}
        ]}
    })));
    s.timeline.fold(&ev(43, 2560, "step/end", json!({"turn": 3, "step": 1})));

    let mut sub_tl = reduce::Timeline::default();
    sub_tl.fold(&ev(1, 3000, "turn/start", json!({"turn": 1})));
    sub_tl.fold(&ev(2, 3010, "user/message", json!({
        "content": [{"type":"text","text":"分析 dsh-session 状态机与轨迹索引"}],
        "source": {"kind":"user","rpcId":"rs1"},
        "role": "user"
    })));
    sub_tl.fold(&ev(3, 3020, "step/start", json!({"turn": 1, "step": 1})));
    sub_tl.fold(&ev(4, 3150, "assistant/message", json!({
        "turn": 1, "step": 1,
        "message": {"role": "assistant", "id": "sub-msg-1", "content": [
            {"type":"reasoning","text":"已定位 reduce.rs 与 net.rs 的核心事件流，准备检查 turn_outline 生成位置。"},
            {"type":"tool-call","id":"sub-call-1","name":"read","arguments":"{\"file_path\":\"crates/dsh-session/src/reduce.rs\"}"}
        ]}
    })));
    sub_tl.fold(&ev(5, 3200, "tool/result", json!({
        "callId": "sub-call-1",
        "toolName": "read",
        "result": "1..120 read ok",
        "isError": false
    })));
    sub_tl.fold(&ev(6, 3210, "step/end", json!({"turn": 1, "step": 1})));
    sub_tl.fold(&ev(7, 3250, "step/start", json!({"turn": 1, "step": 2})));
    sub_tl.fold(&ev(8, 3260, "tool/call", json!({
        "callId": "sub-call-2",
        "name": "grep",
        "arguments": {"pattern": "turn_outline", "path": "crates/dsh-session/src"}
    })));

    if let Some(sid) = s.selected.clone() {
        let st = s.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.panes = vec![right_sidebar::DockPane {
            tabs: vec![right_sidebar::DockTab {
                id: 91,
                panel: right_sidebar::DockPanelKind::Subagent(right_sidebar::SubagentPreviewState {
                    child_id: "child-sub-1".into(),
                    label: "Explorer · 架构检索".into(),
                    mode: "read-only".into(),
                    timeline: sub_tl,
                    loading: false,
                    error: None,
                    reply_edit: TextEdit::default(),
                }),
            }],
            active_tab: 0,
        }];
        st.active_pane = 0;
        s.right_dock.width = 440.0;
    }
}

pub fn desktop_main() {
    start_shell(false);
}

#[cfg(target_os = "android")]
fn android_entry() {
    start_shell(true);
}

#[cfg(target_os = "android")]
rune::android_main!(android_entry);

fn start_shell(android: bool) {
    env_logger_init();
    if !android {
        // 设置跨平台应用图标（Window / Taskbar / Alt+Tab），Windows 优先使用 build.rs 嵌入的资源 ID 1。
        let _ = rune::set_app_icon(include_bytes!("../../../../build/icon.png").to_vec());
        #[cfg(target_os = "windows")]
        rune::set_app_icon_resource(1);
    }

    let spec = AppSpec::<State> {
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[
            ("demo", demo_scene),
            ("collapsed", collapsed_scene),
            ("hero", hero_scene),
            ("replay", replay_scene),
            ("markdown", markdown_scene),
            ("modelsel", modelsel_scene),
            ("modelsel-long", modelsel_long_scene),
            ("permrisk", permrisk_scene),
            ("trajectory", trajectory_scene),
            ("rightbar", rightbar_scene),
            ("rightbar-guide", rightbar_guide_scene),
            ("rightbar-term", rightbar_term_scene),
            ("rightbar-browser", rightbar_browser_scene),
            ("rightbar-narrow", rightbar_narrow_scene),
            ("rightbar-diff", rightbar_diff_scene),
            ("settings", settings_scene),
            ("settings-plugins", settings_plugins_scene),
            ("settings-models", settings_models_scene),
            ("settings-account", settings_account_scene),
            ("settings-presets", settings_presets_scene),
            ("plugins", plugins_scene),
            ("schedules", schedules_scene),
            ("shortcuts", shortcuts_scene),
            ("dirpicker", dirpicker_scene),
            ("en", en_scene),
            ("questions", questions_scene),
            ("subagent", subagent_scene),
        ],
        ..AppSpec::new("dsh — DeepSeek Harness", (1100.0, 760.0), State::new, view)
    };
    let app = App::new(spec);
    let app = if android { app } else { app.titlebar(rune::Titlebar::new(40.0)) };
    // storybook 属内部开发仪器：仅 --playground 显式求取时接线——
    // 日常壳面不应挂着 stories 计数与 Playground 节（官方 GUI 无此物）。
    let app = if std::env::args().any(|a| a == "--playground" || a.starts_with("--playground=")) {
        app.playground(rune::Playground::new())
    } else {
        app
    };
    app
        .on_ime(app_ime_dispatch)
        .on_close(|s: &mut State, _tx| {
            s.browser_engine.shutdown();
            // 共享槽取走 host 并杀子进程树（幂等——net 的 smoke 退出可能已先杀）。
            if let Some(host) = s.host.take() {
                net::kill_shared_host(&host);
            }
            s.send(Cmd::Shutdown);
        })
        .run();
}

fn app_ime_dispatch(s: &mut State, ime: &rune::Ime, tx: &mut Tx) -> bool {
    if terminal_panel::handle_app_ime(s, ime, tx) {
        return true;
    }
    if let Some(tid) = tx
        .focused()
        .and_then(|k| {
            k.strip_prefix("browser-surface-")
                .or_else(|| k.strip_prefix("html-preview-surface-"))
        })
        .and_then(|num| num.parse::<u64>().ok())
    {
        match ime {
            rune::Ime::Preedit(txt, _, _) => {
                s.browser_engine
                    .send(tid, browser_engine::BrowserCmd::ImePreedit(txt.clone()));
                return true;
            }
            rune::Ime::Commit(txt) if !txt.is_empty() => {
                s.browser_engine
                    .send(tid, browser_engine::BrowserCmd::InsertText(txt.clone()));
                return true;
            }
            rune::Ime::Disabled => {
                s.browser_engine
                    .send(tid, browser_engine::BrowserCmd::ImePreedit(String::new()));
                return true;
            }
            _ => {}
        }
    }
    false
}

fn env_logger_init() {
    eprintln!(
        "[dsh-shell] starting{}",
        if smoke_enabled() { " (smoke mode)" } else { "" }
    );
}

/// 手指走过这么远才算打开或关闭。更短的松手弹回原来的位置。
pub(crate) const DRAWER_COMMIT_PX: f32 = 48.0;
const PHONE_DRAWER_SETTLE_S: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhoneDragKind {
    OpenLeft,
    OpenRight,
    CloseLeft,
    CloseRight,
}

impl PhoneDragKind {
    pub(crate) fn is_left(self) -> bool {
        matches!(self, Self::OpenLeft | Self::CloseLeft)
    }

    pub(crate) fn is_right(self) -> bool {
        matches!(self, Self::OpenRight | Self::CloseRight)
    }

    fn edge(self) -> SwipeEdge {
        match self {
            Self::OpenLeft | Self::CloseRight => SwipeEdge::Left,
            Self::OpenRight | Self::CloseLeft => SwipeEdge::Right,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PhoneDrag {
    pub(crate) kind: PhoneDragKind,
    pub(crate) shown: f32,
    pub(crate) right_was_expanded: bool,
}

pub(crate) fn phone_left_drawer_width(sidebar_width: f32) -> f32 {
    sidebar_width.clamp(264.0, 420.0)
}

/// 这一侧现在该露出多少像素。拖动中跟手指，否则是开或关。
pub(crate) fn phone_panel_shown(open: bool, drag: Option<PhoneDrag>, left: bool, span: f32) -> f32 {
    let span = finite_span(span);
    if let Some(drag) = drag {
        let mine = if left { drag.kind.is_left() } else { drag.kind.is_right() };
        if mine {
            return drag.shown.clamp(0.0, span);
        }
    }
    if open { span } else { 0.0 }
}

/// 左抽屉从左侧外滑入，偏移是 `shown - span`。右抽屉从右侧外滑入，偏移是 `span - shown`。
pub(crate) fn drawer_offset(shown: f32, span: f32, from_left: bool) -> f32 {
    let span = finite_span(span);
    let shown = if shown.is_finite() { shown.clamp(0.0, span) } else { 0.0 };
    if from_left { shown - span } else { span - shown }
}

pub(crate) fn drawer_shown(kind: PhoneDragKind, dx: f32, span: f32) -> f32 {
    let span = finite_span(span);
    let dx = if dx.is_finite() { dx } else { 0.0 };
    match kind {
        PhoneDragKind::OpenLeft => dx.clamp(0.0, span),
        PhoneDragKind::CloseLeft => (span + dx.min(0.0)).clamp(0.0, span),
        PhoneDragKind::OpenRight => (-dx).clamp(0.0, span),
        PhoneDragKind::CloseRight => (span - dx.max(0.0)).clamp(0.0, span),
    }
}

pub(crate) fn drawer_commits(travel_px: f32) -> bool {
    travel_px.is_finite() && travel_px >= DRAWER_COMMIT_PX
}

/// 松手后这一侧是否停在打开。取消的手势回到按下之前。
pub(crate) fn drawer_rest_open(kind: PhoneDragKind, dx: f32, cancelled: bool) -> bool {
    if cancelled {
        return matches!(kind, PhoneDragKind::CloseLeft | PhoneDragKind::CloseRight);
    }
    match kind {
        PhoneDragKind::OpenLeft => drawer_commits(dx),
        PhoneDragKind::OpenRight => drawer_commits(-dx),
        PhoneDragKind::CloseLeft => !drawer_commits(-dx),
        PhoneDragKind::CloseRight => !drawer_commits(dx),
    }
}

pub(crate) fn phone_drag_kind(edge: SwipeEdge, left_open: bool, right_open: bool) -> Option<PhoneDragKind> {
    match edge {
        SwipeEdge::Left if right_open => Some(PhoneDragKind::CloseRight),
        SwipeEdge::Left if !left_open => Some(PhoneDragKind::OpenLeft),
        SwipeEdge::Right if left_open => Some(PhoneDragKind::CloseLeft),
        SwipeEdge::Right if !right_open => Some(PhoneDragKind::OpenRight),
        _ => None,
    }
}

fn finite_span(span: f32) -> f32 {
    if span.is_finite() { span.max(0.0) } else { 0.0 }
}

fn phone_drag_span(kind: PhoneDragKind, sidebar_width: f32, window_width: f32) -> f32 {
    match kind {
        PhoneDragKind::OpenLeft | PhoneDragKind::CloseLeft => phone_left_drawer_width(sidebar_width),
        PhoneDragKind::OpenRight | PhoneDragKind::CloseRight => window_width.max(1.0),
    }
}

pub(crate) fn arm_phone_settle(tx: &mut Tx) {
    let ms = (PHONE_DRAWER_SETTLE_S * 1000.0).ceil() as u64;
    tx.wake_after(std::time::Duration::from_millis(ms));
}

fn collapse_phone_right_dock(s: &mut State) {
    let Some(sid) = s.selected.clone() else { return };
    if let Some(st) = s.right_dock.sessions.get_mut(&sid) {
        st.expanded = false;
    }
}

fn phone_edge_drags(el: El) -> El {
    el.on_edge_drag(SwipeEdge::Left, 24.0, phone_edge_drag)
        .on_edge_drag(SwipeEdge::Right, 24.0, phone_edge_drag)
}

fn phone_edge_drag(s: &mut State, drag: &mut Drag, tx: &mut Tx) {
    if !s.uses_phone_drawers() {
        s.phone_drag = None;
        return;
    }
    let Some(edge) = drag.edge() else { return };
    if drag.phase == Phase::Up {
        if s.phone_drag.as_ref().is_some_and(|active| active.kind.edge() != edge) {
            return;
        }
        if s.phone_drag.is_none() {
            begin_or_update_phone_drag(s, edge, drag.dx);
        }
        finish_phone_drag(s, drag.dx, drag.cancelled(), tx);
        return;
    }
    begin_or_update_phone_drag(s, edge, drag.dx);
}

fn begin_or_update_phone_drag(s: &mut State, edge: SwipeEdge, dx: f32) -> bool {
    if s.phone_drag.is_none() {
        let Some(kind) = phone_drag_kind(edge, s.phone_left_open, s.phone_right_open) else {
            return false;
        };
        if s.phone_right_collapse_on_settle && !kind.is_right() {
            s.phone_right_collapse_on_settle = false;
            collapse_phone_right_dock(s);
        }
        let right_was_expanded = if kind.is_right() {
            s.phone_right_collapse_on_settle = false;
            s.selected
                .as_deref()
                .and_then(|sid| s.right_dock.get(sid))
                .is_some_and(|st| st.expanded)
        } else {
            false
        };
        if matches!(kind, PhoneDragKind::OpenRight) {
            if let Some(sid) = s.selected.clone() {
                s.right_dock.get_or_insert(&sid).expanded = true;
            }
        }
        s.phone_left_settle = false;
        s.phone_right_settle = false;
        s.phone_settle_until = 0.0;
        s.phone_drag = Some(PhoneDrag { kind, shown: 0.0, right_was_expanded });
    }
    let sidebar_width = s.sidebar_width;
    let window_width = s.window_width;
    let Some(active) = s.phone_drag.as_mut() else { return false };
    if active.kind.edge() != edge {
        return false;
    }
    let span = phone_drag_span(active.kind, sidebar_width, window_width);
    active.shown = drawer_shown(active.kind, dx, span);
    true
}

fn finish_phone_drag(s: &mut State, dx: f32, cancelled: bool, tx: &mut Tx) {
    let Some(active) = s.phone_drag.take() else { return };
    let stay_open = drawer_rest_open(active.kind, dx, cancelled);
    if active.kind.is_left() {
        s.phone_left_open = stay_open;
        if stay_open {
            s.phone_right_open = false;
            s.sidebar_collapsed = false;
            s.narrow_sidebar_expanded = true;
            s.phone_left_settle = false;
        } else {
            s.narrow_sidebar_expanded = false;
            s.phone_left_settle = true;
            s.phone_settle_until = 0.0;
            arm_phone_settle(tx);
        }
        return;
    }
    s.phone_right_open = stay_open;
    if stay_open {
        s.phone_left_open = false;
        s.phone_left_settle = false;
        s.phone_right_settle = false;
        s.phone_right_collapse_on_settle = false;
        if let Some(sid) = s.selected.clone() {
            s.right_dock.get_or_insert(&sid).expanded = true;
        }
    } else {
        s.phone_right_settle = true;
        if !active.right_was_expanded {
            s.phone_right_collapse_on_settle = true;
        }
        s.phone_settle_until = 0.0;
        arm_phone_settle(tx);
    }
}

fn push_phone_drawers(s: &State, layers: &mut Vec<El>, insets: [f32; 4]) {
    let d = dsw(s.dark);
    let left_span = phone_left_drawer_width(s.sidebar_width);
    let right_span = s.window_width.max(1.0);
    let left_shown = phone_panel_shown(s.phone_left_open, s.phone_drag, true, left_span);
    let right_shown = phone_panel_shown(s.phone_right_open, s.phone_drag, false, right_span);
    let left_live = s.phone_left_open || s.phone_left_settle || s.phone_drag.is_some_and(|drag| drag.kind.is_left());
    let right_live = s.phone_right_open || s.phone_right_settle || s.phone_drag.is_some_and(|drag| drag.kind.is_right());
    if left_live && (s.phone_left_open || left_shown > 0.0) {
        let opacity = if left_span > 0.0 { (left_shown / left_span).clamp(0.0, 1.0) } else { 0.0 };
        layers.push(
            phone_edge_drags(
                el()
                    .key("phone-left-scrim")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .w_full()
                    .h_full()
                    .fill(d.mask_1)
                    .opacity(opacity)
                    .on_background_press_tx(|s: &mut State, tx: &mut Tx| {
                        s.phone_drag = None;
                        s.phone_left_open = false;
                        s.narrow_sidebar_expanded = false;
                        s.phone_left_settle = true;
                        s.phone_settle_until = 0.0;
                        arm_phone_settle(tx);
                    }),
            )
            .into(),
        );
    }
    if left_live {
        let mut side_layers = Vec::new();
        let side = sidebar::sidebar(s, &mut side_layers);
        layers.push(
            phone_edge_drags(
                col()
                    .key("phone-left-drawer")
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(left_span)
                    .h_full()
                    .fill(d.sidebar)
                    .animated_changes()
                    .transition(rune::Transition::none())
                    .offset(drawer_offset(left_shown, left_span, true), 0.0)
                    .offset_motion(rune::Spring::interactive())
                    .pt(insets[0])
                    .pb(insets[2])
                    .pl(insets[3])
                    .child(side),
            )
            .into(),
        );
        layers.extend(side_layers);
    }
    if right_live {
        let mut dock_layers = Vec::new();
        let dock = right_sidebar::right_sidebar_view(s, &mut dock_layers);
        layers.push(
            phone_edge_drags(
                col()
                    .key("phone-right-cover")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .w_full()
                    .h_full()
                    .fill(d.base)
                    .animated_changes()
                    .transition(rune::Transition::none())
                    .offset(drawer_offset(right_shown, right_span, false), 0.0)
                    .offset_motion(rune::Spring::interactive())
                    .pt(insets[0])
                    .pr(insets[1])
                    .pb(insets[2])
                    .child(dock),
            )
            .into(),
        );
        layers.extend(dock_layers);
    }
}

/// 宽度小于 768 dp 的是手机。0 表示还没量到窗口，按平板算，避免桌面首帧被收成抽屉。
pub(crate) fn phone_drawers(width_dp: f32) -> bool {
    width_dp > 0.0 && width_dp < 768.0
}

pub(crate) struct ColumnLayout {
    pub drawers: bool,
    pub show_sidebar: bool,
    pub show_right: bool,
}

/// 手机把侧栏和右侧栏从列宽里拿掉，改由边缘滑动的浮层画同一套视图。
pub(crate) fn column_layout(width_dp: f32, sidebar_collapsed: bool, right_expanded: bool) -> ColumnLayout {
    if phone_drawers(width_dp) {
        ColumnLayout { drawers: true, show_sidebar: false, show_right: false }
    } else {
        ColumnLayout {
            drawers: false,
            show_sidebar: !sidebar_collapsed,
            show_right: right_expanded,
        }
    }
}

pub(crate) fn compute_effective_content_width(col_w: f32, user: Option<f32>) -> f32 {
    match user {
        Some(w) => w.clamp(640.0, (col_w - 176.0).max(640.0)),
        None => (col_w * 0.64)
            .clamp(680.0, 920.0)
            .min((col_w - 64.0).max(320.0)),
    }
}

pub(crate) fn compute_max_right_sidebar_width(window_width: f32, left_w: f32, min_w: f32) -> f32 {
    if window_width > 1.0 {
        ((window_width - left_w - 400.0).min(window_width * right_sidebar::RIGHT_MAX_RATIO)).max(min_w)
    } else {
        1200.0_f32.max(min_w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_a_workspace_asks_for_the_system_folder_dialog() {
        let mut s = State::new();
        s.open_dir_picker(settings_view::DirPickerTarget::AddWorkspace);
        assert!(!s.dir_picker.open);
        assert!(matches!(
            s.pending_folder_pick,
            Some(settings_view::DirPickerTarget::AddWorkspace)
        ));
        settings_view::adopt_picked_workspace(
            &mut s,
            settings_view::DirPickerTarget::SetNewSessionCwd,
            r"C:\work\demo".into(),
        );
        assert_eq!(s.new_session_cwd.text, r"C:\work\demo");
        let cmd = s.cmd_rx.as_ref().unwrap().try_recv().unwrap();
        match cmd {
            Cmd::CreateWorkspace { path } => assert_eq!(path, r"C:\work\demo"),
            other => panic!("expected CreateWorkspace, got {other:?}"),
        }
        s.folder_pick_inflight = true;
        s.pending_folder_pick = None;
        s.open_dir_picker(settings_view::DirPickerTarget::AddWorkspace);
        assert!(s.pending_folder_pick.is_none());
        assert!(!s.dir_picker.open);
    }

    #[test]
    fn phone_width_360_yields_drawers_and_1280_does_not() {
        let phone = column_layout(360.0, false, true);
        assert!(phone.drawers);
        assert!(!phone.show_sidebar);
        assert!(!phone.show_right);
        let tablet = column_layout(1280.0, false, true);
        assert!(!tablet.drawers);
        assert!(tablet.show_sidebar);
        assert!(tablet.show_right);
    }

    #[test]
    fn the_phone_title_row_toggles_the_left_drawer() {
        let mut s = State::new();
        s.window_width = 360.0;
        assert!(s.uses_phone_drawers());
        assert!(!s.toggle_phone_left());
        assert!(s.phone_left_open);
        assert!(!s.phone_right_open);
        assert!(s.toggle_phone_left());
        assert!(!s.phone_left_open);
        assert!(s.phone_left_settle);
    }

    #[test]
    fn phone_settings_is_one_column() {
        assert_eq!(settings_view::settings_chrome(false, true), "columns");
        assert_eq!(settings_view::settings_chrome(true, false), "section");
        assert_eq!(settings_view::settings_chrome(true, true), "section-list");
    }

    #[test]
    fn phone_settings_clears_the_status_bar_and_hides_the_server_file() {
        assert_eq!(
            settings_view::settings_page_pad(true, [59.0, 0.0, 34.0, 0.0]),
            [59.0, 0.0, 34.0, 0.0]
        );
        assert_eq!(
            settings_view::settings_page_pad(false, [59.0, 0.0, 34.0, 0.0]),
            [24.0, 24.0, 24.0, 24.0]
        );
        assert!(!settings_view::show_settings_document_button(true, true, true));
        assert!(settings_view::show_settings_document_button(false, true, true));
        assert!(settings_view::show_settings_document_button(false, false, false));
        assert!(!settings_view::show_settings_document_button(false, false, true));
    }

    #[test]
    fn settings_and_new_session_close_the_phone_drawer() {
        let mut s = State::new();
        s.phone_left_open = true;
        s.narrow_sidebar_expanded = true;
        s.open_settings("通用设置");
        assert!(s.settings_open);
        assert!(!s.phone_left_open);
        assert!(!s.narrow_sidebar_expanded);

        s.phone_left_open = true;
        s.narrow_sidebar_expanded = true;
        s.create_or_reuse_blank_session(String::new());
        assert!(!s.phone_left_open, "新会话必须收起侧栏，即使新会话还在创建");

        s.phone_left_open = true;
        s.selected = Some("sess-drawer".into());
        s.select_session("sess-drawer".into());
        assert!(!s.phone_left_open, "再点当前会话也要收起侧栏");
    }

    #[test]
    fn drawer_follows_the_finger_and_commits_at_48px() {
        let span = 280.0;
        assert_eq!(drawer_shown(PhoneDragKind::OpenLeft, 20.0, span), 20.0);
        assert_eq!(drawer_shown(PhoneDragKind::OpenLeft, 400.0, span), span);
        assert_eq!(drawer_shown(PhoneDragKind::OpenLeft, -8.0, span), 0.0);
        assert_eq!(drawer_offset(20.0, span, true), -260.0);
        assert_eq!(drawer_offset(span, span, true), 0.0);
        assert!(!drawer_rest_open(PhoneDragKind::OpenLeft, 47.0, false));
        assert!(drawer_rest_open(PhoneDragKind::OpenLeft, 48.0, false));
        assert!(!drawer_rest_open(PhoneDragKind::OpenLeft, 200.0, true));

        assert_eq!(drawer_shown(PhoneDragKind::OpenRight, -120.0, 400.0), 120.0);
        assert_eq!(drawer_offset(120.0, 400.0, false), 280.0);
        assert_eq!(drawer_offset(400.0, 400.0, false), 0.0);
        assert!(!drawer_rest_open(PhoneDragKind::OpenRight, -47.0, false));
        assert!(drawer_rest_open(PhoneDragKind::OpenRight, -48.0, false));

        assert_eq!(drawer_shown(PhoneDragKind::CloseLeft, -60.0, span), span - 60.0);
        assert!(!drawer_rest_open(PhoneDragKind::CloseLeft, -48.0, false));
        assert!(drawer_rest_open(PhoneDragKind::CloseLeft, -47.0, false));
        assert!(drawer_rest_open(PhoneDragKind::CloseRight, 80.0, true));
        assert!(!drawer_rest_open(PhoneDragKind::CloseRight, 48.0, false));

        assert_eq!(phone_drag_kind(rune::SwipeEdge::Left, false, true), Some(PhoneDragKind::CloseRight));
        assert_eq!(phone_drag_kind(rune::SwipeEdge::Right, true, false), Some(PhoneDragKind::CloseLeft));
        assert_eq!(phone_drag_kind(rune::SwipeEdge::Left, false, false), Some(PhoneDragKind::OpenLeft));
        assert_eq!(phone_drag_kind(rune::SwipeEdge::Right, false, false), Some(PhoneDragKind::OpenRight));
        assert_eq!(phone_drag_kind(rune::SwipeEdge::Left, true, false), None);

        let drag = PhoneDrag { kind: PhoneDragKind::OpenLeft, shown: 40.0, right_was_expanded: false };
        assert_eq!(phone_panel_shown(false, Some(drag), true, span), 40.0);
        assert_eq!(phone_panel_shown(true, None, true, span), span);
        assert_eq!(phone_panel_shown(false, None, false, 400.0), 0.0);
        assert!(!phone_drawers(768.0));
        assert!(phone_drawers(767.0));
    }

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
        // Windows 桌面默认：Ctrl+N/B/K/O/,// 与右侧栏快捷键，严格隔离 !alt。
        let n = keyev(rune::Key::Command('n'), false, true, false, true);
        assert!(matches!(shortcut_of(&n), Some(Shortcut::NewSession)));
        let alt_n = keyev(rune::Key::Command('n'), false, true, true, true);
        assert!(shortcut_of(&alt_n).is_none());

        let k = keyev(rune::Key::Command('k'), false, true, false, true);
        assert!(matches!(shortcut_of(&k), Some(Shortcut::FocusSearch)));
        let alt_k = keyev(rune::Key::Command('k'), false, true, true, true);
        assert!(shortcut_of(&alt_k).is_none());

        let comma = keyev(rune::Key::Command(','), false, true, false, true);
        assert!(matches!(shortcut_of(&comma), Some(Shortcut::ToggleSettings)));
        let alt_comma = keyev(rune::Key::Command(','), false, true, true, true);
        assert!(shortcut_of(&alt_comma).is_none());

        let b_left = keyev(rune::Key::Command('b'), false, true, false, true);
        assert!(matches!(shortcut_of(&b_left), Some(Shortcut::ToggleSidebar)));
        let b_right_alt = keyev(rune::Key::Command('b'), false, true, true, true);
        assert!(matches!(shortcut_of(&b_right_alt), Some(Shortcut::ToggleRightSidebar)));
        let b_right_shift = keyev(rune::Key::Command('b'), true, true, false, true);
        assert!(shortcut_of(&b_right_shift).is_none());

        let rename_g = keyev(rune::Key::Command('g'), false, true, true, true);
        assert!(matches!(shortcut_of(&rename_g), Some(Shortcut::RenameSession)));
        let fork_f = keyev(rune::Key::Command('f'), false, true, true, true);
        assert!(matches!(shortcut_of(&fork_f), Some(Shortcut::ForkSession)));
        let arch_a = keyev(rune::Key::Command('a'), true, true, false, true);
        assert!(matches!(shortcut_of(&arch_a), Some(Shortcut::ArchiveSession)));
        let guide_g = keyev(rune::Key::Command('g'), true, true, false, true);
        assert!(matches!(shortcut_of(&guide_g), Some(Shortcut::FocusGuide)));

        let split = keyev(rune::Key::Command('\\'), false, true, false, true);
        assert!(matches!(shortcut_of(&split), Some(Shortcut::SplitRightPane)));
        let fs = keyev(rune::Key::Enter, false, true, true, true);
        assert!(matches!(shortcut_of(&fs), Some(Shortcut::ToggleRightFullscreen)));
        let files_p = keyev(rune::Key::Command('p'), false, true, false, true);
        assert!(matches!(shortcut_of(&files_p), Some(Shortcut::OpenWorkspaceFiles)));
        let term_bt = keyev(rune::Key::Command('`'), false, true, false, true);
        assert!(matches!(shortcut_of(&term_bt), Some(Shortcut::NewTerminal)));
        let browser_t = keyev(rune::Key::Command('t'), false, true, false, true);
        assert!(matches!(shortcut_of(&browser_t), Some(Shortcut::NewBrowser)));
        let close_w = keyev(rune::Key::Command('w'), false, true, false, true);
        assert!(matches!(shortcut_of(&close_w), Some(Shortcut::CloseRightTab)));
        let refresh_r = keyev(rune::Key::Command('r'), false, true, false, true);
        assert!(matches!(shortcut_of(&refresh_r), Some(Shortcut::RefreshRightTab)));

        let add_ws = keyev(rune::Key::Command('o'), false, true, false, true);
        assert!(matches!(shortcut_of(&add_ws), Some(Shortcut::AddWorkspace)));
        let o_shift = keyev(rune::Key::Command('o'), true, true, false, true);
        assert!(shortcut_of(&o_shift).is_none());
        let o_alt = keyev(rune::Key::Command('o'), false, true, true, true);
        assert!(matches!(shortcut_of(&o_alt), Some(Shortcut::OpenExplorer)));
        let slash = keyev(rune::Key::Command('/'), false, true, false, true);
        assert!(matches!(shortcut_of(&slash), Some(Shortcut::OpenShortcuts)));
    }

    #[test]
    fn shortcut_rejects_wrong_mods() {
        // 裸键不触发；extra shift/alt 不串扰。
        let text_n = keyev(rune::Key::Text("n".into()), false, false, false, false);
        assert!(shortcut_of(&text_n).is_none());
        let shifted = keyev(rune::Key::Command('n'), true, true, true, true);
        assert!(shortcut_of(&shifted).is_none());
        let shifted_alt_b = keyev(rune::Key::Command('b'), true, true, true, true);
        assert!(shortcut_of(&shifted_alt_b).is_none());
        let alt_shift_o = keyev(rune::Key::Command('o'), true, true, true, true);
        assert!(matches!(shortcut_of(&alt_shift_o), None));
        let alt_slash = keyev(rune::Key::Command('/'), false, true, true, true);
        assert!(shortcut_of(&alt_slash).is_none());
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

    #[test]
    fn app_settings_wave5_roundtrip_and_clamp() {
        let parsed = parse_app_settings_json(&json!({
            "theme_mode": "light",
            "font_size": 40.0,
            "locale": "en",
            "transcript_view": "verbose",
            "developer_tools": false,
            "link_opening": "sidebar",
            "performance_usage": "compact",
            "default_permission": "read-only"
        }));
        assert_eq!(parsed.theme_mode, "light");
        assert!((parsed.font_size - 22.0).abs() < f32::EPSILON);
        assert_eq!(parsed.locale, "en");
        assert_eq!(parsed.transcript_view, "verbose");
        assert!(!parsed.developer_tools);
        assert_eq!(parsed.link_opening, "sidebar");
        assert_eq!(parsed.performance_usage, "compact");
        assert_eq!(parsed.default_permission, "read-only");

        let detailed = parse_app_settings_json(&json!({
            "transcript_view": "detailed",
            "custom_shortcuts": {
                "focus_guide": "Ctrl+Shift+G",
                "find_in_chat": "Ctrl+Alt+S",
                "empty_ignored": "   "
            }
        }));
        assert_eq!(detailed.transcript_view, "detailed");
        assert_eq!(detailed.link_opening, "sidebar");
        assert_eq!(detailed.custom_shortcuts.get("focus_guide").map(String::as_str), Some("Ctrl+Shift+G"));
        assert_eq!(detailed.custom_shortcuts.get("find_in_chat").map(String::as_str), Some("Ctrl+Alt+S"));
        assert!(!detailed.custom_shortcuts.contains_key("empty_ignored"));

        let new_tab_cfg = parse_app_settings_json(&json!({"link_opening": "new-tab"}));
        assert_eq!(new_tab_cfg.link_opening, "browser");

        let fallback = parse_app_settings_json(&json!({
            "theme_mode": "neon",
            "font_size": 4.0,
            "locale": "fr",
            "transcript_view": "all",
            "link_opening": "popup",
            "performance_usage": "tiny",
            "default_permission": ""
        }));
        assert_eq!(fallback.theme_mode, "system");
        assert!((fallback.font_size - 10.0).abs() < f32::EPSILON);
        assert_eq!(fallback.locale, "zh");
        assert_eq!(fallback.transcript_view, "standard");
        assert_eq!(fallback.link_opening, "sidebar");
        assert_eq!(fallback.performance_usage, "detailed");
        assert_eq!(fallback.default_permission, "workspace-write");
    }

    #[test]
    fn shortcut_wave6_chords_and_custom_overrides() {
        let rename = keyev(rune::Key::Command('g'), false, true, true, true);
        assert_eq!(shortcut_of(&rename), Some(Shortcut::RenameSession));
        assert_eq!(format_key_chord(&rename).as_deref(), Some("Ctrl+Alt+G"));

        let fork_f = keyev(rune::Key::Command('f'), false, true, true, true);
        assert_eq!(shortcut_of(&fork_f), Some(Shortcut::ForkSession));

        let files_p = keyev(rune::Key::Command('p'), false, true, false, true);
        assert_eq!(shortcut_of(&files_p), Some(Shortcut::OpenWorkspaceFiles));

        let find_f = keyev(rune::Key::Command('f'), false, true, false, true);
        assert_eq!(shortcut_of(&find_f), Some(Shortcut::FindInChat));
        assert_eq!(format_key_chord(&find_f).as_deref(), Some("Ctrl+F"));

        let mut overrides = std::collections::HashMap::new();
        overrides.insert("rename_session".to_string(), "Ctrl+Shift+R".to_string());
        overrides.insert("find_in_chat".to_string(), "NONE".to_string());
        // Old default Ctrl+Alt+G is suppressed once rebound
        assert_eq!(shortcut_of_with_overrides(&rename, &overrides), None);
        // Unbound NONE suppresses FindInChat
        assert_eq!(shortcut_of_with_overrides(&find_f, &overrides), None);
        // New Ctrl+Shift+R triggers RenameSession
        let custom_rename = keyev(rune::Key::Command('r'), true, true, false, true);
        assert_eq!(shortcut_of_with_overrides(&custom_rename, &overrides), Some(Shortcut::RenameSession));
        // Unmodified defaults remain active
        assert_eq!(shortcut_of_with_overrides(&files_p, &overrides), Some(Shortcut::OpenWorkspaceFiles));
    }

    #[test]
    fn parse_recommended_label_strips_suffixes() {
        assert_eq!(State::parse_recommended_label("Sonnet (Recommended)"), ("Sonnet", true));
        assert_eq!(State::parse_recommended_label("使用默认（推荐）"), ("使用默认", true));
        assert_eq!(State::parse_recommended_label("选项A (推荐) "), ("选项A", true));
        assert_eq!(State::parse_recommended_label("普通选项"), ("普通选项", false));
    }

    #[test]
    fn resolve_dark_mode_respects_mode() {
        assert!(settings_view::resolve_dark_mode("dark", false));
        assert!(!settings_view::resolve_dark_mode("light", true));
        assert!(settings_view::resolve_dark_mode("system", true));
        assert!(!settings_view::resolve_dark_mode("system", false));
    }

    #[test]
    fn writer_held_detection_and_localized_toast() {
        assert!(is_writer_held("rpc session/writer-held: session is already owned"));
        assert!(!is_writer_held("session/not-found"));
        assert!(session_in_use_msg("zh").contains("当前会话已被占用"));
        assert!(session_in_use_msg("en").contains("This session is already in use"));
    }

    #[test]
    fn active_at_token_handles_unquoted_and_quoted_paths() {
        assert_eq!(active_at_token("@src/main.rs").as_deref(), Some("@src/main.rs"));
        assert_eq!(
            active_at_token("open @\"my folder/file name.md").as_deref(),
            Some("@\"my folder/file name.md")
        );
        assert_eq!(active_at_token("open @\"done\" "), None);
        assert_eq!(active_at_token("user@example.com"), None);
    }

    #[test]
    fn normalize_slash_command_maps_aliases_and_ascii() {
        assert_eq!(normalize_slash_command("/计划"), Some(("plan".into(), String::new())));
        assert_eq!(normalize_slash_command("/目标 finish"), Some(("goal".into(), "finish".into())));
        assert_eq!(normalize_slash_command("/权限 danger-full-access"), Some(("permission".into(), "danger-full-access".into())));
        assert_eq!(normalize_slash_command("/模型"), Some(("model".into(), String::new())));
        assert_eq!(normalize_slash_command("/导出"), Some(("export".into(), String::new())));
        assert_eq!(normalize_slash_command("/压缩"), Some(("compact".into(), String::new())));
        assert_eq!(normalize_slash_command("/反馈 bug"), Some(("feedback".into(), "bug".into())));
        assert_eq!(normalize_slash_command("/permission danger-full-access"), Some(("permission".into(), "danger-full-access".into())));
        assert_eq!(normalize_slash_command("/etc/hosts"), None);
    }

    #[test]
    fn scaled_text_uses_additive_delta() {
        let st14 = crate::theme::scaled_text(14.0, 400.0, 22.0, 14.0);
        let st16 = crate::theme::scaled_text(14.0, 400.0, 22.0, 16.0);
        assert!((st14.size - 14.0).abs() < f32::EPSILON);
        assert!((st16.size - 16.0).abs() < f32::EPSILON);
        let code16 = crate::theme::scaled_text(12.0, 400.0, 18.0, 16.0);
        assert!((code16.size - 14.0).abs() < f32::EPSILON);
        assert!((code16.line_height - 20.0).abs() < f32::EPSILON);
    }

    #[test]
    fn reserved_shortcut_chords_blocked() {
        for c in ["Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+Z", "Ctrl+Y", "Ctrl+A", "Enter", "Escape", "Tab"] {
            assert!(is_reserved_shortcut_chord(c), "expected reserved: {c}");
        }
        assert!(!is_reserved_shortcut_chord("Ctrl+Shift+R"));
    }

    #[test]
    fn localize_net_status_handles_zh_and_en() {
        assert_eq!(localize_net_status("zh", "已更新插件开关".into()), "已更新插件开关");
        assert_eq!(localize_net_status("en", "已更新插件开关".into()), "Plugin setting updated");
        assert_eq!(
            localize_net_status("en", "更改已保存，将在下次启动时生效".into()),
            "Saved. Changes will take effect on next restart."
        );
        assert_eq!(localize_net_status("en", "删除失败：busy".into()), "Delete failed: busy");
        assert_eq!(localize_net_status("en", "创建文件夹失败：perm".into()), "Failed to create folder: perm");
    }

    #[test]
    fn width_rules_uncap_chat_and_rightbar() {
        // Adaptive center width scales 0.64× inside [680, 920] while honoring 64px side padding.
        assert!((compute_effective_content_width(1200.0, None) - 768.0).abs() < f32::EPSILON);
        assert!((compute_effective_content_width(728.0, None) - 664.0).abs() < f32::EPSILON);
        assert!((compute_effective_content_width(1800.0, None) - 920.0).abs() < f32::EPSILON);
        // Dragged user width has no 920px cap; goes up to col_w - 176px.
        assert!((compute_effective_content_width(1800.0, Some(1350.0)) - 1350.0).abs() < f32::EPSILON);
        assert!((compute_effective_content_width(1400.0, Some(1500.0)) - 1224.0).abs() < f32::EPSILON);
        // Right sidebar has no 760px cap; uses min(vw - left - 400, vw * 0.70).
        assert!((compute_max_right_sidebar_width(1920.0, 280.0, 300.0) - 1240.0).abs() < f32::EPSILON);
        assert!((compute_max_right_sidebar_width(1920.0, 0.0, 300.0) - 1344.0).abs() < f32::EPSILON);
    }

    #[test]
    fn startup_cache_roundtrip_preserves_display_metadata() {
        let mut s = State::new();
        s.sessions.clear();
        s.workspaces.clear();
        s.pinned.clear();
        s.archived.clear();
        s.account_name.clear();
        s.catalog = None;
        s.sessions.push(SessionInfo {
            id: "sess-1".into(),
            title: "缓存测试".into(),
            running: true,
            blank: false,
            cwd: "C:/proj".into(),
            updated_at: 123456,
            parent_id: String::new(),
            origin: String::new(),
        });
        s.workspaces.push(net::WorkspaceInfo {
            id: "ws-1".into(),
            path: "C:/proj".into(),
            title: "proj".into(),
            session_ids: vec!["sess-1".into()],
        });
        s.pinned = vec!["sess-1".into()];
        s.account_name = "Alice".into();
        s.catalog = Some(net::CatalogInfo {
            default_spec: Some("deepseek/deepseek-chat".into()),
            groups: vec![net::CatalogGroup {
                id: "deepseek".into(),
                name: "DeepSeek".into(),
                models: vec![net::CatalogModel {
                    id: "deepseek-chat".into(),
                    name: "DeepSeek Chat".into(),
                    efforts: vec![("high".into(), "High".into())],
                    default_effort: Some("high".into()),
                }],
            }],
        });

        let v = serialize_startup_cache_json(&s);
        let mut s2 = State::new();
        s2.sessions.clear();
        s2.workspaces.clear();
        s2.pinned.clear();
        s2.account_name.clear();
        s2.catalog = None;
        apply_startup_cache_json(&mut s2, &v);

        assert_eq!(s2.sessions.len(), 1);
        assert_eq!(s2.sessions[0].title, "缓存测试");
        assert!(!s2.sessions[0].running);
        assert_eq!(s2.workspaces.len(), 1);
        assert!(s2.workspaces_ready);
        assert_eq!(s2.pinned, vec!["sess-1"]);
        assert_eq!(s2.account_name, "Alice");
        assert_eq!(
            s2.catalog.as_ref().and_then(|c| c.default_spec.as_deref()),
            Some("deepseek/deepseek-chat")
        );
    }
}

