//! reduce：session/follow 流帧 → 时间线行，数据驱动。
//! 形状实证（真实 home 157KB snapshot + live 流 + wire-probe 审批捕获）：
//! - snapshot = { type, header, cursor, records[], hasMore, projections }
//!   records 每项与增量帧同形：{ type:"event", event:{ type, seq, time, data } }
//! - user/message:      data.content = [{type:"text",text}]，data.role="user"
//! - assistant/message: data.{turn,step,message:{content:[{type:reasoning|text|tool-call,…}]}}
//!   每个 step 一条完整消息；同 (turn,step) 重发时**替换**而非追加（流式增长语义）
//! - system/message:    data.message.content = [{type:"text",text}]
//! - tool/call:         data.{turn,step,callId,name,arguments(JSON 字符串)}
//! - tool/result:       data.message.{content:[{type,text}],isError,toolCallId,source:{callId}}
//! - turn/start {turn}  turn/end {turn,reason:{kind}}  step/start|end {turn,step}
//! - approval/asked:    data.{id,toolName,callId?,reason?}（无 displayReason）
//! - approval/decided:  data.{id,outcome}，outcome ∈ allowed-once|rejected|cancelled|unavailable
//! - session/title:     data.title 或 projections.values.title（snapshot）
//!
//! Round-2 设计：
//! - 每行带稳定单调 `id`（fold 时分配），view 用它做 key——同 step 替换不再重挂元素。
//! - 工具调用按 callId 全生命周期跟踪：tool-call 块 / tool/call 事件先到的渲染行，
//!   后到的去重；tool/result 并入同一行（`tool_results` 表跨 step 重发存活）。
//! - `working` 是派生状态而不是行：step/start 置 Generating，assistant/message 带
//!   tool-call 块转 Tool，step/end 清除；view 在时间线尾部画动画行。
//! - 审批卡片行由 approval/asked|decided 会话事件折叠（历史回放也正确）；
//!   交互所需的 eventId 在 UI 层的 waterfall 表里（events 流，不进 reducer）。

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    User,
    Assistant,
    Reasoning,
    Tool,
    Error,
    Boundary,
    Log,
    Approval,
    Trigger,
    Retry,
    Compaction,
    WorkflowRun,
    ChangedFiles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutlineItem {
    pub turn: u64,
    pub seq: u64,
    pub prompt: String,
    pub response: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAttachment {
    pub kind: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub attachment_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStage {
    Preparing,
    Running,
    Done,
    Error,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryInfo {
    pub attempt: u64,
    pub max_attempts: Option<u64>,
    pub delay_ms: u64,
    pub error: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionInfo {
    pub id: String,
    pub active: bool,
    pub shadowed_items: u64,
    pub shadowed_tokens: u64,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowMember {
    pub seq: u64,
    pub label: String,
    pub phase: Option<String>,
    pub child_id: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRunInfo {
    pub run_id: String,
    pub name: String,
    pub status: String,
    pub members: Vec<WorkflowMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedFilesRef {
    pub turn: u64,
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnBoundaryInfo {
    pub turn: u64,
    pub duration_ms: u64,
    pub reason_kind: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrajKind {
    Request,
    System,
    User,
    Context,
    Compacted,
    Assistant,
    Tool,
    Subtool,
}

#[derive(Debug, Clone)]
pub struct TrajectoryEntry {
    pub id: u64,
    pub seq: u64,
    pub turn: Option<u64>,
    pub request_num: Option<u64>,
    pub kind: TrajKind,
    pub start_ms: u64,
    pub ttft_ms: Option<u64>,
    pub end_ms: u64,
    pub is_error: bool,
    pub label: String,
    pub preview: String,
    pub inline_result: String,
    pub raw_json: String,
    pub args_json: String,
    pub result_text: String,
    pub call_id: Option<String>,
    pub parent_call_id: Option<String>,
    pub model: String,
    pub provider: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning_text: String,
    pub messages_json: String,
    pub tools_json: String,
}

/// 审批卡片行的结构化负载。outcome 语义（host 源码 dsh-user-approval）：
/// `allowed-once` 批准 / `rejected` 拒绝 / `cancelled` 取消 / `unavailable` 无应答通道。
#[derive(Debug, Clone)]
pub struct ApprovalInfo {
    /// approval/asked 的审批 id（与 approval/decided 关联的唯一键）。
    pub approval_id: String,
    pub tool_name: String,
    pub call_id: Option<String>,
    pub reason: String,
    /// None = 待决；Some(outcome) = 已决（host 规范化后的四态之一）。
    pub outcome: Option<String>,
}

/// 工具行的展开负载：全文（32KB 截断上限）args 与 result。
/// 摘要行进 tool 文本，展开块从这里读——双轨因为结果全文可能几十 KB，
/// 截断上限保证单行进不了 megabyte 级。
#[derive(Debug, Clone)]
pub struct ToolRowInfo {
    pub call_id: String,
    pub name: String,
    /// tool-call arguments 原文（JSON 字符串，截断大写注）。
    pub args_full: String,
    /// (result 全文, is_error)；None = 结果未达。
    pub result_full: Option<(String, bool)>,
    pub result_meta: Option<Value>,
    pub result_images: Vec<UserAttachment>,
    pub stage: ToolStage,
    pub sub_calls: Vec<ToolRowInfo>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub prev_todos: Option<Vec<(String, String)>>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Row {
    /// 稳定单调行 id：fold 时分配，同 step 重发按位复用（见 fold_assistant）。
    pub id: u64,
    pub kind: RowKind,
    pub text: String,
    pub approval: Option<Box<ApprovalInfo>>,
    /// 工具行的展开负载（RowKind::Tool/Error 且来自工具调用时存在）。
    pub tool: Option<ToolRowInfo>,
    /// assistant/message 的 message.id（wire 实证稳定 uuid）——messageFeedback
    /// 的评价目标键；仅 Assistant 行携带，其余行 None。
    pub message_id: Option<String>,
    /// 事件 seq（wire 实证帧级单调）——session/fork atSeq 的分支点坐标；
    /// 仅 assistant 文本行携带（branch 按钮的 fork 精度来源）。
    pub seq: Option<u64>,
    /// 事件 time（epoch millis）——消息时间戳渲染（官方每条消息带时刻）。
    /// user/assistant 行携带；epoch millis 本地时区格式化 HH:MM。
    pub time: Option<u64>,
    /// 回合时长毫秒（仅 Boundary 行，turn/end 实证时长）——轨迹投影段宽数据源。
    pub turn_dur: Option<u64>,
    /// 本行所属 step 的输入 token 数（官方 meta 行「用量 12.2K tok」数据源）——
    /// assistant/message 的 data.usage.inputTokens 直取，同 step 重发随替换更新。
    pub usage_input: Option<u64>,
    pub turn: Option<u64>,
    pub step: Option<u64>,
    pub source_kind: String,
    pub attachments: Vec<UserAttachment>,
    pub streaming: bool,
    pub stopped: bool,
    pub retry: Option<RetryInfo>,
    pub compaction: Option<CompactionInfo>,
    pub workflow: Option<WorkflowRunInfo>,
    pub changed_files: Option<ChangedFilesRef>,
    pub boundary: Option<TurnBoundaryInfo>,
}

impl Row {
    pub fn new(kind: RowKind, text: impl Into<String>) -> Row {
        Row {
            id: 0,
            kind,
            text: text.into(),
            approval: None,
            tool: None,
            message_id: None,
            seq: None,
            time: None,
            turn_dur: None,
            usage_input: None,
            turn: None,
            step: None,
            source_kind: String::new(),
            attachments: Vec::new(),
            streaming: false,
            stopped: false,
            retry: None,
            compaction: None,
            workflow: None,
            changed_files: None,
            boundary: None,
        }
    }
}

/// 工作指示相位（派生状态，不落行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Working {
    /// step/start 后、assistant/message 前：模型生成中。
    Generating { turn: u64, step: u64 },
    /// assistant/message 带 tool-call 块或 tool/call 到达：工具执行中（含等审批）。
    Tool { turn: u64, step: u64, name: String },
}

impl Working {
    pub fn label(&self) -> String {
        match self {
            Working::Generating { .. } => "正在思考".to_string(),
            Working::Tool { name, .. } => format!("正在执行 {name}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalState {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: String,
    pub blocked_reason: Option<String>,
    pub rounds_started: u64,
    pub max_rounds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContextBreakdown {
    pub system_tokens: u64,
    pub tools_tokens: u64,
    pub message_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentEntry {
    pub id: String,
    pub mode: String,
    pub label: String,
}

#[derive(Default)]
pub struct Timeline {
    pub rows: Vec<Row>,
    /// 最近一条 assistant/message 的 (turn, step) 及其行区间 [start, end)：
    /// 同 step 重发时整段替换（流式增长的完整快照语义）。
    open_step: Option<(u64, u64, usize, usize)>,
    seen_once: std::collections::BTreeSet<String>,
    /// 已渲染的工具调用 id：assistant/message 的 tool-call 块与独立 tool/call
    /// 事件描述同一次调用（实证 seq 15/16 同 id），按 id 去重。
    seen_tool_calls: std::collections::BTreeSet<String>,
    /// callId → 工具行 id：tool/result 到达时原位合并结果。
    tool_rows: std::collections::BTreeMap<String, u64>,
    /// callId → (结果摘要, is_error, full_text)：结果先存表，行重建（同 step 替换）时带出，
    /// 这样合并不因 assistant 重发丢失。
    tool_results: std::collections::BTreeMap<String, (String, bool, String)>,
    tool_result_extras: std::collections::BTreeMap<String, (Option<Value>, Vec<UserAttachment>)>,
    ptc_subcalls: std::collections::BTreeMap<String, Vec<ToolRowInfo>>,
    tool_timings: std::collections::BTreeMap<String, (u64, u64, Option<String>)>,
    todo_prev_snapshots: std::collections::BTreeMap<String, Vec<(String, String)>>,
    workflow_rows: std::collections::BTreeMap<String, u64>,
    live_attempt_id: Option<String>,
    live_turn: u64,
    live_step: u64,
    live_text: String,
    live_reasoning: String,
    live_tools: Vec<(Option<u64>, String, String, String)>,
    live_row_ids: Vec<u64>,
    /// token 用量：(turn,step) → (uncached_input, output, cache_read, cache_write)。
    /// host token-meter 同构——usage 按 step 替换式累计（同 step 重发覆盖，
    /// 跨 step 求和）；assistant/message 的 data.usage 直取（usageOf 实证路径）。
    usage_steps: std::collections::BTreeMap<(u64, u64), (u64, u64, u64, u64)>,
    reasoning_steps: std::collections::BTreeMap<(u64, u64), u64>,
    pub projected_token_usage: Option<(u64, u64, u64, u64, u64)>,
    pub turn_outline: Vec<TurnOutlineItem>,
    pub turn_start_ms: Option<u64>,
    pub compaction_active: Option<String>,
    pub trajectory: Vec<TrajectoryEntry>,
    active_turn: Option<u64>,
    request_counter: u64,
    step_start_times: std::collections::BTreeMap<(u64, u64), u64>,
    step_first_chunk_times: std::collections::BTreeMap<(u64, u64), u64>,
    traj_step_ids: std::collections::BTreeMap<(u64, u64), u64>,
    traj_tool_ids: std::collections::BTreeMap<String, u64>,
    /// 当前模型的上下文窗口：request/context 事件的 data.contextWindow 或 contextPressure 投影。
    pub context_window: u64,
    /// contextPressure 投影给出的当前占用 tokens（surfaceTokens / pressureTokens）。
    pub context_used_tokens: u64,
    /// contextBreakdown 投影（系统提示词 / 工具定义 / 对话消息 tokens）。
    pub context_breakdown: Option<ContextBreakdown>,
    /// GoalBar 状态：来自 snapshot.projections.values.goal 与 goal/change 事件。
    pub goal: Option<GoalState>,
    /// Plan 模式开关（projections.values.plan 与 plan/mode 事件）。
    pub plan_active: bool,
    /// 当前子智能体身份模式（"one-shot" | "continuable" | "unknown"）。
    pub subagent_mode: Option<String>,
    /// 子智能体目录：来自 projections.values.subagentCatalog 与 subagent/catalog 事件。
    pub subagents: Vec<SubagentEntry>,
    /// 活跃会话统计：turn / step 计数与累计时长/首字延迟/解码速率（来自 sessionStats 投影或运行期累计）。
    pub turn_count: u64,
    pub step_count: u64,
    pub total_duration_ms: u64,
    pub llm_ms: u64,
    pub tool_ms: u64,
    pub ttft_ms: u64,
    pub ttft_steps: u64,
    pub decode_ms: u64,
    pub decode_tokens: u64,
    /// 审批 id → outcome 的暂存：decided 先于 asked 折叠（跨页边界）时存这里，
    /// asked 到达时取出——避免跨页断链的卡片永远 pending。
    decided_outcomes: std::collections::BTreeMap<String, String>,
    /// 进行中斜杠命令：commandId → 名称——command/done 只带 commandId，
    /// 行反馈需要 run 阶段登记的名称配对（recordInput=false 的命令 args 缺席）。
    pending_commands: std::collections::BTreeMap<String, String>,
    /// 权限预设/审批策略的基线值：首现静默建基线，mid-session 变更才落反馈行
    /// （/permission 斜杠命令的生效证据——session 开端静态事实不值得成行）。
    last_permission_preset: Option<String>,
    last_approval_policy: Option<String>,
    /// 工作指示相位：派生状态，view 在尾部画行。
    pub working: Option<Working>,
    /// snapshot/page 分页状态：最老已加载 seq 与是否还有更早页。
    pub oldest_seq: Option<u64>,
    /// turn 开始时刻（epoch millis，wire 帧 time 实证）——turn/end 算时长。
    /// 快照折叠时历史 turn 可能只见 end 不见 start（页面窗口）——缺 start 则不显时长。
    turn_starts: std::collections::HashMap<u64, u64>,
    /// 最近完成 turn 的 tok/s（出 token/时长秒——官方首枚指标 chip 组件）。
    last_rate: Option<f64>,
    pub has_more: bool,
    /// follow opening 的 cursor（含头日志切点）——session/page 的 throughSeq 实参，
    /// 整个分页过程固定不变（host 语义实证：throughSeq 是 follow 快照的 inclusive
    /// log cut，分页游标走 beforeSeq；throughSeq 超过当前日志 cursor 会被拒绝）。
    pub cut: Option<u64>,
    pub title: String,
    /// opening snapshot 已经折叠过。`clear` 之后回到 false，视图用它区分
    /// 「快照还在路上」和「快照确认这个会话没有消息」。
    pub history_loaded: bool,
    /// 会话当前模型 "provider/model"：snapshot 的 projections.values.modelSelection
    ///（next ?? lastUsed，host 投影定义）与增量 model/selection 事件维护；
    /// None = 未选择（新会话继承 host catalog default）。
    pub model_spec: Option<String>,
    /// 当前 reasoning effort id（modelSelection.reasoningEffort 投影/事件维护）——
    /// None = 未显式设置（host 用模型默认档）；UI 对照 catalog efforts 判显隐。
    pub model_effort: Option<String>,
    /// 会话 agent preset id（Standard mode 选择器语义）：snapshot projections.values.agentPreset
    /// 基线 + agent-preset/selected 事件增量。None = host 默认预设。
    pub agent_preset: Option<String>,
    /// 排队输入（next-turn 箱）：inbox 投影折叠——snapshot 的 projections.values.inbox
    /// 全集替换 + 增量 agent/inbox/spliced 事件的 splice 重放（host 投影同构：
    /// start/removedCount/inserted 三段式，itemId 跨两箱唯一）。项 = (itemId, 文本预览)。
    pub inbox_next_turn: Vec<(String, String)>,
    /// 排队输入（next-step 箱）：语义同上。next-step 项在当前 step 间隙即消费，
    /// next-turn 项等下个 turn——UI 合并显示但保留箱位语义供 remove 精确寻址。
    pub inbox_next_step: Vec<(String, String)>,
    /// agent 任务清单：todo/write 全量重写语义（非增量）+ snapshot todos 投影——
    /// 项 = (content, status)；status ∈ completed/pending/in_progress（schema 实证）。
    /// 是"当前状态"而非历史事件——UI 渲染为常驻条而非时间线行。
    pub todos: Vec<(String, String)>,
    /// 交付物清单：deliverables/presented 事件累积（present 工具语义=agent 明示
    /// 「这是我产出的文件」）。(path, description)——path 去重后写覆盖（同文件
    /// 多次交付取最新描述）；按 turn 归档到 turn_deliverables 供回合卡展示。
    pub deliverables: Vec<(String, String)>,
    pub turn_deliverables: std::collections::BTreeMap<u64, Vec<(String, String)>>,
    next_id: u64,
}

/// 抠 content 块数组里某 type 的全部文本。
fn blocks_text(content: Option<&Value>, want: &str) -> String {
    let Some(Value::Array(blocks)) = content else { return String::new() };
    let mut out = String::new();
    for b in blocks {
        if b.get("type").and_then(Value::as_str) == Some(want)
            && let Some(t) = b.get("text").and_then(Value::as_str)
        {
            out.push_str(t);
        }
    }
    out
}

/// 展开全文的上限截断：32KB——覆盖几乎全部工具结果（文件读取/命令输出），
/// 超出部分注记截断。UTF-8 边界安全。
fn cap_full(text: &str) -> String {
    const CAP: usize = 32 * 1024;
    if text.len() <= CAP {
        text.to_string()
    } else {
        format!("{}
…（全文 {} 字符，截断至 32KB）", floor_char_boundary(text, CAP), text.len())
    }
}

fn compact(v: &Value, max: usize) -> String {
    let s = if v.is_string() { v.as_str().unwrap_or("").to_string() } else { v.to_string() };
    if s.len() <= max { s } else { format!("{}…", floor_char_boundary(&s, max)) }
}

/// UTF-8 安全截断：byte index 落在多字节字符内部时回退到字符边界。
/// （实证 panic 修复：中文 3 字节/字，`&s[..140]` 落在 '和' 139..142 内部。）
pub fn floor_char_boundary(s: &str, idx: usize) -> &str {
    let mut end = idx.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// inbox 项解析：(itemId, 文本预览)。消息形状未完整公开——host 侧只用 `.id` 做
/// 唯一性约束（agent-loop 投影实证）；文本按 user/message 同构的 content 块抽取，
/// 兜底紧凑 JSON（项形状漂移时仍可见而非消失）。
fn parse_inbox_item(v: &Value) -> (String, String) {
    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let text = blocks_text(v.get("content"), "text");
    let text = if text.is_empty() { compact(v, 120) } else { text };
    (id, text)
}

fn parse_inbox_box(arr: Option<&Value>) -> Vec<(String, String)> {
    arr.and_then(Value::as_array).map(|a| a.iter().map(parse_inbox_item).collect()).unwrap_or_default()
}

/// todo 项数组解析：(content, status)——schema 实证 {content, status∈completed|pending|in_progress}；
/// 防御：非数组/null 得空清单，畸形项跳过。
fn parse_todos(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| a.iter().filter_map(|it| {
            let content = it.get("content").and_then(Value::as_str)?.to_string();
            let status = it.get("status").and_then(Value::as_str).unwrap_or("pending").to_string();
            Some((content, status))
        }).collect())
        .unwrap_or_default()
}

/// 从参数 JSON 里抠一个适合单行展示的摘要。
fn args_brief(args: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(args) {
        // 优先捡路径类字段，参数最可读的部分。
        for key in ["file_path", "path", "command", "cmd", "query", "pattern", "url"] {
            if let Some(s) = v.get(key).and_then(Value::as_str) {
                let one_line = s.lines().next().unwrap_or("");
                return compact(&Value::String(one_line.to_string()), 80);
            }
        }
    }
    compact(&Value::String(args.to_string()), 80)
}

fn parse_attachment_block(b: &Value, default_kind: &str) -> UserAttachment {
    let att = b.get("attachment").unwrap_or(b);
    let kind = if default_kind == "image" {
        "image".to_string()
    } else {
        "file".to_string()
    };
    let default_name = if kind == "image" { "image" } else { "attachment" };
    let default_mime = if kind == "image" { "image/png" } else { "" };
    let name = att
        .get("name")
        .or_else(|| att.get("filename"))
        .or_else(|| att.get("path"))
        .or_else(|| b.get("name"))
        .or_else(|| b.get("filename"))
        .or_else(|| b.get("path"))
        .and_then(Value::as_str)
        .unwrap_or(default_name)
        .to_string();
    let size = att
        .get("bytes")
        .or_else(|| att.get("size"))
        .or_else(|| b.get("bytes"))
        .or_else(|| b.get("size"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mime = att
        .get("mediaType")
        .or_else(|| att.get("mimeType"))
        .or_else(|| b.get("mediaType"))
        .or_else(|| b.get("mimeType"))
        .and_then(Value::as_str)
        .unwrap_or(default_mime)
        .to_string();
    let attachment_id = att
        .get("attachmentId")
        .or_else(|| att.get("id"))
        .or_else(|| att.get("uri"))
        .or_else(|| b.get("attachmentId"))
        .or_else(|| b.get("id"))
        .or_else(|| b.get("uri"))
        .and_then(Value::as_str)
        .map(str::to_string);
    UserAttachment { kind, name, size, mime, attachment_id }
}

fn is_token_delta(chunk: &Value) -> bool {
    match chunk.get("type").and_then(Value::as_str).unwrap_or("") {
        "text-delta" | "reasoning-delta" => !chunk
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .is_empty(),
        "tool-call-delta" => {
            !chunk
                .get("argumentsDelta")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
                || chunk.get("name").and_then(Value::as_str).is_some()
        }
        _ => false,
    }
}

fn assistant_stream_first_token_time(stream: &Value) -> Option<u64> {
    let arr = stream.as_array()?;
    for rec in arr {
        let rty = rec.get("type").and_then(Value::as_str).unwrap_or("");
        if rty == "chunk" {
            if is_token_delta(&rec["chunk"])
                && let Some(t) = rec.get("time").and_then(Value::as_u64)
            {
                return Some(t);
            }
            continue;
        }
        if rty == "tool-call-chunks" && rec.get("name").and_then(Value::as_str).is_some() {
            return rec.get("time0").and_then(Value::as_u64);
        }
        let fragments = rec
            .get("args")
            .or_else(|| rec.get("texts"))
            .and_then(Value::as_array);
        let dt = rec.get("dt").and_then(Value::as_array);
        let Some(mut t) = rec.get("time0").and_then(Value::as_u64) else {
            continue;
        };
        if let Some(frags) = fragments {
            for (idx, frag) in frags.iter().enumerate() {
                if idx > 0 {
                    t += dt
                        .and_then(|d| d.get(idx - 1))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
                if !frag.as_str().unwrap_or("").is_empty() {
                    return Some(t);
                }
            }
        }
    }
    None
}

fn shell_result_failed(tool_name: &str, text: &str) -> bool {
    if !matches!(tool_name, "bash" | "pwsh" | "shell" | "terminal") {
        return false;
    }
    let Some(last_line) = text.trim_end_matches(['\r', '\n']).lines().last() else {
        return false;
    };
    if let Some(rest) = last_line.strip_prefix("[killed by signal: ")
        && rest.ends_with(']')
    {
        return true;
    }
    if let Some(rest) = last_line.strip_prefix("[exit code: ")
        && let Some(num_s) = rest.strip_suffix(']')
        && let Ok(code) = num_s.trim().parse::<i64>()
    {
        return code != 0;
    }
    false
}

impl Timeline {
    /// token 用量汇总：(input 合计, output 合计)——input 侧全量 buckets 求和
    /// （uncached+cache_read+cache_write，host token-meter 同构口径）。
    /// 当前权限预设（permission/preset 事件流基线）——composer access-mode chip 数据源。
    pub fn permission_preset(&self) -> Option<&str> {
        self.last_permission_preset.as_deref()
    }

    /// turn/step 计数（官方状态 chip「3 turns 29 steps」等价面）：
    /// usage_steps 键控——turn 数=去重 turn 数，step 数=记录条数。
    /// 最近完成 turn 的 tok/s（None=尚无完成 turn 或数据不足）。
    pub fn tok_rate(&self) -> Option<f64> {
        self.last_rate
    }

    pub fn turn_step_counts(&self) -> (usize, usize) {
        let mut turns = std::collections::HashSet::new();
        for &(t, _) in self.usage_steps.keys() {
            turns.insert(t);
        }
        (turns.len(), self.usage_steps.len())
    }

    /// 缓存命中率：cache_read / 输入侧全量（host cache-hit 口径——
    /// 命中部分是免重新计费的读取）。无输入返回 0。
    pub fn cache_hit_rate(&self) -> f64 {
        let (ui, _, cr, cw, _) = self.token_usage_detailed();
        let total = ui + cr + cw;
        if total == 0 { 0.0 } else { cr as f64 / total as f64 }
    }

    pub fn token_usage(&self) -> (u64, u64) {
        let (ui, out, cr, cw, _) = self.token_usage_detailed();
        (ui + cr + cw, out)
    }

    /// 详细 token 分桶：(uncached_input, output, cache_read, cache_write, reasoning)。
    pub fn token_usage_detailed(&self) -> (u64, u64, u64, u64, u64) {
        let mut ui = 0u64;
        let mut out = 0u64;
        let mut cr = 0u64;
        let mut cw = 0u64;
        for &(i, o, r, w) in self.usage_steps.values() {
            ui += i;
            out += o;
            cr += r;
            cw += w;
        }
        let reas: u64 = self.reasoning_steps.values().sum();
        if let Some((pui, pout, pcr, pcw, preas)) = self.projected_token_usage
            && pui + pout + pcr + pcw >= ui + out + cr + cw
        {
            return (pui, pout, pcr, pcw, preas.max(reas));
        }
        (ui, out, cr, cw, reas)
    }

    /// 当前上下文占用：优先使用 contextPressure 投影，回落最新 step 的全量输入。
    pub fn latest_input(&self) -> u64 {
        if self.context_used_tokens > 0 {
            return self.context_used_tokens;
        }
        self.usage_steps
            .iter()
            .next_back()
            .map(|(_, &(i, _, cr, cw))| i + cr + cw)
            .unwrap_or(0)
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.open_step = None;
        self.seen_once.clear();
        self.seen_tool_calls.clear();
        self.tool_rows.clear();
        self.tool_results.clear();
        self.tool_result_extras.clear();
        self.ptc_subcalls.clear();
        self.tool_timings.clear();
        self.todo_prev_snapshots.clear();
        self.workflow_rows.clear();
        self.live_attempt_id = None;
        self.live_turn = 0;
        self.live_step = 0;
        self.live_text.clear();
        self.live_reasoning.clear();
        self.live_tools.clear();
        self.live_row_ids.clear();
        self.usage_steps.clear();
        self.reasoning_steps.clear();
        self.projected_token_usage = None;
        self.turn_outline.clear();
        self.turn_start_ms = None;
        self.compaction_active = None;
        self.trajectory.clear();
        self.active_turn = None;
        self.request_counter = 0;
        self.step_start_times.clear();
        self.step_first_chunk_times.clear();
        self.traj_step_ids.clear();
        self.traj_tool_ids.clear();
        self.context_window = 0;
        self.context_used_tokens = 0;
        self.context_breakdown = None;
        self.goal = None;
        self.plan_active = false;
        self.subagent_mode = None;
        self.subagents.clear();
        self.turn_count = 0;
        self.step_count = 0;
        self.total_duration_ms = 0;
        self.llm_ms = 0;
        self.tool_ms = 0;
        self.ttft_ms = 0;
        self.ttft_steps = 0;
        self.decode_ms = 0;
        self.decode_tokens = 0;
        self.decided_outcomes.clear();
        self.pending_commands.clear();
        self.last_permission_preset = None;
        self.last_approval_policy = None;
        self.agent_preset = None;
        self.working = None;
        self.oldest_seq = None;
        self.turn_starts.clear();
        self.last_rate = None;
        self.has_more = false;
        self.cut = None;
        self.title.clear();
        self.history_loaded = false;
        self.inbox_next_turn.clear();
        self.inbox_next_step.clear();
        self.todos.clear();
        self.deliverables.clear();
        self.turn_deliverables.clear();
        // next_id 不清零：id 只需稳定唯一，跨会话单调无妨。
    }

    fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// 应用单条投影键值（snapshot.projections.values.* 与实时 session/projection 帧同源入口）。
    pub fn apply_projection_value(&mut self, key: &str, v: &Value) {
        match key {
            "title" => {
                if let Some(t) = v.as_str() {
                    self.title = t.to_string();
                } else if v.is_null() {
                    self.title.clear();
                }
            }
            "agentPreset" => {
                self.agent_preset = v.as_str().map(str::to_string);
            }
            "modelSelection" => {
                let pick = v.get("next").filter(|n| !n.is_null()).or_else(|| v.get("lastUsed"));
                self.model_effort = pick
                    .and_then(|sel| sel.get("reasoningEffort"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.model_spec = pick.and_then(|sel| {
                    let p = sel.get("provider").and_then(Value::as_str)?;
                    let m = sel.get("model").and_then(Value::as_str)?;
                    Some(format!("{p}/{m}"))
                });
            }
            "inbox" => {
                self.inbox_next_turn =
                    parse_inbox_box(v.get("next-turn").or_else(|| v.get("nextTurn")));
                self.inbox_next_step =
                    parse_inbox_box(v.get("next-step").or_else(|| v.get("nextStep")));
            }
            "todos" => {
                self.todos = parse_todos(v);
            }
            "goal" => {
                let gobj = v.get("goal").unwrap_or(v);
                if gobj.is_null() {
                    self.goal = None;
                } else if let Some(id) = gobj.get("id").and_then(Value::as_str) {
                    let revision = gobj.get("revision").and_then(Value::as_u64).unwrap_or(0);
                    let objective = gobj
                        .get("objective")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let phase = gobj
                        .get("phase")
                        .and_then(Value::as_str)
                        .unwrap_or("active")
                        .to_string();
                    let blocked_reason = gobj
                        .get("blockedReason")
                        .and_then(|r| {
                            r.get("message")
                                .and_then(Value::as_str)
                                .or_else(|| r.as_str())
                        })
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let max_rounds = gobj
                        .get("maxGoalRounds")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let rounds_started = v
                        .get("roundsStarted")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.goal = Some(GoalState {
                        id: id.to_string(),
                        revision,
                        objective,
                        phase,
                        blocked_reason,
                        rounds_started,
                        max_rounds,
                    });
                }
            }
            "plan" => {
                if v.is_null() {
                    self.plan_active = false;
                } else if let Some(b) = v.as_bool() {
                    self.plan_active = b;
                } else if let Some(active) = v.get("active").and_then(Value::as_bool) {
                    let pending = v.get("pending").and_then(Value::as_bool).unwrap_or(false);
                    self.plan_active = if pending { !active } else { active };
                }
            }
            "contextPressure" => {
                if let Some(cw) = v.get("contextWindow").and_then(Value::as_u64) {
                    self.context_window = cw;
                }
                if let Some(used) = v
                    .get("projectedTokens")
                    .and_then(Value::as_u64)
                    .or_else(|| v.get("pressureTokens").and_then(Value::as_u64))
                {
                    self.context_used_tokens = used;
                }
            }
            "contextBreakdown" => {
                if v.is_null() {
                    self.context_breakdown = None;
                } else {
                    self.context_breakdown = Some(ContextBreakdown {
                        system_tokens: v.get("systemTokens").and_then(Value::as_u64).unwrap_or(0),
                        tools_tokens: v.get("toolsTokens").and_then(Value::as_u64).unwrap_or(0),
                        message_tokens: v.get("messageTokens").and_then(Value::as_u64).unwrap_or(0),
                    });
                }
            }
            "tokenUsage" => {
                if v.is_null() {
                    self.projected_token_usage = None;
                } else {
                    let ui = v
                        .get("uncachedInputTokens")
                        .and_then(Value::as_u64)
                        .or_else(|| v.get("inputTokens").and_then(Value::as_u64))
                        .unwrap_or(0);
                    let out = v.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
                    let cr = v.get("cacheReadTokens").and_then(Value::as_u64).unwrap_or(0);
                    let cw = v.get("cacheWriteTokens").and_then(Value::as_u64).unwrap_or(0);
                    let reas = v.get("reasoningTokens").and_then(Value::as_u64).unwrap_or(0);
                    self.projected_token_usage = Some((ui, out, cr, cw, reas));
                }
            }
            "turnOutline" => {
                if let Some(arr) = v
                    .as_array()
                    .or_else(|| v.get("turns").and_then(Value::as_array))
                    .or_else(|| v.get("items").and_then(Value::as_array))
                {
                    self.turn_outline = arr
                        .iter()
                        .filter_map(|item| {
                            let turn = item.get("turn").and_then(Value::as_u64)?;
                            let seq = item.get("seq").and_then(Value::as_u64).unwrap_or(0);
                            let prompt = item
                                .get("prompt")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let response = item
                                .get("response")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Some(TurnOutlineItem {
                                turn,
                                seq,
                                prompt,
                                response,
                            })
                        })
                        .collect();
                } else if v.is_null() {
                    self.turn_outline.clear();
                }
            }
            "subagent" => {
                if v.is_null() {
                    self.subagent_mode = None;
                } else if let Some(mode) = v.get("mode").and_then(Value::as_str) {
                    self.subagent_mode = Some(mode.to_string());
                }
            }
            "subagentCatalog" => {
                if let Some(arr) = v.as_array() {
                    self.subagents = arr
                        .iter()
                        .filter_map(|e| {
                            let id = e.get("id").and_then(Value::as_str)?.to_string();
                            let mode = e
                                .get("mode")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown")
                                .to_string();
                            let label = e
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Some(SubagentEntry { id, mode, label })
                        })
                        .collect();
                }
            }
            "sessionStats" => {
                if let Some(turns) = v.get("turns").and_then(Value::as_u64) {
                    self.turn_count = turns;
                }
                if let Some(steps) = v.get("steps").and_then(Value::as_u64) {
                    self.step_count = steps;
                }
                if let Some(llm) = v.get("llmMs").and_then(Value::as_u64) {
                    self.llm_ms = llm;
                }
                if let Some(tool) = v.get("toolMs").and_then(Value::as_u64) {
                    self.tool_ms = tool;
                }
                if let Some(ttft) = v.get("ttftMs").and_then(Value::as_u64) {
                    self.ttft_ms = ttft;
                }
                if let Some(ttft_n) = v.get("ttftSteps").and_then(Value::as_u64) {
                    self.ttft_steps = ttft_n;
                }
                if let Some(dec_ms) = v.get("decodeMs").and_then(Value::as_u64) {
                    self.decode_ms = dec_ms;
                }
                if let Some(dec_tok) = v.get("decodeTokens").and_then(Value::as_u64) {
                    self.decode_tokens = dec_tok;
                }
                if self.llm_ms > 0 || self.tool_ms > 0 {
                    self.total_duration_ms = self.llm_ms + self.tool_ms;
                }
            }
            "permissions" => {
                // 官方芯片读的是投影 view.currentValue，不是事件里的 preset 字段。
                if let Some(p) = v
                    .get("currentValue")
                    .or_else(|| v.get("preset"))
                    .and_then(Value::as_str)
                {
                    self.last_permission_preset =
                        if p.is_empty() { None } else { Some(p.to_string()) };
                }
            }
            _ => {}
        }
    }

    /// 当前 open step 覆盖的行区间 [start, end)（rows 下标，None = 无打开的 step）。
    /// 这段行还会被同 step 重发整段替换、文本仍在流式增长——view 用它给
    /// markdown 行开 streaming 渲染（对未闭合标记的宽容尾巴）；区间外的行已定稿。
    /// 注意 close_step 由 tool/call、turn/end 等后续事件触发而非 step/end（实证
    /// 语义，容忍迟到的同 step 重发），所以 streaming 标记最晚在 turn/end 落下——
    /// 定稿文本在 streaming 模式下渲染无差异，只有未闭合尾巴的宽容度不同。
    /// 只读访问器：折叠语义不变。
    pub fn open_rows(&self) -> Option<(usize, usize)> {
        self.open_step.map(|(_, _, start, end)| (start, end))
    }

    /// 追加一行并分配单调 id——view key 依赖唯一性，UI 层推日志/错误行
    /// 必须走这里而不是直接 rows.push（Row::new 的 id 恒 0 会撞 key）。
    pub fn push(&mut self, kind: RowKind, text: impl Into<String>) {
        let id = self.alloc_id();
        self.rows.push(Row { id, ..Row::new(kind, text) });
    }

    fn close_step(&mut self) {
        self.open_step = None;
    }

    fn clear_live_stream(&mut self) {
        if !self.live_row_ids.is_empty() {
            let drop_ids = &self.live_row_ids;
            self.rows.retain(|r| !drop_ids.contains(&r.id));
            self.live_row_ids.clear();
        }
        self.live_attempt_id = None;
        self.live_text.clear();
        self.live_reasoning.clear();
        self.live_tools.clear();
    }

    fn sync_live_rows(&mut self) {
        let prev_ids = std::mem::take(&mut self.live_row_ids);
        if !prev_ids.is_empty() {
            self.rows.retain(|r| !prev_ids.contains(&r.id));
        }
        let mut live_rows: Vec<Row> = Vec::new();
        if !self.live_reasoning.is_empty() {
            let mut r = Row::new(RowKind::Reasoning, self.live_reasoning.clone());
            r.turn = Some(self.live_turn);
            r.step = Some(self.live_step);
            r.streaming = true;
            live_rows.push(r);
        }
        if !self.live_text.is_empty() {
            let mut r = Row::new(RowKind::Assistant, self.live_text.clone());
            r.turn = Some(self.live_turn);
            r.step = Some(self.live_step);
            r.streaming = true;
            live_rows.push(r);
        }
        for (_, cid, name, args) in &self.live_tools {
            let disp_name = if name.is_empty() { "?" } else { name.as_str() };
            let call_line = format!("→ {disp_name}  {}", args_brief(args));
            let mut r = Row::new(RowKind::Tool, call_line);
            r.turn = Some(self.live_turn);
            r.step = Some(self.live_step);
            r.streaming = true;
            r.tool = Some(ToolRowInfo {
                call_id: cid.clone(),
                name: disp_name.to_string(),
                args_full: cap_full(args),
                result_full: None,
                result_meta: None,
                result_images: Vec::new(),
                stage: ToolStage::Preparing,
                sub_calls: Vec::new(),
                start_ms: 0,
                end_ms: 0,
                prev_todos: None,
                error_code: None,
            });
            live_rows.push(r);
        }
        for (i, r) in live_rows.iter_mut().enumerate() {
            let rid = if i < prev_ids.len() { prev_ids[i] } else { self.alloc_id() };
            r.id = rid;
            self.live_row_ids.push(rid);
        }
        self.rows.extend(live_rows);
    }

    fn apply_live_chunk(&mut self, turn: u64, step: u64, time: u64, chunk: &Value) {
        if turn > 0 {
            self.live_turn = turn;
        }
        if step > 0 {
            self.live_step = step;
        }
        let t_eff = if self.live_turn > 0 {
            self.live_turn
        } else {
            self.active_turn.unwrap_or(0)
        };
        let s_eff = self.live_step;
        if time > 0 && s_eff > 0 && is_token_delta(chunk) {
            self.step_first_chunk_times.entry((t_eff, s_eff)).or_insert(time);
        }
        if self.working.is_none() && s_eff > 0 {
            self.working = Some(Working::Generating { turn: t_eff, step: s_eff });
        }
        match chunk.get("type").and_then(Value::as_str).unwrap_or("") {
            "text-delta" => {
                if let Some(t) = chunk.get("text").and_then(Value::as_str) {
                    self.live_text.push_str(t);
                }
            }
            "reasoning-delta" => {
                if let Some(t) = chunk.get("text").and_then(Value::as_str) {
                    self.live_reasoning.push_str(t);
                }
            }
            "tool-call-delta" => {
                let idx = chunk.get("index").and_then(Value::as_u64);
                let cid = chunk
                    .get("id")
                    .or_else(|| chunk.get("callId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let name = chunk.get("name").and_then(Value::as_str).unwrap_or("");
                let delta = chunk.get("argumentsDelta").and_then(Value::as_str).unwrap_or("");
                if let Some(slot) = self.live_tools.iter_mut().find(|t| {
                    (!cid.is_empty() && t.1 == cid) || (idx.is_some() && t.0 == idx)
                }) {
                    if slot.1.is_empty() && !cid.is_empty() {
                        slot.1 = cid.to_string();
                    }
                    if slot.2.is_empty() && !name.is_empty() {
                        slot.2 = name.to_string();
                    }
                    slot.3.push_str(delta);
                } else {
                    self.live_tools.push((idx, cid.to_string(), name.to_string(), delta.to_string()));
                }
            }
            _ => {}
        }
        self.sync_live_rows();
    }

    fn fold_assistant_stream_frame(&mut self, value: &Value) {
        let frame = value.get("frame").unwrap_or(value);
        let fty = frame.get("type").and_then(Value::as_str).unwrap_or("");
        let (wt, ws) = match self.working {
            Some(Working::Generating { turn, step }) | Some(Working::Tool { turn, step, .. }) => {
                (turn, step)
            }
            None => (self.active_turn.unwrap_or(0), 0),
        };
        match fty {
            "start" => {
                self.clear_live_stream();
                self.live_attempt_id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.live_turn = frame.get("turn").and_then(Value::as_u64).unwrap_or(wt);
                self.live_step = frame.get("step").and_then(Value::as_u64).unwrap_or(ws);
                self.working = Some(Working::Generating {
                    turn: self.live_turn,
                    step: self.live_step,
                });
            }
            "chunk" => {
                let attempt_ok = self.live_attempt_id.as_deref().is_none_or(|cur| {
                    frame.get("attemptId").and_then(Value::as_str).is_none_or(|a| a == cur)
                });
                if !attempt_ok {
                    return;
                }
                let turn = frame.get("turn").and_then(Value::as_u64).unwrap_or(self.live_turn.max(wt));
                let step = frame.get("step").and_then(Value::as_u64).unwrap_or(self.live_step.max(ws));
                let time = frame.get("time").and_then(Value::as_u64).unwrap_or(0);
                self.apply_live_chunk(turn, step, time, &frame["chunk"]);
            }
            "end" => {
                self.live_attempt_id = None;
                let kind = frame
                    .get("outcome")
                    .and_then(|o| o.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if matches!(kind, "abandoned" | "failed") {
                    self.clear_live_stream();
                }
            }
            _ => {}
        }
    }

    /// session/follow item 帧的内层 value（`{type:"snapshot"|"event",…}`）。
    pub fn fold(&mut self, value: &Value) {
        let ty = value.get("type").and_then(Value::as_str).unwrap_or("?");
        match ty {
            // snapshot 是 follow opening 的权威全量（重连重同步的语义基础）：
            // 先清空再折叠——首次 follow 时时间线本就为空（clear 是无操作），
            // 重连重 follow 时这正是丢弃断连期间不确定状态、按快照重建的正确语义。
            // 更老的历史不丢：hasMore/cut 由快照重设，分页可重新回翻。
            "snapshot" => {
                self.clear();
                self.fold_snapshot(value);
            }
            "event" => self.fold_record(value),
            "assistant-stream" => self.fold_assistant_stream_frame(value),
            "projection" => {
                if let (Some(k), Some(val)) = (
                    value.get("key").and_then(Value::as_str),
                    value.get("value"),
                ) {
                    self.apply_projection_value(k, val);
                }
            }
            other => {
                let _ = other;
            }
        }
    }

    /// 单条 `{type:"event",event:{…}}` 记录（增量帧与 snapshot.records 项同形）。
    pub fn fold_record(&mut self, record: &Value) {
        let ev = &record["event"];
        let ety = ev.get("type").and_then(Value::as_str).unwrap_or("?");
        let data = ev.get("data").cloned().unwrap_or(Value::Null);
        let seq = ev.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let time = ev.get("time").and_then(Value::as_u64).unwrap_or(0);
        self.fold_event(ety, &data, seq, time);
    }

    fn fold_snapshot(&mut self, value: &Value) {
        self.history_loaded = true;
        // 标题在 projections.values.title。
        if let Some(t) = value
            .get("projections")
            .and_then(|p| p.get("values"))
            .and_then(|v| v.get("title"))
            .and_then(Value::as_str)
        {
            self.title = t.to_string();
        }
        // 模型选择投影：next（待生效/已选）优先，回落 lastUsed（最近实际使用）。
        // host modelSelectionProjection wire view = {lastUsed, next}（dsh-api-session-controller）。
        let ms = value.get("projections").and_then(|p| p.get("values")).and_then(|v| v.get("modelSelection"));
        if let Some(ms) = ms {
            let pick = ms.get("next").filter(|n| !n.is_null()).or_else(|| ms.get("lastUsed"));
            self.model_effort = pick.and_then(|sel| sel.get("reasoningEffort")).and_then(Value::as_str).map(str::to_string);
            self.model_spec = pick.and_then(|sel| {
                let p = sel.get("provider").and_then(Value::as_str)?;
                let m = sel.get("model").and_then(Value::as_str)?;
                Some(format!("{p}/{m}"))
            });
        }
        // inbox 投影：snapshot 是权威全量——两箱整体替换（重同步语义与行数据同源）。
        if let Some(values) = value.get("projections").and_then(|p| p.get("values")).and_then(Value::as_object) {
            for (k, v) in values {
                self.apply_projection_value(k, v);
            }
        }
        let Some(records) = value.get("records").and_then(Value::as_array) else {
            let keys = value
                .as_object()
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(","))
                .unwrap_or_default();
            eprintln!("[dsh-shell] snapshot without records, keys: {keys}");
            self.push(RowKind::Log, format!("snapshot（无 records, keys: {keys}）"));
            return;
        };
        eprintln!("[dsh-shell] snapshot: {} records", records.len());
        // 分页锚点：首条记录的 seq 即本页窗口下界；cursor 是固定不变的日志切点
        //（实证：snapshot.cursor = 末条记录 seq，session/page 的 throughSeq 实参）。
        self.oldest_seq = records
            .first()
            .and_then(|r| r.get("event"))
            .and_then(|e| e.get("seq"))
            .and_then(Value::as_u64);
        self.cut = value.get("cursor").and_then(Value::as_u64);
        self.has_more = value.get("hasMore").and_then(Value::as_bool) == Some(true);
        for r in records {
            self.fold_record(r);
        }
        // tail records 里的 turn/end·step/end 不得把整日志权威 sessionStats 累加偏大：重涂一次投影值。
        // 权限芯片同样以投影 currentValue 为准。页内旧的 permission/preset 不能盖过它。
        if let Some(values) = value.get("projections").and_then(|p| p.get("values")) {
            if let Some(ss) = values.get("sessionStats") {
                self.apply_projection_value("sessionStats", ss);
            }
            if let Some(perms) = values.get("permissions") {
                self.apply_projection_value("permissions", perms);
            }
        }
        // 重连实时流基线恢复：assistantStream.activeAttempt 携带进行中 attempt 的紧凑前缀。
        if let Some(opening) = value
            .get("assistantStream")
            .and_then(|s| s.get("activeAttempt"))
            .filter(|a| a.is_object())
        {
            self.clear_live_stream();
            self.live_attempt_id = opening
                .get("attemptId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let turn = opening
                .get("turn")
                .and_then(Value::as_u64)
                .or(self.active_turn)
                .unwrap_or(0);
            let step = opening.get("step").and_then(Value::as_u64).unwrap_or(0);
            self.live_turn = turn;
            self.live_step = step;
            let next_limit = opening.get("nextIndex").and_then(Value::as_u64).map(|n| n as usize);
            let mut emitted = 0usize;
            if let Some(records) = opening.get("stream").and_then(Value::as_array) {
                for rec in records {
                    if next_limit.is_some_and(|lim| emitted >= lim) {
                        break;
                    }
                    let rty = rec.get("type").and_then(Value::as_str).unwrap_or("");
                    if rty == "chunk" {
                        let t = rec.get("time").and_then(Value::as_u64).unwrap_or(0);
                        self.apply_live_chunk(turn, step, t, &rec["chunk"]);
                        emitted += 1;
                    } else if matches!(rty, "text-chunks" | "reasoning-chunks" | "tool-call-chunks") {
                        let members = if rty == "tool-call-chunks" {
                            rec.get("args").and_then(Value::as_array)
                        } else {
                            rec.get("texts").and_then(Value::as_array)
                        };
                        let dt = rec.get("dt").and_then(Value::as_array);
                        let mut t = rec.get("time0").and_then(Value::as_u64).unwrap_or(0);
                        let bidx = rec.get("index").and_then(Value::as_u64);
                        if let Some(arr) = members {
                            for (i, val) in arr.iter().enumerate() {
                                if next_limit.is_some_and(|lim| emitted >= lim) {
                                    break;
                                }
                                if i > 0 {
                                    t += dt
                                        .and_then(|d| d.get(i - 1))
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0);
                                }
                                let s_frag = val.as_str().unwrap_or("");
                                let syn = match rty {
                                    "text-chunks" => serde_json::json!({
                                        "type": "text-delta",
                                        "index": bidx,
                                        "text": s_frag,
                                    }),
                                    "reasoning-chunks" => serde_json::json!({
                                        "type": "reasoning-delta",
                                        "index": bidx,
                                        "text": s_frag,
                                    }),
                                    _ => {
                                        let mut obj = serde_json::json!({
                                            "type": "tool-call-delta",
                                            "index": bidx,
                                            "id": rec.get("id").and_then(Value::as_str).unwrap_or(""),
                                            "argumentsDelta": s_frag,
                                        });
                                        if let Some(nm) = rec.get("name").and_then(Value::as_str) {
                                            obj["name"] = Value::String(nm.to_string());
                                        }
                                        obj
                                    }
                                };
                                self.apply_live_chunk(turn, step, t, &syn);
                                emitted += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    /// session/page 返回的更早一页：折叠后**前插**到现有行之前。
    /// host paginate 语义（2026-11-29 探针实证，host v0.1.0-rc.7）：
    /// - throughSeq 固定 = follow opening 的 cursor（>日志当前 cursor 会被 bad-request 拒绝；
    ///   -1 = 空切点，返回 0 条）。
    /// - beforeSeq **排他**：页 = seq < min(beforeSeq, throughSeq+1)，按 append-origin
    ///   user/assistant message 数（maxMessages）反向切，升序连续无空洞。
    /// - 省略 beforeSeq = 从切点向后（最新页）；hasMore = 页下界 > 0。
    /// - 翻页：beforeSeq = 已加载最老 seq，返回 [x, 最老seq) 与窗口严格相接无重叠。
    pub fn prepend_page(&mut self, records: &[Value], has_more: bool) {
        if records.is_empty() {
            self.has_more = has_more;
            return;
        }
        // 子时间线隔离折叠：log_once 键预播种，避免与主时间线重复记事。
        let mut sub = Timeline::default();
        sub.seen_once = self.seen_once.clone();
        for r in records {
            sub.fold_record(r);
        }
        // 子行全部重发主时间线的 id（保持全局唯一稳定），并重映射行引用表。
        let mut row_id_map = std::collections::BTreeMap::new();
        for row in &mut sub.rows {
            let old_id = row.id;
            let new_id = self.alloc_id();
            row_id_map.insert(old_id, new_id);
            row.id = new_id;
        }
        let n = sub.rows.len();
        // 状态归并：工具结果/调用去重表、PTC 子调用、计时、todo 快照、workflow 行、轨迹。
        self.seen_tool_calls.extend(sub.seen_tool_calls.iter().cloned());
        self.seen_once.extend(sub.seen_once.iter().cloned());
        for (k, v) in sub.tool_results {
            self.tool_results.entry(k).or_insert(v);
        }
        for (k, v) in sub.tool_result_extras {
            self.tool_result_extras.entry(k).or_insert(v);
        }
        for (k, old_rid) in sub.tool_rows {
            if let Some(&new_rid) = row_id_map.get(&old_rid) {
                self.tool_rows.entry(k).or_insert(new_rid);
            }
        }
        for (k, v) in sub.decided_outcomes {
            self.decided_outcomes.entry(k).or_insert(v);
        }
        for (k, mut v) in sub.ptc_subcalls {
            match self.ptc_subcalls.entry(k) {
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(v);
                }
                std::collections::btree_map::Entry::Occupied(mut e) => {
                    v.append(e.get_mut());
                    *e.get_mut() = v;
                }
            }
        }
        for (k, v) in sub.tool_timings {
            self.tool_timings
                .entry(k)
                .and_modify(|cur| {
                    if cur.0 == 0 {
                        cur.0 = v.0;
                    }
                    if cur.1 == 0 {
                        cur.1 = v.1;
                    }
                    if cur.2.is_none() {
                        cur.2 = v.2.clone();
                    }
                })
                .or_insert(v);
        }
        for (k, v) in sub.todo_prev_snapshots {
            self.todo_prev_snapshots.entry(k).or_insert(v);
        }
        for (path, desc) in sub.deliverables.into_iter().rev() {
            if !self.deliverables.iter().any(|(p, _)| *p == path) {
                self.deliverables.insert(0, (path, desc));
            }
        }
        for (turn, old_list) in sub.turn_deliverables {
            let slot = self.turn_deliverables.entry(turn).or_default();
            for (path, desc) in old_list.into_iter().rev() {
                if !slot.iter().any(|(p, _)| *p == path) {
                    slot.insert(0, (path, desc));
                }
            }
        }
        if !sub.turn_outline.is_empty() {
            let mut merged = sub.turn_outline;
            for item in self.turn_outline.drain(..) {
                if !merged.iter().any(|m| m.seq == item.seq) {
                    merged.push(item);
                }
            }
            self.turn_outline = merged;
        }
        for (k, old_rid) in sub.workflow_rows {
            if let Some(&new_rid) = row_id_map.get(&old_rid) {
                self.workflow_rows.entry(k).or_insert(new_rid);
            }
        }
        for (k, v) in sub.step_start_times {
            self.step_start_times.entry(k).or_insert(v);
        }
        // 轨迹条目重发 id 并前插，请求序号顺移。
        let mut traj_id_map = std::collections::BTreeMap::new();
        for entry in &mut sub.trajectory {
            let old_id = entry.id;
            let new_id = self.alloc_id();
            traj_id_map.insert(old_id, new_id);
            entry.id = new_id;
        }
        for (k, old_tid) in sub.traj_step_ids {
            if let Some(&new_tid) = traj_id_map.get(&old_tid) {
                self.traj_step_ids.entry(k).or_insert(new_tid);
            }
        }
        for (k, old_tid) in sub.traj_tool_ids {
            if let Some(&new_tid) = traj_id_map.get(&old_tid) {
                self.traj_tool_ids.entry(k).or_insert(new_tid);
            }
        }
        if sub.request_counter > 0 {
            for entry in &mut self.trajectory {
                if let Some(ref mut num) = entry.request_num {
                    *num += sub.request_counter;
                }
            }
            self.request_counter += sub.request_counter;
        }
        let mut traj = sub.trajectory;
        traj.append(&mut self.trajectory);
        self.trajectory = traj;

        // 前插行，open_step 行区间整体上移 n。
        let mut rows = sub.rows;
        rows.append(&mut self.rows);
        self.rows = rows;
        if let Some((t, s, start, end)) = self.open_step {
            self.open_step = Some((t, s, start + n, end + n));
        }
        self.oldest_seq = records
            .first()
            .and_then(|r| r.get("event"))
            .and_then(|e| e.get("seq"))
            .and_then(Value::as_u64)
            .or(self.oldest_seq);
        self.has_more = has_more;
    }

    fn fold_event(&mut self, ety: &str, data: &Value, seq: u64, time: u64) {
        match ety {
            "user/message" => {
                if let Some(op) = data.get("surfaceOp").and_then(Value::as_str)
                    && op != "append"
                {
                    return;
                }
                self.close_step();
                self.working = None;
                let kind = data
                    .get("source")
                    .and_then(|s| s.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("user");
                let content_val = data
                    .get("content")
                    .or_else(|| data.get("message").and_then(|m| m.get("content")));
                let text = blocks_text(content_val, "text");
                let mut attachments: Vec<UserAttachment> = Vec::new();
                if let Some(Value::Array(blocks)) = content_val {
                    for b in blocks {
                        let bty = b.get("type").and_then(Value::as_str).unwrap_or("");
                        match bty {
                            "image" => attachments.push(parse_attachment_block(b, "image")),
                            "file" | "attachment" | "document" => attachments.push(parse_attachment_block(b, "file")),
                            _ => {}
                        }
                    }
                }
                let raw_text = text.clone();
                let text = if text.is_empty() && attachments.is_empty() {
                    compact(data, 200)
                } else {
                    text
                };
                if kind == "goal" {
                    if let Some(round) = data
                        .get("source")
                        .and_then(|s| s.get("round"))
                        .and_then(Value::as_u64)
                        && let Some(g) = self.goal.as_mut()
                    {
                        g.rounds_started = round;
                    }
                }
                let turn = self
                    .active_turn
                    .or_else(|| data.get("turn").and_then(Value::as_u64));
                let is_user_bubble = matches!(kind, "user" | "user-question-reply");
                let is_trigger = matches!(
                    kind,
                    "goal"
                        | "schedule"
                        | "webhook"
                        | "github"
                        | "agent-message"
                        | "team-message"
                        | "subagent-settled"
                        | "tool-jobs"
                        | "cordis-host-runner"
                        | "subagent"
                        | "job"
                        | "plugin"
                        | "team"
                );
                if is_user_bubble || is_trigger {
                    let row_kind = if is_user_bubble { RowKind::User } else { RowKind::Trigger };
                    self.push(row_kind, text.clone());
                    if let Some(last) = self.rows.last_mut() {
                        last.time = if time > 0 { Some(time) } else { None };
                        last.seq = if seq > 0 { Some(seq) } else { None };
                        last.turn = turn;
                        last.source_kind = kind.to_string();
                        last.attachments = attachments;
                    }
                    let traj_id = self.alloc_id();
                    let label = if kind == "user-question-reply" {
                        "Question Reply".to_string()
                    } else if is_trigger {
                        format!("Trigger ({kind})")
                    } else {
                        "User".to_string()
                    };
                    self.trajectory.push(TrajectoryEntry {
                        id: traj_id,
                        seq,
                        turn,
                        request_num: None,
                        kind: if is_user_bubble { TrajKind::User } else { TrajKind::Context },
                        start_ms: time,
                        ttft_ms: None,
                        end_ms: time,
                        is_error: false,
                        label,
                        preview: compact(&Value::String(text), 120),
                        inline_result: String::new(),
                        raw_json: cap_full(&serde_json::to_string_pretty(data).unwrap_or_default()),
                        args_json: String::new(),
                        result_text: String::new(),
                        call_id: None,
                        parent_call_id: None,
                        model: String::new(),
                        provider: String::new(),
                        input_tokens: 0,
                        output_tokens: 0,
                        cache_read: 0,
                        cache_write: 0,
                        reasoning_text: String::new(),
                        messages_json: String::new(),
                        tools_json: String::new(),
                    });
                } else {
                    let traj_id = self.alloc_id();
                    self.trajectory.push(TrajectoryEntry {
                        id: traj_id,
                        seq,
                        turn,
                        request_num: None,
                        kind: TrajKind::Context,
                        start_ms: time,
                        ttft_ms: None,
                        end_ms: time,
                        is_error: false,
                        label: kind.to_string(),
                        preview: compact(&Value::String(raw_text.clone()), 120),
                        inline_result: String::new(),
                        raw_json: cap_full(&if raw_text.is_empty() {
                            serde_json::to_string_pretty(data).unwrap_or_default()
                        } else {
                            raw_text
                        }),
                        args_json: String::new(),
                        result_text: String::new(),
                        call_id: None,
                        parent_call_id: None,
                        model: String::new(),
                        provider: String::new(),
                        input_tokens: 0,
                        output_tokens: 0,
                        cache_read: 0,
                        cache_write: 0,
                        reasoning_text: String::new(),
                        messages_json: String::new(),
                        tools_json: String::new(),
                    });
                }
            }
            "system/message" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let text = blocks_text(msg.get("content").or_else(|| data.get("content")), "text");
                let traj_id = self.alloc_id();
                self.trajectory.push(TrajectoryEntry {
                    id: traj_id,
                    seq,
                    turn: self.active_turn,
                    request_num: None,
                    kind: TrajKind::System,
                    start_ms: time,
                    ttft_ms: None,
                    end_ms: time,
                    is_error: false,
                    label: "System Prompt".to_string(),
                    preview: compact(&Value::String(text.clone()), 120),
                    inline_result: String::new(),
                    raw_json: cap_full(&if text.is_empty() {
                        serde_json::to_string_pretty(data).unwrap_or_default()
                    } else {
                        text
                    }),
                    args_json: String::new(),
                    result_text: String::new(),
                    call_id: None,
                    parent_call_id: None,
                    model: String::new(),
                    provider: String::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read: 0,
                    cache_write: 0,
                    reasoning_text: String::new(),
                    messages_json: String::new(),
                    tools_json: String::new(),
                });
            }
            "request/header" => {
                self.request_counter += 1;
                let num = self.request_counter;
                let hdr = data.get("header");
                let cfg = hdr.and_then(|h| h.get("config"));
                let model = cfg
                    .and_then(|c| c.get("model"))
                    .or_else(|| data.get("model"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let provider = cfg
                    .and_then(|c| c.get("provider"))
                    .or_else(|| data.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let messages_json = data
                    .get("messages")
                    .or_else(|| hdr.and_then(|h| h.get("messages")))
                    .filter(|v| !v.is_null())
                    .map(|v| cap_full(&serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())))
                    .unwrap_or_default();
                let tools_json = hdr
                    .and_then(|h| h.get("tools"))
                    .or_else(|| data.get("tools"))
                    .filter(|v| !v.is_null())
                    .map(|v| cap_full(&serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())))
                    .unwrap_or_default();
                if self.model_spec.is_none() && !model.is_empty() {
                    self.model_spec = Some(if !provider.is_empty() {
                        format!("{provider}/{model}")
                    } else {
                        model.clone()
                    });
                }
                if self.model_effort.is_none()
                    && let Some(eff) = cfg
                        .and_then(|c| c.get("reasoningEffort"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                {
                    self.model_effort = Some(eff.to_string());
                }
                let traj_id = self.alloc_id();
                self.trajectory.push(TrajectoryEntry {
                    id: traj_id,
                    seq,
                    turn: self.active_turn,
                    request_num: Some(num),
                    kind: TrajKind::Request,
                    start_ms: time,
                    ttft_ms: None,
                    end_ms: time,
                    is_error: false,
                    label: format!("Request #{num}"),
                    preview: if !provider.is_empty() && !model.is_empty() {
                        format!("{provider}/{model}")
                    } else {
                        model.clone()
                    },
                    inline_result: String::new(),
                    raw_json: cap_full(&serde_json::to_string_pretty(data).unwrap_or_default()),
                    args_json: String::new(),
                    result_text: String::new(),
                    call_id: None,
                    parent_call_id: None,
                    model,
                    provider,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read: 0,
                    cache_write: 0,
                    reasoning_text: String::new(),
                    messages_json,
                    tools_json,
                });
            }
            "assistant/message" => self.fold_assistant(data, seq, time),
            "assistant/live-chunk" => {
                let (wt, ws) = match self.working {
                    Some(Working::Generating { turn, step })
                    | Some(Working::Tool { turn, step, .. }) => (turn, step),
                    None => (self.active_turn.unwrap_or(0), 0),
                };
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(wt);
                let step = data.get("step").and_then(Value::as_u64).unwrap_or(ws);
                if let Some(chunk) = data.get("chunk") {
                    self.apply_live_chunk(turn, step, time, chunk);
                } else if let Some(t) = data.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let syn = serde_json::json!({ "type": "text-delta", "text": t });
                    self.apply_live_chunk(turn, step, time, &syn);
                } else if time > 0 && step > 0 {
                    self.step_first_chunk_times.entry((turn, step)).or_insert(time);
                }
            }
            "tool/call" => {
                self.close_step();
                let call_id = data.get("callId").and_then(Value::as_str).unwrap_or("");
                let name = data.get("name").and_then(Value::as_str).unwrap_or("?");
                let turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn);
                let step = data.get("step").and_then(Value::as_u64);
                self.working = Some(Working::Tool {
                    turn: turn.unwrap_or(0),
                    step: step.unwrap_or(0),
                    name: name.to_string(),
                });
                if time > 0 && !call_id.is_empty() {
                    let entry = self.tool_timings.entry(call_id.to_string()).or_insert((time, 0, None));
                    if entry.0 == 0 {
                        entry.0 = time;
                    }
                }
                if !call_id.is_empty() && self.seen_tool_calls.contains(call_id) {
                    if time > 0 {
                        if let Some(row_id) = self.tool_rows.get(call_id).copied()
                            && let Some(row) = self.rows.iter_mut().find(|r| r.id == row_id)
                            && let Some(ti) = row.tool.as_mut()
                            && ti.start_ms == 0
                        {
                            ti.start_ms = time;
                            if ti.stage == ToolStage::Preparing {
                                ti.stage = ToolStage::Running;
                            }
                        }
                        if let Some(&tid) = self.traj_tool_ids.get(call_id)
                            && let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid)
                            && te.start_ms == 0
                        {
                            te.start_ms = time;
                        }
                    }
                    return;
                }
                let args = data.get("arguments").and_then(Value::as_str).unwrap_or("");
                self.push_tool_row(call_id, name, args, turn, step, seq, time);
            }
            "tool/result" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let is_error_raw = msg.get("isError").and_then(Value::as_bool) == Some(true)
                    || data.get("error").is_some_and(|e| !e.is_null());
                let text = blocks_text(msg.get("content"), "text");
                let mut result_images: Vec<UserAttachment> = Vec::new();
                if let Some(Value::Array(blocks)) = msg.get("content") {
                    for b in blocks {
                        if b.get("type").and_then(Value::as_str) == Some("image") {
                            result_images.push(parse_attachment_block(b, "image"));
                        }
                    }
                }
                let result_meta = data.get("meta").filter(|m| !m.is_null()).cloned();
                let brief = compact(&Value::String(text.clone()), 160);
                let error_code = data
                    .get("error")
                    .and_then(|e| e.get("code").or_else(|| e.get("name")))
                    .or_else(|| msg.get("errorCode"))
                    .or_else(|| msg.get("error").and_then(|e| e.get("code").or_else(|| e.get("name"))))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let call_id = msg
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .or_else(|| msg.get("source").and_then(|s| s.get("callId")).and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();
                let existing_tool_name = if !call_id.is_empty() {
                    self.tool_rows
                        .get(&call_id)
                        .and_then(|rid| self.rows.iter().find(|r| r.id == *rid))
                        .and_then(|r| r.tool.as_ref().map(|t| t.name.clone()))
                        .or_else(|| {
                            self.traj_tool_ids
                                .get(&call_id)
                                .and_then(|tid| self.trajectory.iter().find(|t| t.id == *tid))
                                .map(|t| t.label.clone())
                        })
                        .unwrap_or_default()
                } else {
                    msg.get("toolName")
                        .or_else(|| data.get("toolName"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                let is_error = is_error_raw || shell_result_failed(&existing_tool_name, &text);
                let is_denied = matches!(
                    error_code.as_deref(),
                    Some(
                        "AUTO_REVIEW_DENIED"
                            | "approval-rejected"
                            | "permission-denied"
                            | "ASK_CANCELLED"
                            | "ASK_ABORTED"
                    )
                ) || text.contains("User rejected");
                let new_stage = if is_denied {
                    ToolStage::Denied
                } else if is_error {
                    ToolStage::Error
                } else {
                    ToolStage::Done
                };
                if !call_id.is_empty() {
                    let full = cap_full(&text);
                    self.tool_results.insert(call_id.clone(), (brief.clone(), is_error, full.clone()));
                    if result_meta.is_some() || !result_images.is_empty() {
                        self.tool_result_extras
                            .insert(call_id.clone(), (result_meta.clone(), result_images.clone()));
                    }
                    let entry = self.tool_timings.entry(call_id.clone()).or_insert((0, time, error_code.clone()));
                    if time > 0 {
                        entry.1 = time;
                    }
                    if error_code.is_some() {
                        entry.2 = error_code.clone();
                    }
                    if let Some(&tid) = self.traj_tool_ids.get(&call_id)
                        && let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid)
                    {
                        if time > 0 {
                            te.end_ms = time;
                        }
                        te.is_error = is_error;
                        te.inline_result = brief.clone();
                        te.result_text = full.clone();
                    }
                    if let Some(row_id) = self.tool_rows.get(&call_id).copied() {
                        if let Some(row) = self.rows.iter_mut().find(|r| r.id == row_id) {
                            row.text = Self::tool_row_text(&row.text, &brief, is_error);
                            row.kind = if is_error { RowKind::Error } else { RowKind::Tool };
                            if let Some(ti) = row.tool.as_mut() {
                                ti.result_full = Some((full, is_error));
                                if result_meta.is_some() {
                                    ti.result_meta = result_meta;
                                }
                                if !result_images.is_empty() {
                                    ti.result_images = result_images;
                                }
                                if ti.stage != ToolStage::Denied {
                                    ti.stage = new_stage;
                                }
                                if time > 0 {
                                    ti.end_ms = time;
                                }
                                if error_code.is_some() {
                                    ti.error_code = error_code;
                                }
                            }
                        }
                        return;
                    }
                }
                if is_error {
                    let msg_txt = if brief.is_empty() {
                        error_code.as_deref().unwrap_or("error").to_string()
                    } else {
                        brief.clone()
                    };
                    self.push(RowKind::Error, format!("工具错误: {msg_txt}"));
                } else if !brief.is_empty() {
                    self.push(RowKind::Tool, format!("← {brief}"));
                } else {
                    return;
                }
                if let Some(last) = self.rows.last_mut() {
                    last.turn = self.active_turn;
                    last.seq = if seq > 0 { Some(seq) } else { None };
                    last.time = if time > 0 { Some(time) } else { None };
                }
            }
            "tool/ptc-dispatch-start" | "tool/ptc-dispatch" => {
                let is_end = ety == "tool/ptc-dispatch";
                let parent_id = data
                    .get("parentCallId")
                    .or_else(|| data.get("parent_call_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let sub_id = data
                    .get("subCallId")
                    .or_else(|| data.get("callId"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("subtool")
                    .to_string();
                let args = data
                    .get("arguments")
                    .map(|a| if a.is_string() { a.as_str().unwrap_or("").to_string() } else { a.to_string() })
                    .unwrap_or_default();
                let is_error = is_end
                    && (data.get("isError").and_then(Value::as_bool) == Some(true)
                        || data.get("error").is_some());
                let res_text = if is_end {
                    let s = data
                        .get("content")
                        .map(|c| {
                            if c.is_string() {
                                c.as_str().unwrap_or("").to_string()
                            } else {
                                blocks_text(Some(c), "text")
                            }
                        })
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            data.get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_default();
                    Some(cap_full(&s))
                } else {
                    None
                };
                if !parent_id.is_empty() {
                    let subs = self.ptc_subcalls.entry(parent_id.clone()).or_default();
                    if let Some(existing) = subs.iter_mut().find(|s| !sub_id.is_empty() && s.call_id == sub_id) {
                        if is_end {
                            existing.stage = if is_error { ToolStage::Error } else { ToolStage::Done };
                            existing.result_full = res_text.clone().map(|t| (t, is_error));
                            if time > 0 {
                                existing.end_ms = time;
                            }
                        }
                    } else {
                        subs.push(ToolRowInfo {
                            call_id: sub_id.clone(),
                            name: name.clone(),
                            args_full: cap_full(&args),
                            result_full: res_text.clone().map(|t| (t, is_error)),
                            stage: if is_end {
                                if is_error { ToolStage::Error } else { ToolStage::Done }
                            } else {
                                ToolStage::Running
                            },
                            result_meta: None,
                            result_images: Vec::new(),
                            sub_calls: Vec::new(),
                            start_ms: time,
                            end_ms: if is_end { time } else { 0 },
                            prev_todos: None,
                            error_code: None,
                        });
                    }
                    let updated_subs = subs.clone();
                    if let Some(row_id) = self.tool_rows.get(&parent_id).copied()
                        && let Some(row) = self.rows.iter_mut().find(|r| r.id == row_id)
                        && let Some(ti) = row.tool.as_mut()
                    {
                        ti.sub_calls = updated_subs;
                    }
                }
                if !sub_id.is_empty() {
                    if let Some(&tid) = self.traj_tool_ids.get(&sub_id) {
                        if let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid) {
                            if time > 0 {
                                te.end_ms = time;
                            }
                            te.is_error = is_error;
                            if let Some(rt) = res_text {
                                te.inline_result = compact(&Value::String(rt.clone()), 120);
                                te.result_text = rt;
                            }
                        }
                    } else {
                        let tid = self.alloc_id();
                        let res_full = res_text.unwrap_or_default();
                        self.trajectory.push(TrajectoryEntry {
                            id: tid,
                            seq,
                            turn: self.active_turn,
                            request_num: None,
                            kind: TrajKind::Subtool,
                            start_ms: time,
                            ttft_ms: None,
                            end_ms: if is_end { time } else { 0 },
                            is_error,
                            label: name,
                            preview: args_brief(&args),
                            inline_result: compact(&Value::String(res_full.clone()), 120),
                            raw_json: cap_full(&serde_json::to_string_pretty(data).unwrap_or_default()),
                            args_json: cap_full(&args),
                            result_text: res_full,
                            call_id: Some(sub_id.clone()),
                            parent_call_id: if parent_id.is_empty() { None } else { Some(parent_id) },
                            model: String::new(),
                            provider: String::new(),
                            input_tokens: 0,
                            output_tokens: 0,
                            cache_read: 0,
                            cache_write: 0,
                            reasoning_text: String::new(),
                            messages_json: String::new(),
                            tools_json: String::new(),
                        });
                        self.traj_tool_ids.insert(sub_id, tid);
                    }
                }
            }
            "tool-workflow/run-start" | "tool-workflow/agent-start" | "tool-workflow/agent-end" | "tool-workflow/run-end" => {
                let run_id = data.get("runId").and_then(Value::as_str).unwrap_or("").to_string();
                match ety {
                    "tool-workflow/run-start" => {
                        let name = data
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("工作流")
                            .to_string();
                        self.push(RowKind::WorkflowRun, format!("工作流 {name}"));
                        if let Some(last) = self.rows.last_mut() {
                            last.turn = self.active_turn;
                            last.seq = Some(seq);
                            last.time = if time > 0 { Some(time) } else { None };
                            last.workflow = Some(WorkflowRunInfo {
                                run_id: run_id.clone(),
                                name,
                                status: "running".to_string(),
                                members: Vec::new(),
                            });
                            if !run_id.is_empty() {
                                self.workflow_rows.insert(run_id, last.id);
                            }
                        }
                    }
                    "tool-workflow/agent-start" => {
                        let mseq = data.get("seq").and_then(Value::as_u64).unwrap_or(0);
                        let label = data
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("成员")
                            .to_string();
                        let phase = data.get("phase").and_then(Value::as_str).map(str::to_string);
                        let child_id = data
                            .get("childId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if let Some(&rid) = self.workflow_rows.get(&run_id)
                            && let Some(row) = self.rows.iter_mut().find(|r| r.id == rid)
                            && let Some(wf) = row.workflow.as_mut()
                        {
                            if let Some(m) = wf.members.iter_mut().find(|m| m.seq == mseq) {
                                m.label = label;
                                m.phase = phase;
                                if !child_id.is_empty() {
                                    m.child_id = child_id;
                                }
                                m.status = "running".to_string();
                            } else {
                                wf.members.push(WorkflowMember {
                                    seq: mseq,
                                    label,
                                    phase,
                                    child_id,
                                    status: "running".to_string(),
                                });
                            }
                        }
                    }
                    "tool-workflow/agent-end" => {
                        let mseq = data.get("seq").and_then(Value::as_u64).unwrap_or(0);
                        let outcome = data
                            .get("outcome")
                            .and_then(Value::as_str)
                            .unwrap_or("completed")
                            .to_string();
                        if let Some(&rid) = self.workflow_rows.get(&run_id)
                            && let Some(row) = self.rows.iter_mut().find(|r| r.id == rid)
                            && let Some(wf) = row.workflow.as_mut()
                            && let Some(m) = wf.members.iter_mut().find(|m| m.seq == mseq)
                        {
                            m.status = outcome;
                        }
                    }
                    "tool-workflow/run-end" => {
                        let stop = data
                            .get("stopReason")
                            .or_else(|| data.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("completed")
                            .to_string();
                        if let Some(&rid) = self.workflow_rows.get(&run_id)
                            && let Some(row) = self.rows.iter_mut().find(|r| r.id == rid)
                            && let Some(wf) = row.workflow.as_mut()
                        {
                            wf.status = stop;
                        }
                    }
                    _ => {}
                }
            }
            "llm/retry" | "model/retry" => {
                let attempt = data
                    .get("retry")
                    .or_else(|| data.get("attempt"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                let max_attempts = data.get("maxRetries").and_then(Value::as_u64);
                let delay_ms = data.get("delayMs").and_then(Value::as_u64).unwrap_or(0);
                let error = data
                    .get("failure")
                    .and_then(|f| f.get("message"))
                    .or_else(|| data.get("error").and_then(|e| e.get("message")))
                    .or_else(|| data.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("请求重试中")
                    .to_string();
                let state = data
                    .get("state")
                    .or_else(|| data.get("mode"))
                    .and_then(Value::as_str)
                    .unwrap_or("waiting")
                    .to_string();
                let turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn);
                let step = data.get("step").and_then(Value::as_u64);
                self.push(RowKind::Retry, format!("模型重试 #{attempt}: {error}"));
                if let Some(last) = self.rows.last_mut() {
                    last.turn = turn;
                    last.step = step;
                    last.seq = Some(seq);
                    last.time = if time > 0 { Some(time) } else { None };
                    last.retry = Some(RetryInfo {
                        attempt,
                        max_attempts,
                        delay_ms,
                        error,
                        state,
                    });
                }
            }
            "llm/retry-started" => {
                let attempt = data.get("retry").or_else(|| data.get("attempt")).and_then(Value::as_u64);
                let turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn);
                if let Some(row) = self.rows.iter_mut().rev().find(|r| {
                    r.kind == RowKind::Retry
                        && (turn.is_none() || r.turn == turn)
                        && (attempt.is_none() || r.retry.as_ref().is_some_and(|x| Some(x.attempt) == attempt))
                }) {
                    if let Some(info) = row.retry.as_mut() {
                        info.state = "started".to_string();
                    }
                }
            }
            "turn/start" => {
                self.close_step();
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                self.active_turn = Some(turn);
                if time > 0 {
                    self.turn_starts.insert(turn, time);
                    self.turn_start_ms = Some(time);
                }
            }
            "turn/end" => {
                self.close_step();
                self.clear_live_stream();
                self.working = None;
                self.turn_count += 1;
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                let dur = if time > 0 {
                    self.turn_starts.remove(&turn).and_then(|t0| {
                        let ms = time.saturating_sub(t0);
                        if ms == 0 { None } else { Some(ms) }
                    })
                } else {
                    None
                };
                if let Some(ms) = dur {
                    self.total_duration_ms += ms;
                }
                let mut turn_in = 0u64;
                let mut turn_out = 0u64;
                let mut turn_cr = 0u64;
                let mut turn_cw = 0u64;
                for ((t, _), (i, o, cr, cw)) in &self.usage_steps {
                    if *t == turn {
                        turn_in += *i;
                        turn_out += *o;
                        turn_cr += *cr;
                        turn_cw += *cw;
                    }
                }
                let turn_reas: u64 = self
                    .reasoning_steps
                    .iter()
                    .filter(|((t, _), _)| *t == turn)
                    .map(|(_, v)| *v)
                    .sum();
                let reason = data
                    .get("reason")
                    .and_then(|r| r.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                let err_obj = data.get("reason").and_then(|r| r.get("error"));
                let error_code = err_obj
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let error_message = err_obj
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let boundary_info = TurnBoundaryInfo {
                    turn,
                    duration_ms: dur.unwrap_or(0),
                    reason_kind: reason.to_string(),
                    error_code,
                    error_message: error_message.clone(),
                    input_tokens: turn_in,
                    output_tokens: turn_out,
                    cache_read: turn_cr,
                    cache_write: turn_cw,
                    reasoning_tokens: turn_reas,
                };
                if reason == "error" {
                    let msg = error_message.as_deref().unwrap_or("未知错误");
                    self.push(RowKind::Error, format!("turn {turn} 失败: {msg}"));
                    if let Some(row) = self.rows.last_mut() {
                        row.time = if time > 0 { Some(time) } else { None };
                        row.seq = if seq > 0 { Some(seq) } else { None };
                        row.turn = Some(turn);
                        row.turn_dur = dur;
                        row.boundary = Some(boundary_info);
                    }
                } else if reason == "aborted" {
                    for r in self.rows.iter_mut().rev() {
                        if matches!(r.kind, RowKind::Boundary | RowKind::User | RowKind::Trigger) {
                            break;
                        }
                        if r.kind == RowKind::Assistant && r.turn.is_none_or(|t| t == turn) {
                            r.stopped = true;
                            break;
                        }
                    }
                    self.push(RowKind::Boundary, format!("turn {turn} 已中止"));
                    if let Some(row) = self.rows.last_mut() {
                        row.time = if time > 0 { Some(time) } else { None };
                        row.seq = if seq > 0 { Some(seq) } else { None };
                        row.turn = Some(turn);
                        row.turn_dur = dur;
                        row.boundary = Some(boundary_info);
                    }
                } else {
                    if let Some(ms) = dur {
                        let secs = ms as f64 / 1000.0;
                        if turn_out > 0 && secs > 0.5 {
                            self.last_rate = Some(turn_out as f64 / secs);
                        }
                    }
                    let suffix = dur
                        .map(|ms| {
                            let secs = ms / 1000;
                            if secs >= 60 {
                                format!("，用时 {} 分 {} 秒", secs / 60, secs % 60)
                            } else {
                                format!("，用时 {} 秒", secs.max(1))
                            }
                        })
                        .unwrap_or_default();
                    let head = if reason == "completed" { "已完成" } else { "已结束" };
                    self.push(RowKind::Boundary, format!("{head}{suffix}"));
                    if let Some(row) = self.rows.last_mut() {
                        row.time = if time > 0 { Some(time) } else { None };
                        row.seq = if seq > 0 { Some(seq) } else { None };
                        row.turn = Some(turn);
                        row.turn_dur = dur;
                        row.boundary = Some(boundary_info);
                    }
                }
                for r in self.rows.iter_mut().rev() {
                    if r.turn.is_some_and(|t| t < turn) {
                        break;
                    }
                    if r.turn.is_none_or(|t| t == turn) {
                        r.streaming = false;
                        if let Some(ti) = r.tool.as_mut()
                            && matches!(ti.stage, ToolStage::Preparing | ToolStage::Running)
                        {
                            ti.stage = if matches!(reason, "aborted" | "error") {
                                ToolStage::Error
                            } else {
                                ToolStage::Done
                            };
                        }
                    }
                }
                self.active_turn = None;
                self.turn_start_ms = None;
                self.compaction_active = None;
            }
            "approval/asked" => {
                self.close_step();
                let id = data.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let tool_name = data.get("toolName").and_then(Value::as_str).unwrap_or("?").to_string();
                let call_id = data.get("callId").and_then(Value::as_str).map(str::to_string);
                let reason = data.get("reason").and_then(Value::as_str).unwrap_or("").to_string();
                let outcome = self.decided_outcomes.remove(&id);
                let row_id = self.alloc_id();
                let info = ApprovalInfo { approval_id: id, tool_name, call_id, reason, outcome };
                let mut row = Row::new(RowKind::Approval, String::new());
                row.id = row_id;
                row.approval = Some(Box::new(info));
                row.turn = self.active_turn;
                row.seq = if seq > 0 { Some(seq) } else { None };
                row.time = if time > 0 { Some(time) } else { None };
                self.rows.push(row);
            }
            "approval/decided" => {
                self.close_step();
                let id = data.get("id").and_then(Value::as_str).unwrap_or("");
                let outcome = data.get("outcome").and_then(Value::as_str).unwrap_or("?").to_string();
                let mut decided_call_id: Option<String> = None;
                let mut resolved = false;
                for row in &mut self.rows {
                    if row.kind == RowKind::Approval
                        && let Some(info) = row.approval.as_mut()
                        && info.approval_id == id
                    {
                        info.outcome = Some(outcome.clone());
                        decided_call_id = info.call_id.clone();
                        resolved = true;
                        break;
                    }
                }
                if !resolved {
                    self.decided_outcomes.insert(id.to_string(), outcome.clone());
                }
                if matches!(outcome.as_str(), "rejected" | "cancelled")
                    && let Some(cid) = decided_call_id
                    && let Some(row_id) = self.tool_rows.get(&cid).copied()
                    && let Some(trow) = self.rows.iter_mut().find(|r| r.id == row_id)
                    && let Some(ti) = trow.tool.as_mut()
                {
                    ti.stage = ToolStage::Denied;
                }
            }
            "assistant/attempt" => {
                if let Some(Value::Array(chunks)) = data.get("stream") {
                    for c in chunks {
                        let chunk = c.get("chunk").cloned().unwrap_or(Value::Null);
                        let ctype = chunk.get("type").and_then(Value::as_str).unwrap_or("?");
                        match ctype {
                            "finish" => {
                                if let Some(failure) = chunk
                                    .get("reason")
                                    .and_then(|r| r.get("failure"))
                                {
                                    let msg = failure
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("?");
                                    self.push(RowKind::Error, format!("LLM 请求失败: {msg}"));
                                    if let Some(last) = self.rows.last_mut() {
                                        last.turn = self.active_turn;
                                        last.time = if time > 0 { Some(time) } else { None };
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "step/start" => {
                let turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn).unwrap_or(0);
                let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
                self.working = Some(Working::Generating { turn, step });
                if time > 0 {
                    self.step_start_times.insert((turn, step), time);
                }
            }
            "step/end" => {
                self.working = None;
                self.step_count += 1;
                let turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn).unwrap_or(0);
                let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
                if time > 0
                    && let Some(&tid) = self.traj_step_ids.get(&(turn, step))
                    && let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid)
                {
                    te.end_ms = time;
                }
            }
            "session/title" => {
                if let Some(t) = data.get("title").and_then(Value::as_str).or_else(|| data.as_str()) {
                    self.title = t.to_string();
                }
            }
            "session/title-llm-request" => {}
            "request/context" => {
                if let Some(cw) = data.get("contextWindow").and_then(Value::as_u64) {
                    self.context_window = cw;
                }
            }
            "workspace/changes" => {
                let c_turn = data.get("turn").and_then(Value::as_u64).or(self.active_turn).unwrap_or(0);
                let explicit_count = data
                    .get("files")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .or_else(|| data.get("total").and_then(Value::as_u64).map(|n| n as usize));
                if explicit_count != Some(0) && (c_turn > 0 || seq > 0) {
                    let label = match explicit_count {
                        Some(n) => format!("文件变更（{n} 个文件）"),
                        None => "文件变更".to_string(),
                    };
                    if c_turn > 0
                        && let Some(existing) = self
                            .rows
                            .iter_mut()
                            .rev()
                            .find(|r| r.kind == RowKind::ChangedFiles && r.turn == Some(c_turn))
                    {
                        existing.text = label;
                        existing.seq = Some(seq);
                        existing.time = if time > 0 { Some(time) } else { None };
                        existing.changed_files = Some(ChangedFilesRef { turn: c_turn, seq });
                    } else {
                        self.push(RowKind::ChangedFiles, label);
                        if let Some(last) = self.rows.last_mut() {
                            last.turn = Some(c_turn);
                            last.seq = Some(seq);
                            last.time = if time > 0 { Some(time) } else { None };
                            last.changed_files = Some(ChangedFilesRef { turn: c_turn, seq });
                        }
                    }
                }
            }
            "session-log-deepseek/delivery-accepted" | "session/end-seed" | "snapshot" => {}
            "permission/preset" => {
                let v = data.get("preset").and_then(Value::as_str).unwrap_or("");
                if self.last_permission_preset.as_deref() != Some(v) && self.last_permission_preset.is_some() {
                    self.push(RowKind::Log, format!("权限预设已切换: {v}"));
                }
                self.last_permission_preset = if v.is_empty() { None } else { Some(v.to_string()) };
            }
            "approval/policy" => {
                let v = data.get("policy").and_then(Value::as_str).unwrap_or("");
                if self.last_approval_policy.as_deref() != Some(v) && self.last_approval_policy.is_some() {
                    self.push(RowKind::Log, format!("审批策略已切换: {v}"));
                }
                self.last_approval_policy = if v.is_empty() { None } else { Some(v.to_string()) };
            }
            "sandbox/mode" => {}
            "agent-preset/selected" => {
                let v = data.get("agentPreset").and_then(Value::as_str).unwrap_or("");
                if !v.is_empty() {
                    if self.agent_preset.as_deref() != Some(v) && self.agent_preset.is_some() {
                        self.push(RowKind::Log, format!("agent 预设已切换: {v}"));
                    }
                    self.agent_preset = Some(v.to_string());
                }
            }
            "compaction/start" => {
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("compacting")
                    .to_string();
                self.compaction_active = Some(id);
            }
            "compaction/end" => {
                self.compaction_active = None;
            }
            "deliverables/presented" => {
                let turn_num = data
                    .get("turn")
                    .and_then(Value::as_u64)
                    .or(self.active_turn)
                    .unwrap_or(0);
                if let Some(files) = data.get("files").and_then(Value::as_array) {
                    for f in files {
                        let path = f.get("path").and_then(Value::as_str).unwrap_or("").trim().to_string();
                        if path.is_empty() {
                            continue;
                        }
                        let desc = f.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                        match self.deliverables.iter_mut().find(|(p, _)| *p == path) {
                            Some(entry) => entry.1 = desc.clone(),
                            None => self.deliverables.push((path.clone(), desc.clone())),
                        }
                        if turn_num > 0 {
                            let td = self.turn_deliverables.entry(turn_num).or_default();
                            match td.iter_mut().find(|(p, _)| *p == path) {
                                Some(entry) => entry.1 = desc,
                                None => td.push((path, desc)),
                            }
                        }
                    }
                }
            }
            "compaction/summary" => {
                self.compaction_active = None;
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let tokens = data.get("shadowedTokenCount").and_then(Value::as_u64).unwrap_or(0);
                let items = data
                    .get("shadowedSeqs")
                    .and_then(Value::as_array)
                    .map(|a| a.len() as u64)
                    .or_else(|| data.get("shadowedItemCount").and_then(Value::as_u64))
                    .or_else(|| data.get("count").and_then(Value::as_u64))
                    .unwrap_or(0);
                let summary_text = blocks_text(data.get("summary"), "text");
                let first_line = summary_text.lines().next().unwrap_or("");
                let brief = compact(&Value::String(first_line.to_string()), 100);
                let display = if brief.is_empty() {
                    format!("上下文压缩：{tokens} tokens 已折叠为摘要")
                } else {
                    format!("上下文压缩：{tokens} tokens 折叠——{brief}")
                };
                self.push(RowKind::Compaction, display);
                if let Some(last) = self.rows.last_mut() {
                    last.turn = self.active_turn;
                    last.seq = Some(seq);
                    last.time = if time > 0 { Some(time) } else { None };
                    last.compaction = Some(CompactionInfo {
                        id,
                        active: false,
                        shadowed_items: items,
                        shadowed_tokens: tokens,
                        summary: cap_full(&summary_text),
                    });
                }
                let tid = self.alloc_id();
                self.trajectory.push(TrajectoryEntry {
                    id: tid,
                    seq,
                    turn: self.active_turn,
                    request_num: None,
                    kind: TrajKind::Compacted,
                    start_ms: time,
                    ttft_ms: None,
                    end_ms: time,
                    is_error: false,
                    label: format!("Compacted ({tokens} tokens)"),
                    preview: brief,
                    inline_result: String::new(),
                    raw_json: cap_full(&if summary_text.is_empty() {
                        serde_json::to_string_pretty(data).unwrap_or_default()
                    } else {
                        summary_text
                    }),
                    args_json: String::new(),
                    result_text: String::new(),
                    call_id: None,
                    parent_call_id: None,
                    model: String::new(),
                    provider: String::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read: 0,
                    cache_write: 0,
                    reasoning_text: String::new(),
                    messages_json: String::new(),
                    tools_json: String::new(),
                });
            }
            "todo/write" => {
                if let Some(tv) = data.get("todos") {
                    let prev = self.todos.clone();
                    let next = parse_todos(tv);
                    self.todos = next;
                    for row in self.rows.iter_mut().rev() {
                        if let Some(ti) = row.tool.as_mut()
                            && ti.name == "todo_write"
                        {
                            if ti.prev_todos.is_none() {
                                ti.prev_todos = Some(prev.clone());
                            }
                            if !ti.call_id.is_empty() {
                                self.todo_prev_snapshots.entry(ti.call_id.clone()).or_insert(prev);
                            }
                            break;
                        }
                    }
                }
            }
            "goal/change" => {
                if data.get("operation").and_then(Value::as_str) == Some("clear") {
                    self.goal = None;
                } else {
                    self.apply_projection_value("goal", data);
                }
            }
            "plan/mode" => {
                if let Some(active) = data.get("active").and_then(Value::as_bool) {
                    self.plan_active = active;
                }
            }
            "subagent/descriptor" => {
                if let Some(mode) = data.get("mode").and_then(Value::as_str) {
                    self.subagent_mode = Some(mode.to_string());
                }
            }
            "subagent/catalog" => {
                if let Some(id) = data.get("childId").and_then(Value::as_str) {
                    let mode = data.get("mode").and_then(Value::as_str).unwrap_or("unknown").to_string();
                    let label = data.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                    if let Some(existing) = self.subagents.iter_mut().find(|e| e.id == id) {
                        existing.mode = mode;
                        if !label.is_empty() {
                            existing.label = label;
                        }
                    } else {
                        self.subagents.push(SubagentEntry { id: id.to_string(), mode, label });
                    }
                }
            }
            "command/run" => {
                if let (Some(id), Some(name)) = (
                    data.get("commandId").and_then(Value::as_str),
                    data.get("name").and_then(Value::as_str),
                ) {
                    self.pending_commands.insert(id.to_string(), name.to_string());
                }
            }
            "command/done" => {
                let id = data.get("commandId").and_then(Value::as_str).unwrap_or("");
                let name = self.pending_commands.remove(id).unwrap_or_else(|| "?".to_string());
                let kind = data.get("kind").and_then(Value::as_str).unwrap_or("");
                let text = data.get("text").and_then(Value::as_str).unwrap_or("");
                if name == "compact"
                    && kind != "error"
                    && self.rows.last().is_some_and(|r| r.kind == RowKind::Compaction)
                {
                    return;
                }
                if kind == "error" {
                    self.push(RowKind::Error, format!("/{name} 失败: {text}"));
                } else if text.is_empty() {
                    self.push(RowKind::Log, format!("/{name} ✓"));
                } else {
                    self.push(RowKind::Log, format!("/{name}: {text}"));
                }
            }
            "agent/inbox/spliced" => {
                let target = data.get("target").and_then(Value::as_str).unwrap_or("");
                let boxv = match target {
                    "next-turn" => &mut self.inbox_next_turn,
                    "next-step" => &mut self.inbox_next_step,
                    _ => return,
                };
                let start = data.get("start").and_then(Value::as_u64).unwrap_or(0) as usize;
                let removed = data.get("removedCount").and_then(Value::as_u64).unwrap_or(0) as usize;
                let inserted: Vec<(String, String)> = data
                    .get("inserted")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(parse_inbox_item).collect())
                    .unwrap_or_default();
                let start = start.min(boxv.len());
                let end = (start + removed).min(boxv.len());
                boxv.splice(start..end, inserted);
            }
            "model/selection" => {
                let spec = data.get("provider").and_then(Value::as_str).and_then(|p| {
                    data.get("model").and_then(Value::as_str).map(|m| format!("{p}/{m}"))
                });
                if let Some(spec) = spec {
                    self.model_spec = Some(spec);
                    self.model_effort = data.get("reasoningEffort").and_then(Value::as_str).map(str::to_string);
                }
            }
            "job/registered"
            | "job/settled"
            | "developer/message"
            | "compaction/prune"
            | "feedback/message-delete"
            | "feedback/message-put"
            | "feedback/record"
            | "hook/invoked"
            | "hook/result"
            | "image/offload"
            | "schedule/change"
            | "subagent/model-selection-policy"
            | "team/member"
            | "team/message/delivered"
            | "team/message/queued"
            | "team/mode"
            | "team/task"
            | "web/deepseek-search-llm-request"
            | "working-directory/change" => {}
            other => {
                // 对齐官方 unknownFallbackDefinition / isAppendSurfaceEvent：
                // 仅 5 类 surface 消息事件允许回退展示；其余未识别事件一律不在对话流打印原始 JSON。
                let _ = (other, data);
            }
        }
    }

    /// 工具调用行文本：调用行 + 可选结果行（合并展示）。
    fn tool_row_text(call_line: &str, result_brief: &str, is_error: bool) -> String {
        let head = call_line.lines().next().unwrap_or(call_line);
        if result_brief.is_empty() {
            head.to_string()
        } else {
            let arrow = if is_error { "✗" } else { "←" };
            format!("{head}\n{arrow} {result_brief}")
        }
    }

    fn build_tool_info(&self, call_id: &str, name: &str, args: &str, fallback_start: u64) -> (String, bool, ToolRowInfo) {
        let call_line = format!("→ {name}  {}", args_brief(args));
        let (text, is_error, prior) = match self.tool_results.get(call_id) {
            Some((brief, err, full)) => {
                let effective_err = *err || shell_result_failed(name, full);
                (
                    Self::tool_row_text(&call_line, brief, effective_err),
                    effective_err,
                    Some((full.clone(), effective_err)),
                )
            }
            None => (call_line, false, None),
        };
        let (result_meta, result_images) = self
            .tool_result_extras
            .get(call_id)
            .cloned()
            .unwrap_or((None, Vec::new()));
        let (t_start, t_end, err_code) = self
            .tool_timings
            .get(call_id)
            .cloned()
            .unwrap_or((fallback_start, 0, None));
        let start_ms = if t_start > 0 { t_start } else { fallback_start };
        let stage = if let Some((_, err)) = &prior {
            if *err {
                if matches!(
                    err_code.as_deref(),
                    Some(
                        "AUTO_REVIEW_DENIED"
                            | "approval-rejected"
                            | "permission-denied"
                            | "ASK_CANCELLED"
                            | "ASK_ABORTED"
                    )
                ) {
                    ToolStage::Denied
                } else {
                    ToolStage::Error
                }
            } else {
                ToolStage::Done
            }
        } else {
            ToolStage::Running
        };
        let info = ToolRowInfo {
            call_id: call_id.to_string(),
            name: name.to_string(),
            args_full: cap_full(args),
            result_full: prior,
            result_meta,
            result_images,
            stage,
            sub_calls: self.ptc_subcalls.get(call_id).cloned().unwrap_or_default(),
            start_ms,
            end_ms: t_end,
            prev_todos: self.todo_prev_snapshots.get(call_id).cloned(),
            error_code: err_code,
        };
        (text, is_error, info)
    }

    /// 渲染一行工具调用并登记全生命周期表（去重 + 结果合并 + 稳定 id）。
    #[allow(clippy::too_many_arguments)]
    fn push_tool_row(
        &mut self,
        call_id: &str,
        name: &str,
        args: &str,
        turn: Option<u64>,
        step: Option<u64>,
        seq: u64,
        time: u64,
    ) -> u64 {
        if !call_id.is_empty() {
            self.seen_tool_calls.insert(call_id.to_string());
        }
        let (text, is_error, info) = self.build_tool_info(call_id, name, args, time);
        let id = self.alloc_id();
        let mut row = Row::new(if is_error { RowKind::Error } else { RowKind::Tool }, text);
        row.id = id;
        row.tool = Some(info.clone());
        row.turn = turn;
        row.step = step;
        row.seq = if seq > 0 { Some(seq) } else { None };
        row.time = if time > 0 { Some(time) } else { None };
        self.rows.push(row);
        if !call_id.is_empty() {
            self.tool_rows.insert(call_id.to_string(), id);
            if !self.traj_tool_ids.contains_key(call_id) {
                let tid = self.alloc_id();
                let res_full = info.result_full.as_ref().map(|(f, _)| f.clone()).unwrap_or_default();
                self.trajectory.push(TrajectoryEntry {
                    id: tid,
                    seq,
                    turn,
                    request_num: None,
                    kind: TrajKind::Tool,
                    start_ms: info.start_ms,
                    ttft_ms: None,
                    end_ms: info.end_ms,
                    is_error,
                    label: name.to_string(),
                    preview: args_brief(args),
                    inline_result: compact(&Value::String(res_full.clone()), 120),
                    raw_json: info.args_full.clone(),
                    args_json: info.args_full,
                    result_text: res_full,
                    call_id: Some(call_id.to_string()),
                    parent_call_id: None,
                    model: String::new(),
                    provider: String::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read: 0,
                    cache_write: 0,
                    reasoning_text: String::new(),
                    messages_json: String::new(),
                    tools_json: String::new(),
                });
                self.traj_tool_ids.insert(call_id.to_string(), tid);
            }
        }
        id
    }

    /// assistant/message：同一 (turn,step) 重发整段替换；新 step 追加。
    fn fold_assistant(&mut self, data: &Value, seq: u64, time: u64) {
        let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
        let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
        let mut usage_input: Option<u64> = None;
        let mut step_in = 0u64;
        let mut step_out = 0u64;
        let mut step_cr = 0u64;
        let mut step_cw = 0u64;
        if let Some(u) = data.get("usage") {
            let inp = u.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
            let out = u.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
            let cr = u.get("cacheReadTokens").and_then(Value::as_u64).unwrap_or(0);
            let cw = u.get("cacheWriteTokens").and_then(Value::as_u64).unwrap_or(0);
            let reas = u.get("reasoningTokens").and_then(Value::as_u64).unwrap_or(0);
            self.usage_steps.insert((turn, step), (inp, out, cr, cw));
            step_in = inp;
            step_out = out;
            step_cr = cr;
            step_cw = cw;
            if reas > 0 {
                self.reasoning_steps.insert((turn, step), reas);
            }
            if inp > 0 {
                usage_input = Some(inp);
            }
        }
        let content = data.get("message").and_then(|m| m.get("content"));
        let msg_id = data
            .get("message")
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let mut out: Vec<Row> = Vec::new();
        let mut tool_regs: Vec<(usize, String)> = Vec::new();
        let mut has_tool_calls = false;
        let mut first_tool_name = String::new();
        let mut combined_text = String::new();
        let mut combined_reasoning = String::new();
        let mut asst_images: Vec<UserAttachment> = Vec::new();
        let mut tool_traj_items: Vec<(String, String, String, ToolRowInfo, bool)> = Vec::new();
        if let Some(Value::Array(blocks)) = content {
            for b in blocks {
                let ty = b.get("type").and_then(Value::as_str).unwrap_or("");
                match ty {
                    "text" => {
                        if let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            if !combined_text.is_empty() {
                                combined_text.push('\n');
                            }
                            combined_text.push_str(t);
                            let mut r = Row::new(RowKind::Assistant, t);
                            if !msg_id.is_empty() {
                                r.message_id = Some(msg_id.clone());
                            }
                            r.usage_input = usage_input;
                            r.seq = Some(seq);
                            r.turn = Some(turn);
                            r.step = Some(step);
                            if time > 0 {
                                r.time = Some(time);
                            }
                            out.push(r);
                        }
                    }
                    "image" => {
                        asst_images.push(parse_attachment_block(b, "image"));
                    }
                    "reasoning" => {
                        if let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            if !combined_reasoning.is_empty() {
                                combined_reasoning.push('\n');
                            }
                            combined_reasoning.push_str(t);
                            let mut r = Row::new(RowKind::Reasoning, t);
                            r.seq = Some(seq);
                            r.turn = Some(turn);
                            r.step = Some(step);
                            if time > 0 {
                                r.time = Some(time);
                            }
                            out.push(r);
                        }
                    }
                    "tool-call" | "tool_call" => {
                        has_tool_calls = true;
                        let id_key = b
                            .get("id")
                            .or_else(|| b.get("callId"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let name = b.get("name").and_then(Value::as_str).unwrap_or("?");
                        if first_tool_name.is_empty() {
                            first_tool_name = name.to_string();
                        }
                        let args = b
                            .get("arguments")
                            .or_else(|| b.get("args"))
                            .map(|a| if a.is_string() { a.as_str().unwrap_or("").to_string() } else { a.to_string() })
                            .unwrap_or_default();
                        if !id_key.is_empty() {
                            self.seen_tool_calls.insert(id_key.to_string());
                        }
                        let (text, is_error, info) = self.build_tool_info(id_key, name, &args, 0);
                        let mut row = Row::new(if is_error { RowKind::Error } else { RowKind::Tool }, text);
                        row.tool = Some(info.clone());
                        row.seq = Some(seq);
                        row.turn = Some(turn);
                        row.step = Some(step);
                        if time > 0 {
                            row.time = Some(time);
                        }
                        out.push(row);
                        if !id_key.is_empty() {
                            tool_regs.push((out.len() - 1, id_key.to_string()));
                            tool_traj_items.push((id_key.to_string(), name.to_string(), args, info, is_error));
                        }
                    }
                    _ => {}
                }
            }
        }
        if !asst_images.is_empty() {
            if let Some(asst_row) = out.iter_mut().rev().find(|r| r.kind == RowKind::Assistant) {
                asst_row.attachments.extend(asst_images);
            } else {
                let mut r = Row::new(RowKind::Assistant, String::new());
                if !msg_id.is_empty() {
                    r.message_id = Some(msg_id.clone());
                }
                r.usage_input = usage_input;
                r.seq = Some(seq);
                r.turn = Some(turn);
                r.step = Some(step);
                if time > 0 {
                    r.time = Some(time);
                }
                r.attachments = asst_images;
                out.push(r);
            }
        }
        let step_start = self.step_start_times.get(&(turn, step)).copied().unwrap_or(0);
        let chunk_time = self
            .step_first_chunk_times
            .get(&(turn, step))
            .copied()
            .or_else(|| data.get("stream").and_then(assistant_stream_first_token_time));
        let assistant_preview = if !combined_text.is_empty() {
            compact(&Value::String(combined_text.clone()), 120)
        } else if !combined_reasoning.is_empty() {
            compact(&Value::String(combined_reasoning.clone()), 120)
        } else if !first_tool_name.is_empty() {
            format!("[调用 {first_tool_name}]")
        } else {
            String::new()
        };
        if let Some(&tid) = self.traj_step_ids.get(&(turn, step)) {
            if let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid) {
                if te.start_ms > 0
                    && let Some(ct) = chunk_time
                    && ct >= te.start_ms
                {
                    te.ttft_ms = Some(ct.saturating_sub(te.start_ms));
                }
                if time > 0 {
                    te.end_ms = time;
                }
                te.preview = assistant_preview;
                te.raw_json = cap_full(&combined_text);
                te.reasoning_text = cap_full(&combined_reasoning);
                te.input_tokens = step_in;
                te.output_tokens = step_out;
                te.cache_read = step_cr;
                te.cache_write = step_cw;
            }
        } else {
            let tid = self.alloc_id();
            let s0 = if step_start > 0 { step_start } else { time };
            let ttft = chunk_time
                .filter(|&ct| s0 > 0 && ct >= s0)
                .map(|ct| ct.saturating_sub(s0));
            self.trajectory.push(TrajectoryEntry {
                id: tid,
                seq,
                turn: Some(turn),
                request_num: None,
                kind: TrajKind::Assistant,
                start_ms: s0,
                ttft_ms: ttft,
                end_ms: time,
                is_error: false,
                label: format!("Assistant (step {step})"),
                preview: assistant_preview,
                inline_result: String::new(),
                raw_json: cap_full(&combined_text),
                args_json: String::new(),
                result_text: String::new(),
                call_id: None,
                parent_call_id: None,
                model: String::new(),
                provider: String::new(),
                input_tokens: step_in,
                output_tokens: step_out,
                cache_read: step_cr,
                cache_write: step_cw,
                reasoning_text: cap_full(&combined_reasoning),
                messages_json: String::new(),
                tools_json: String::new(),
            });
            self.traj_step_ids.insert((turn, step), tid);
        }
        for (cid, name, args, info, is_error) in tool_traj_items {
            let pretty_args = serde_json::from_str::<Value>(&info.args_full)
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
                .map(|s| cap_full(&s))
                .unwrap_or(info.args_full);
            if let Some(&tid) = self.traj_tool_ids.get(&cid) {
                if let Some(te) = self.trajectory.iter_mut().find(|t| t.id == tid) {
                    te.args_json = pretty_args;
                    te.is_error = is_error;
                    if let Some((rt, _)) = info.result_full {
                        te.inline_result = compact(&Value::String(rt.clone()), 120);
                        te.result_text = rt;
                    }
                }
            } else {
                let tid = self.alloc_id();
                let res_full = info.result_full.as_ref().map(|(f, _)| f.clone()).unwrap_or_default();
                self.trajectory.push(TrajectoryEntry {
                    id: tid,
                    seq,
                    turn: Some(turn),
                    request_num: None,
                    kind: TrajKind::Tool,
                    start_ms: info.start_ms,
                    ttft_ms: None,
                    end_ms: info.end_ms,
                    is_error,
                    label: name,
                    preview: args_brief(&args),
                    inline_result: compact(&Value::String(res_full.clone()), 120),
                    raw_json: pretty_args.clone(),
                    args_json: pretty_args,
                    result_text: res_full,
                    call_id: Some(cid.clone()),
                    parent_call_id: None,
                    model: String::new(),
                    provider: String::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read: 0,
                    cache_write: 0,
                    reasoning_text: String::new(),
                    messages_json: String::new(),
                    tools_json: String::new(),
                });
                self.traj_tool_ids.insert(cid, tid);
            }
        }

        self.clear_live_stream();
        if out.is_empty() {
            return;
        }

        if let Some(w) = &self.working {
            let (wt, ws) = match w {
                Working::Generating { turn: t, step: s } => (*t, *s),
                Working::Tool { turn: t, step: s, .. } => (*t, *s),
            };
            if wt == turn && ws == step {
                self.working = if has_tool_calls {
                    Some(Working::Tool { turn, step, name: first_tool_name.clone() })
                } else {
                    None
                };
            }
        }

        let start = match self.open_step {
            Some((t, s, start, end)) if t == turn && s == step => {
                let old_len = end - start;
                let old_ids: Vec<u64> = self.rows[start..end].iter().map(|r| r.id).collect();
                for (i, row) in out.iter_mut().enumerate() {
                    row.id = if i < old_len { old_ids[i] } else { self.alloc_id() };
                }
                let n = out.len();
                self.rows.splice(start..end, out);
                self.open_step = Some((turn, step, start, start + n));
                start
            }
            _ => {
                for row in &mut out {
                    row.id = self.alloc_id();
                }
                let start = self.rows.len();
                self.rows.extend(out);
                self.open_step = Some((turn, step, start, self.rows.len()));
                start
            }
        };
        for (idx, call_id) in tool_regs {
            if let Some(row) = self.rows.get(start + idx) {
                self.tool_rows.insert(call_id, row.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_message_image_blocks_annotated() {
        let mut tl = Timeline::default();
        tl.fold(&event("user/message", json!({
            "source": {"kind": "user"},
            "content": [
                {"type": "image", "mediaType": "image/png", "data": "aXY="},
                {"type": "text", "text": "看图说话"}
            ]
        })));
        let row = tl.rows.iter().find(|r| matches!(r.kind, RowKind::User)).expect("user row");
        assert_eq!(row.text, "看图说话");
        assert_eq!(row.attachments.len(), 1);
        assert_eq!(row.attachments[0].kind, "image");
    }

    #[test]
    fn user_message_image_only_not_empty() {
        let mut tl = Timeline::default();
        tl.fold(&event("user/message", json!({
            "source": {"kind": "user"},
            "content": [{"type": "image", "mediaType": "image/png", "data": "aXY="}]
        })));
        let row = tl.rows.iter().find(|r| matches!(r.kind, RowKind::User)).expect("user row");
        assert_eq!(row.attachments.len(), 1);
        assert_eq!(row.attachments[0].kind, "image");
        assert!(!row.text.contains("[1 张图片]"));
    }

    fn event(ety: &str, data: Value) -> Value {
        json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
    }

    fn kinds(tl: &Timeline) -> Vec<RowKind> {
        tl.rows.iter().map(|r| r.kind).collect()
    }

    #[test]
    fn user_message_with_user_source_renders_user_row() {
        // 实证形状：smoke capture seq 8。
        let mut tl = Timeline::default();
        tl.fold(&event("user/message", json!({
            "content": [{"type":"text","text":"Say hello in one word."}],
            "source": {"kind":"user","rpcId":"abc"},
            "role": "user",
        })));
        assert_eq!(kinds(&tl), vec![RowKind::User]);
        assert_eq!(tl.rows[0].text, "Say hello in one word.");
    }

    #[test]
    fn injected_context_is_not_a_user_row() {
        // 实证形状：seq 9 runtime-context / seq 10 skill-catalog 注入。
        let mut tl = Timeline::default();
        for kind in ["runtime-context", "skill-catalog"] {
            tl.fold(&event("user/message", json!({
                "content": [{"type":"text","text":"injected"}],
                "source": {"kind": kind},
                "role": "user",
            })));
        }
        assert!(!kinds(&tl).contains(&RowKind::User), "注入上下文不应渲染为用户行: {:?}", kinds(&tl));
    }

    #[test]
    fn assistant_same_step_replaces_not_duplicates() {
        let mut tl = Timeline::default();
        for text in ["Hel", "Hello", "Hello."] {
            tl.fold(&event("assistant/message", json!({
                "turn": 1, "step": 1,
                "message": {"role":"assistant","content":[
                    {"type":"reasoning","text":""},
                    {"type":"text","text": text},
                ]},
            })));
        }
        let assistants: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Assistant).collect();
        assert_eq!(assistants.len(), 1, "同 step 重发应替换而非追加");
        assert_eq!(assistants[0].text, "Hello.");
    }

    #[test]
    fn assistant_new_step_appends() {
        let mut tl = Timeline::default();
        for step in [1u64, 2] {
            tl.fold(&event("assistant/message", json!({
                "turn": 1, "step": step,
                "message": {"role":"assistant","content":[{"type":"text","text": format!("step {step}")}]},
            })));
        }
        let assistants: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Assistant).collect();
        assert_eq!(assistants.len(), 2);
    }

    #[test]
    fn assistant_tool_call_blocks_render_tool_rows() {
        // 实证形状：ocean essay session 的 assistant/message 带 reasoning+tool-call 块。
        let mut tl = Timeline::default();
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[
                {"type":"reasoning","text":"thinking"},
                {"type":"tool-call","name":"write","arguments":"{\"file_path\":\"a.md\",\"content\":\"x\"}"},
            ]},
        })));
        assert!(kinds(&tl).contains(&RowKind::Reasoning));
        assert!(kinds(&tl).contains(&RowKind::Tool));
        let tool = tl.rows.iter().find(|r| r.kind == RowKind::Tool).unwrap();
        assert!(tool.text.contains("write"), "tool 行应含工具名: {}", tool.text);
        assert!(tool.text.contains("a.md"), "tool 行应含路径摘要: {}", tool.text);
    }

    #[test]
    fn tool_result_error_maps_to_error_row() {
        let mut tl = Timeline::default();
        tl.fold(&event("tool/result", json!({
            "turn": 1, "step": 1,
            "message": {"role":"tool","content":[{"type":"text","text":"boom"}],"isError":true},
        })));
        assert_eq!(kinds(&tl), vec![RowKind::Error]);
    }

    #[test]
    fn snapshot_folds_records_and_title() {
        // 实证形状：snapshot = {type, header, cursor, records, hasMore, projections}。
        let mut tl = Timeline::default();
        tl.fold(&json!({
            "type": "snapshot",
            "header": {"version": 4},
            "cursor": 2,
            "hasMore": false,
            "projections": {"values": {"title": "Ocean essay"}},
            "records": [
                {"type":"event","event":{"type":"turn/start","seq":0,"time":0,"data":{"turn":1}}},
                {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                    "content":[{"type":"text","text":"hi"}],"source":{"kind":"user"},"role":"user"}}},
                {"type":"event","event":{"type":"turn/end","seq":2,"time":0,"data":{"turn":1,"reason":{"kind":"completed"}}}},
            ],
        }));
        assert_eq!(tl.title, "Ocean essay");
        assert!(tl.history_loaded, "a snapshot is the session's history");
        assert!(kinds(&tl).contains(&RowKind::User));
        // turn/start 不落行（官方无开始标记）——仅 turn/end 完成徽章一行。
        assert_eq!(kinds(&tl).iter().filter(|k| **k == RowKind::Boundary).count(), 1);
        tl.clear();
        assert!(!tl.history_loaded, "clearing for another session waits for that snapshot");
        assert!(tl.rows.is_empty());
        assert!(tl.title.is_empty());
    }

    #[test]
    fn tool_call_dedupes_against_message_blocks() {
        // 实证（stepfun run）：seq 15 assistant/message 带 tool-call 块（id 键），
        // seq 16 独立 tool/call 事件同 id —— 只应渲染一行。
        let mut tl = Timeline::default();
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[
                {"type":"text","text":"I'll read the file."},
                {"type":"tool-call","id":"call-1","name":"read","arguments":"{\"file_path\":\"a.md\"}"},
            ]},
        })));
        tl.fold(&event("tool/call", json!({
            "turn": 1, "step": 1, "callId": "call-1", "name": "read",
            "arguments": "{\"file_path\":\"a.md\"}",
        })));
        let tools: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Tool).collect();
        assert_eq!(tools.len(), 1, "同 id 的 tool-call 块与 tool/call 事件应去重: {:?}", tools.iter().map(|r| &r.text).collect::<Vec<_>>());
    }

    #[test]
    fn unknown_non_surface_events_stay_silent() {
        let mut tl = Timeline::default();
        for _ in 0..3 {
            tl.fold(&event("some/unknown-thing", json!({"x": 1})));
        }
        let logs: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Log).collect();
        assert!(logs.is_empty(), "非 surface 未知事件不应在时间线泄露原始日志");
    }

    #[test]
    fn open_rows_tracks_step_lifecycle() {
        // open_rows 是 view 的 streaming 标记来源：assistant/message 落行后区间覆盖
        // 这些行；同 step 重发整段替换时区间跟随新区间。
        // 注意 reducer 实证语义：step/end 只清 working 不关 step（容忍迟到的同 step
        // 重发），close_step 由 tool/call、turn/end 等后续事件触发——streaming 标记
        // 因此最晚在 turn/end 落下，期间的视觉差异只在未闭合尾巴上，定稿文本无感。
        let mut tl = Timeline::default();
        assert_eq!(tl.open_rows(), None);
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"上半截"}]},
        })));
        assert_eq!(tl.open_rows(), Some((0, 1)));
        // 同 step 重发（内容增长，行数不变）：区间仍覆盖替换后的行。
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"上半截，下半截"}]},
        })));
        assert_eq!(tl.open_rows(), Some((0, 1)));
        assert_eq!(tl.rows.len(), 1);
        // step/end 不关 step（reducer 现存语义）；turn/end 才关。
        tl.fold(&event("step/end", json!({"turn": 1, "step": 1})));
        assert_eq!(tl.open_rows(), Some((0, 1)));
        tl.fold(&event("turn/end", json!({"turn": 1, "reason": {"kind": "completed"}})));
        assert_eq!(tl.open_rows(), None);
    }

    // ---------- round-2：稳定 id / 工具合并 / working / 审批 / 分页 ----------

    #[test]
    fn row_ids_are_stable_across_same_step_replacement() {
        // round-2 task 4：同 step 重发按位复用行 id，view 的 key 不重挂。
        let mut tl = Timeline::default();
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"Hel"}]},
        })));
        let first_id = tl.rows.iter().find(|r| r.kind == RowKind::Assistant).unwrap().id;
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"Hello."}]},
        })));
        let second_id = tl.rows.iter().find(|r| r.kind == RowKind::Assistant).unwrap().id;
        assert_eq!(first_id, second_id, "同 step 重发应复用行 id");
        assert!(first_id != 0, "行 id 必须已分配");
    }

    #[test]
    fn row_ids_unique_across_rows() {
        let mut tl = Timeline::default();
        tl.fold(&event("user/message", json!({
            "content":[{"type":"text","text":"hi"}],"source":{"kind":"user"},"role":"user"})));
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"hello"}]},
        })));
        let ids: Vec<u64> = tl.rows.iter().map(|r| r.id).collect();
        let mut dedup = ids.clone();
        dedup.sort_unstable();
        dedup.dedup();
        assert_eq!(ids.len(), dedup.len(), "行 id 全局唯一: {ids:?}");
        assert!(ids.iter().all(|i| *i != 0));
    }

    #[test]
    fn tool_result_merges_into_call_row() {
        // round-2 task 3：tool/result 并入既有调用行，行 id 不变。
        let mut tl = Timeline::default();
        tl.fold(&event("tool/call", json!({
            "turn": 1, "step": 1, "callId": "call-9", "name": "read",
            "arguments": "{\"file_path\":\"a.md\"}",
        })));
        let row_id = tl.rows.iter().find(|r| r.kind == RowKind::Tool).unwrap().id;
        tl.fold(&event("tool/result", json!({
            "turn": 1, "step": 1,
            "message": {"role":"tool","toolCallId":"call-9",
                "content":[{"type":"text","text":"file contents here"}],"isError":false},
        })));
        let rows: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Tool).collect();
        assert_eq!(rows.len(), 1, "结果应合并而非新增行: {:?}", tl.rows.iter().map(|r| &r.text).collect::<Vec<_>>());
        assert_eq!(rows[0].id, row_id, "合并原位更新，行 id 不变");
        assert!(rows[0].text.contains("file contents here"), "合并行含结果: {}", rows[0].text);
        assert!(rows[0].text.contains('→'), "合并行保留调用行: {}", rows[0].text);
        assert!(rows[0].text.contains('←'), "合并行有结果箭头: {}", rows[0].text);
    }

    #[test]
    fn tool_result_merges_into_assistant_block_row() {
        // assistant/message 的 tool-call 块渲染的行同样要被 tool/result 合并（实证主路径）。
        let mut tl = Timeline::default();
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[
                {"type":"tool-call","id":"call-7","name":"write","arguments":"{\"file_path\":\"b.md\"}"},
            ]},
        })));
        tl.fold(&event("tool/result", json!({
            "turn": 1, "step": 1,
            "message": {"role":"tool","toolCallId":"call-7",
                "content":[{"type":"text","text":"written ok"}],"isError":false},
        })));
        let rows: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Tool).collect();
        assert_eq!(rows.len(), 1, "结果应并入 assistant 块渲染的调用行: {:?}", tl.rows.iter().map(|r| (&r.kind, &r.text)).collect::<Vec<_>>());
        assert!(rows[0].text.contains("written ok"));
    }

    #[test]
    fn tool_error_result_recolors_row_not_duplicates() {
        let mut tl = Timeline::default();
        tl.fold(&event("tool/call", json!({
            "turn": 1, "step": 1, "callId": "call-e", "name": "bash", "arguments": "{\"command\":\"x\"}",
        })));
        tl.fold(&event("tool/result", json!({
            "turn": 1, "step": 1,
            "message": {"role":"tool","toolCallId":"call-e",
                "content":[{"type":"text","text":"permission denied"}],"isError":true},
        })));
        assert_eq!(tl.rows.len(), 1, "错误结果并入同一行");
        assert_eq!(tl.rows[0].kind, RowKind::Error, "错误结果把行染成 Error");
        assert!(tl.rows[0].text.contains('✗'));
    }

    #[test]
    fn result_merge_survives_same_step_replacement() {
        // 结果合并后 assistant 同 step 重发：新行仍带出已合并结果（tool_results 表存活）。
        let mut tl = Timeline::default();
        let msg = |texts: &str| event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[
                {"type":"text","text": texts},
                {"type":"tool-call","id":"call-r","name":"read","arguments":"{\"file_path\":\"a.md\"}"},
            ]},
        }));
        tl.fold(&msg("reading"));
        tl.fold(&event("tool/result", json!({
            "turn": 1, "step": 1,
            "message": {"role":"tool","toolCallId":"call-r",
                "content":[{"type":"text","text":"merged result"}],"isError":false},
        })));
        tl.fold(&msg("reading."));
        let tool = tl.rows.iter().find(|r| r.kind == RowKind::Tool).unwrap();
        assert!(tool.text.contains("merged result"), "step 重发后结果仍在: {}", tool.text);
    }

    #[test]
    fn working_follows_step_lifecycle() {
        let mut tl = Timeline::default();
        assert!(tl.working.is_none());
        tl.fold(&event("step/start", json!({"turn": 1, "step": 1})));
        assert!(matches!(tl.working, Some(Working::Generating { turn: 1, step: 1 })));
        // 无工具调用的 assistant 消息：生成结束，working 清除。
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[{"type":"text","text":"done"}]},
        })));
        assert!(tl.working.is_none(), "纯文本消息到达后无工作指示");
    }

    #[test]
    fn working_switches_to_tool_phase() {
        let mut tl = Timeline::default();
        tl.fold(&event("step/start", json!({"turn": 1, "step": 1})));
        tl.fold(&event("assistant/message", json!({
            "turn": 1, "step": 1,
            "message": {"role":"assistant","content":[
                {"type":"tool-call","id":"c1","name":"pwsh","arguments":"{\"command\":\"x\"}"},
            ]},
        })));
        match &tl.working {
            Some(Working::Tool { name, .. }) => assert_eq!(name, "pwsh"),
            other => panic!("带 tool-call 的消息后应转 Tool 相位: {other:?}"),
        }
        tl.fold(&event("step/end", json!({"turn": 1, "step": 1})));
        assert!(tl.working.is_none());
    }

    #[test]
    fn approval_asked_then_decided_resolves_in_place() {
        // 实证形状：wire-probe capture seq 33/34。
        let mut tl = Timeline::default();
        tl.fold(&event("approval/asked", json!({
            "id": "appr-1", "toolName": "pwsh", "callId": "call-1",
            "reason": "escalate sandbox to danger-full-access: run script",
        })));
        assert_eq!(kinds(&tl), vec![RowKind::Approval]);
        let info = tl.rows[0].approval.as_ref().unwrap();
        assert_eq!(info.tool_name, "pwsh");
        assert!(info.outcome.is_none(), "asked 后应 pending");
        let row_id = tl.rows[0].id;
        tl.fold(&event("approval/decided", json!({"id": "appr-1", "outcome": "allowed-once"})));
        let info = tl.rows[0].approval.as_ref().unwrap();
        assert_eq!(info.outcome.as_deref(), Some("allowed-once"));
        assert_eq!(tl.rows[0].id, row_id, "决议原位更新，行 id 不变");
        assert_eq!(tl.rows.len(), 1, "decided 不新增行");
    }

    #[test]
    fn approval_decided_before_asked_still_resolves() {
        // 跨页边界：decided 先折叠（在主窗口），asked 后随更早页到达。
        let mut tl = Timeline::default();
        tl.fold(&event("approval/decided", json!({"id": "appr-2", "outcome": "rejected"})));
        assert!(tl.rows.is_empty(), "孤儿 decided 不落行");
        tl.fold(&event("approval/asked", json!({
            "id": "appr-2", "toolName": "bash", "reason": "x",
        })));
        let info = tl.rows[0].approval.as_ref().unwrap();
        assert_eq!(info.outcome.as_deref(), Some("rejected"), "暂存 outcome 应在 asked 时取回");
    }

    #[test]
    fn prepend_page_puts_older_rows_first() {
        let mut tl = Timeline::default();
        tl.fold(&json!({
            "type": "snapshot", "header": {}, "cursor": 5, "hasMore": true,
            "projections": {"values": {"title": "t"}},
            "records": [
                {"type":"event","event":{"type":"user/message","seq":4,"time":0,"data":{
                    "content":[{"type":"text","text":"newer"}],"source":{"kind":"user"},"role":"user"}}},
                {"type":"event","event":{"type":"assistant/message","seq":5,"time":0,"data":{
                    "turn":1,"step":1,"message":{"role":"assistant","content":[{"type":"text","text":"newer answer"}]}}}},
            ],
        }));
        assert_eq!(tl.oldest_seq, Some(4));
        assert!(tl.has_more);
        let newer_id = tl.rows.iter().find(|r| r.kind == RowKind::User).unwrap().id;
        // 翻页：seq 1..3 的更老事件。
        tl.prepend_page(&[
            json!({"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                "content":[{"type":"text","text":"older"}],"source":{"kind":"user"},"role":"user"}}}),
            json!({"type":"event","event":{"type":"assistant/message","seq":2,"time":0,"data":{
                "turn":0,"step":1,"message":{"role":"assistant","content":[{"type":"text","text":"older answer"}]}}}}),
        ], false);
        let texts: Vec<&str> = tl.rows.iter().filter(|r| r.kind == RowKind::User).map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["older", "newer"], "更老页应前插: {texts:?}");
        assert!(!tl.has_more);
        assert_eq!(tl.oldest_seq, Some(1));
        // 原有行 id 不变（key 稳定——前插不重挂既有行）。
        let still = tl.rows.iter().find(|r| r.text == "newer").unwrap().id;
        assert_eq!(still, newer_id);
        // 全部行 id 唯一。
        let mut ids: Vec<u64> = tl.rows.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), tl.rows.len());
    }

    #[test]
    fn prepend_page_does_not_duplicate_system_log_rows() {
        let mut tl = Timeline::default();
        tl.fold(&json!({
            "type": "snapshot", "header": {}, "cursor": 3, "hasMore": true,
            "projections": {"values": {}},
            "records": [
                {"type":"event","event":{"type":"system/message","seq":3,"time":0,"data":{
                    "message":{"role":"system","content":[{"type":"text","text":"sys"}]}}}},
            ],
        }));
        tl.prepend_page(&[
            json!({"type":"event","event":{"type":"system/message","seq":1,"time":0,"data":{
                "message":{"role":"system","content":[{"type":"text","text":"sys"}]}}}}),
        ], false);
        let logs = tl.rows.iter().filter(|r| r.kind == RowKind::Log).count();
        assert!(logs <= 1, "system/message 折叠日志不应跨页重复: {logs}");
    }

    #[test]
    fn step_events_no_longer_emit_log_rows() {
        // round-2：step/start|end 驱动 working 指示，不再落日志行。
        let mut tl = Timeline::default();
        tl.fold(&event("step/start", json!({"turn": 1, "step": 1})));
        tl.fold(&event("step/end", json!({"turn": 1, "step": 1})));
        assert!(tl.rows.is_empty(), "step 事件不落行: {:?}", tl.rows);
    }

    #[test]
    fn resync_snapshot_replaces_prior_rows() {
        // round-3 工单 C 核心语义：重连后的 opening snapshot 是权威全量——
        // 断连前折叠的行必须被替换而不是合并（否则重连一次行翻倍）。
        let mut tl = Timeline::default();
        tl.fold(&json!({
            "type": "snapshot", "header": {}, "cursor": 2, "hasMore": false,
            "projections": {"values": {"title": "t"}},
            "records": [
                {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                    "content":[{"type":"text","text":"第一条"}],"source":{"kind":"user"},"role":"user"}}},
            ],
        }));
        tl.fold(&event("user/message", json!({
            "content":[{"type":"text","text":"断连前的增量"}],"source":{"kind":"user"},"role":"user",
        })));
        assert_eq!(tl.rows.iter().filter(|r| r.kind == RowKind::User).count(), 2);
        // 重连重同步：opening snapshot 只含权威窗口（此处故意不含「断连前的增量」）。
        tl.fold(&json!({
            "type": "snapshot", "header": {}, "cursor": 3, "hasMore": false,
            "projections": {"values": {"title": "t"}},
            "records": [
                {"type":"event","event":{"type":"user/message","seq":1,"time":0,"data":{
                    "content":[{"type":"text","text":"第一条"}],"source":{"kind":"user"},"role":"user"}}},
                {"type":"event","event":{"type":"user/message","seq":2,"time":0,"data":{
                    "content":[{"type":"text","text":"断连前的增量"}],"source":{"kind":"user"},"role":"user"}}},
            ],
        }));
        let texts: Vec<&str> = tl.rows.iter().filter(|r| r.kind == RowKind::User).map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["第一条", "断连前的增量"], "重同步必须替换而非叠加: {texts:?}");
        assert_eq!(tl.cut, Some(3), "分页 cut 由新快照重设");
    }

    #[test]
    fn snapshot_model_selection_projection() {
        let mut tl = Timeline::default();
        tl.fold(&serde_json::json!({
            "type": "snapshot", "cursor": 3, "hasMore": false,
            "projections": {"values": {
                "title": "t",
                "modelSelection": {"lastUsed": {"provider": "stepfun", "model": "step-5"}, "next": {"provider": "deepseek-official", "model": "deepseek-chat"}}
            }},
            "records": [],
        }));
        // next 优先于 lastUsed
        assert_eq!(tl.model_spec.as_deref(), Some("deepseek-official/deepseek-chat"));

        let mut tl2 = Timeline::default();
        tl2.fold(&serde_json::json!({
            "type": "snapshot", "cursor": 3, "hasMore": false,
            "projections": {"values": {"modelSelection": {"lastUsed": {"provider": "stepfun", "model": "step-5"}, "next": null}}},
            "records": [],
        }));
        assert_eq!(tl2.model_spec.as_deref(), Some("stepfun/step-5"));
    }

    #[test]
    fn incremental_model_selection_event() {
        let mut tl = Timeline::default();
        tl.fold(&serde_json::json!({"type":"event","event":{"type":"model/selection","seq":7,"time":0,"data":{"provider":"stepfun","model":"step-5-preview"}}}));
        assert_eq!(tl.model_spec.as_deref(), Some("stepfun/step-5-preview"));
        assert!(!tl.rows.iter().any(|r| r.text.contains("stepfun/step-5-preview")));
    }

    #[test]
    fn compact_multibyte_boundary_safe() {
        // 中文 3 字节/字：max 落在 '和'（bytes 139..142）中间时不得 panic——
        // 实证 panic：end byte index 140 is not a char boundary（reduce.rs:136）。
        let mut s = String::new();
        while s.len() < 200 {
            s.push_str("和平与发展");
        }
        for max in [135, 136, 137, 138, 139, 140, 141, 142, 143] {
            let v = serde_json::Value::String(s.clone());
            let out = compact(&v, max);
            assert!(out.len() <= max + 4, "max={max} len={}", out.len()); // … 3 字节 + 余量
        }
    }

    #[test]
    fn tool_row_expansion_payload() {
        let mut tl = Timeline::default();
        let ev = |ety: &str, data: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
        };
        // assistant tool-call 块路径：args 全文进负载。
        tl.fold(&ev("assistant/message", serde_json::json!({
            "turn": 1, "step": 1,
            "message": {"role": "assistant", "content": [
                {"type": "tool-call", "id": "call-x1", "name": "read", "arguments": "{\"file_path\":\"src/main.rs\"}"},
            ]},
        })));
        let row = tl.rows.iter().find(|r| r.tool.is_some()).expect("tool row");
        let ti = row.tool.as_ref().unwrap();
        assert_eq!(ti.call_id, "call-x1");
        assert!(ti.args_full.contains("src/main.rs"));
        assert!(ti.result_full.is_none());
        let row_id = row.id;

        // result 到达合并：全文进负载 + 摘要行进文本。
        tl.fold(&ev("tool/result", serde_json::json!({
            "turn": 1, "step": 1,
            "message": {"role": "tool", "toolCallId": "call-x1",
                "content": [{"type": "text", "text": "pub fn main() {}
中文注释"}], "isError": false},
        })));
        let row = tl.rows.iter().find(|r| r.id == row_id).expect("row stable");
        let ti = row.tool.as_ref().unwrap();
        let (full, err) = ti.result_full.as_ref().expect("result merged");
        assert!(!err);
        assert!(full.contains("pub fn main()"));
    }

    #[test]
    fn tool_expansion_survives_step_rebuild() {
        // 同 step 重发整段替换时，结果合并经 tool_results 表存活（回归核心）。
        let mut tl = Timeline::default();
        let ev = |ety: &str, data: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
        };
        tl.fold(&ev("assistant/message", serde_json::json!({
            "turn": 1, "step": 1,
            "message": {"role": "assistant", "content": [
                {"type": "tool-call", "id": "call-rb", "name": "read", "arguments": "{\"path\":\"a\"}"},
            ]},
        })));
        tl.fold(&ev("tool/result", serde_json::json!({
            "turn": 1, "step": 1,
            "message": {"role": "tool", "toolCallId": "call-rb",
                "content": [{"type": "text", "text": "file-body"}], "isError": false},
        })));
        // 同 (turn,step) 重发 assistant——触发行重建。
        tl.fold(&ev("assistant/message", serde_json::json!({
            "turn": 1, "step": 1,
            "message": {"role": "assistant", "content": [
                {"type": "text", "text": "grew"},
                {"type": "tool-call", "id": "call-rb", "name": "read", "arguments": "{\"path\":\"a\"}"},
            ]},
        })));
        let row = tl.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "call-rb")).expect("rebuilt row");
        let (full, _) = row.tool.as_ref().unwrap().result_full.as_ref().expect("result survives rebuild");
        assert_eq!(full, "file-body");
    }

    #[test]
    fn cap_full_utf8_safe() {
        // 32KB 上限 + 中文边界：截断不 panic 且注记存在。
        let mut big = String::new();
        while big.len() < 40 * 1024 {
            big.push_str("中文填充 sixteen bytes");
        }
        let capped = cap_full(&big);
        assert!(capped.contains("截断至 32KB"));
        assert!(capped.len() < big.len());
    }

    #[test]
    fn context_window_fold() {
        let mut tl = Timeline::default();
        tl.fold(&serde_json::json!({"type":"event","event":{"type":"request/context","seq":1,"time":0,"data":{
            "provider": "stepfun", "model": "step-5-preview", "contextWindow": 1000000,
        }}}));
        assert_eq!(tl.context_window, 1000000);
        // 覆盖语义：模型切换重发。
        tl.fold(&serde_json::json!({"type":"event","event":{"type":"request/context","seq":2,"time":0,"data":{
            "provider": "deepseek-official", "model": "deepseek-chat", "contextWindow": 128000,
        }}}));
        assert_eq!(tl.context_window, 128000);
    }

    #[test]
    fn token_usage_step_replacement() {
        let mut tl = Timeline::default();
        let ev = |step: u64, inp: u64, out: u64| {
            serde_json::json!({"type":"event","event":{"type":"assistant/message","seq":1,"time":0,"data":{
                "turn": 1, "step": step,
                "usage": {"inputTokens": inp, "outputTokens": out},
                "message": {"role": "assistant", "content": [{"type":"text","text":"x"}]},
            }}})
        };
        // 同 step 重发：替换不累计（流式增长每次带累计值）。
        tl.fold(&ev(1, 100, 10));
        tl.fold(&ev(1, 180, 20));
        assert_eq!(tl.token_usage(), (180, 20));
        // 新 step 累加。
        tl.fold(&ev(2, 300, 30));
        assert_eq!(tl.token_usage(), (480, 50));
    }

    #[test]
    fn inbox_splice_replay() {
        // splice 三段式重放（host 投影同构语义）：insert / remove / 两箱独立。
        let mut tl = Timeline::default();
        let ev = |data: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":"agent/inbox/spliced","seq":1,"time":0,"data":data}})
        };
        let item = |id: &str, text: &str| {
            serde_json::json!({"id": id, "content": [{"type": "text", "text": text}]})
        };
        // 入队两条。
        tl.fold(&ev(serde_json::json!({"target":"next-turn","start":0,"inserted":[item("q1","第一条排队")]})));
        tl.fold(&ev(serde_json::json!({"target":"next-turn","start":1,"inserted":[item("q2","第二条")]})));
        assert_eq!(tl.inbox_next_turn.len(), 2);
        assert_eq!(tl.inbox_next_turn[0], ("q1".to_string(), "第一条排队".to_string()));
        // 消费第一条：start=0 removedCount=1 无 inserted。
        tl.fold(&ev(serde_json::json!({"target":"next-turn","start":0,"removedCount":1,"inserted":[]})));
        assert_eq!(tl.inbox_next_turn.len(), 1);
        assert_eq!(tl.inbox_next_turn[0].0, "q2");
        // next-step 箱独立。
        tl.fold(&ev(serde_json::json!({"target":"next-step","start":0,"inserted":[item("s1","steer 这条")]})));
        assert_eq!(tl.inbox_next_step.len(), 1);
        assert_eq!(tl.inbox_next_turn.len(), 1);
        // 界外钳制不 panic（协议漂移宽容）。
        tl.fold(&ev(serde_json::json!({"target":"next-turn","start":99,"removedCount":5,"inserted":[]})));
        assert_eq!(tl.inbox_next_turn.len(), 1);
    }

    #[test]
    fn command_lifecycle_fold() {
        // command/run 静默登记 + command/done 单行反馈（名称配对）；error 落 Error 行。
        let mut tl = Timeline::default();
        let ev = |ety: &str, data: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
        };
        tl.fold(&ev("command/run", serde_json::json!({"commandId": "c1", "name": "permission", "args": "", "source": {"kind": "user"}})));
        assert!(tl.rows.is_empty(), "run 阶段不产生行");
        tl.fold(&ev("command/done", serde_json::json!({"commandId": "c1", "kind": "success", "text": "current preset auto (available: auto, readonly)"})));
        let row = tl.rows.last().expect("done row");
        assert!(row.text.contains("/permission: current preset auto"), "got: {}", row.text);
        // error 路径。
        tl.fold(&ev("command/run", serde_json::json!({"commandId": "c2", "name": "permission"})));
        tl.fold(&ev("command/done", serde_json::json!({"commandId": "c2", "kind": "error", "text": "unknown preset \"yolo\""})));
        let row = tl.rows.last().expect("error row");
        assert!(row.text.contains("unknown preset"), "got: {}", row.text);
    }

    #[test]
    fn permissions_projection_current_value_wins_over_an_older_preset_event() {
        let mut tl = Timeline::default();
        tl.fold(&serde_json::json!({
            "type": "snapshot",
            "projections": {"values": {"permissions": {"currentValue": "danger-full-access"}}},
            "records": [{
                "type": "event",
                "event": {"type": "permission/preset", "seq": 1, "time": 0, "data": {"preset": "workspace-write"}}
            }]
        }));
        assert_eq!(tl.permission_preset(), Some("danger-full-access"));
    }

    #[test]
    fn permission_preset_change_visibility() {
        // 首现静默建基线，mid-session 变更落反馈行（/permission 生效证据）。
        let mut tl = Timeline::default();
        let ev = |v: &str| {
            serde_json::json!({"type":"event","event":{"type":"permission/preset","seq":1,"time":0,"data":{"preset": v}}})
        };
        tl.fold(&ev("default"));
        assert!(tl.rows.is_empty(), "基线首现静默");
        tl.fold(&ev("default"));
        assert!(tl.rows.is_empty(), "同值重放静默（重同步安全）");
        tl.fold(&ev("auto"));
        assert_eq!(tl.rows.len(), 1, "变更落行");
        assert!(tl.rows[0].text.contains("auto"));
    }

    #[test]
    fn todo_write_full_rewrite() {
        // 全量重写语义：每次 todo/write 携带完整清单——替换非合并。
        let mut tl = Timeline::default();
        let ev = |todos: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":"todo/write","seq":1,"time":0,"data":{"todos": todos}}})
        };
        tl.fold(&ev(serde_json::json!([
            {"content": "设计 schema", "status": "completed"},
            {"content": "实现解析", "status": "in_progress"},
            {"content": "写测试", "status": "pending"},
        ])));
        assert_eq!(tl.todos.len(), 3);
        assert_eq!(tl.todos[1].1, "in_progress");
        // 重写：清单整体替换（完成推进）。
        tl.fold(&ev(serde_json::json!([
            {"content": "设计 schema", "status": "completed"},
            {"content": "实现解析", "status": "completed"},
        ])));
        assert_eq!(tl.todos.len(), 2, "重写替换而非合并");
        assert_eq!(tl.todos[1].1, "completed");
        // 不落行：todos 是状态不是事件。
        assert!(tl.rows.is_empty(), "todo/write 不产生时间线行");
    }

    #[test]
    fn compaction_summary_fold() {
        // summary 落信息行（token 计数 + 摘要首行）；start/end 机械静默。
        let mut tl = Timeline::default();
        let ev = |ety: &str, data: serde_json::Value| {
            serde_json::json!({"type":"event","event":{"type":ety,"seq":1,"time":0,"data":data}})
        };
        tl.fold(&ev("compaction/start", serde_json::json!({"compactionId": "c1", "turn": 3})));
        assert!(tl.rows.is_empty(), "start 静默");
        tl.fold(&ev("compaction/summary", serde_json::json!({
            "compactionId": "c1", "shadowedTokenCount": 45000,
            "shadowedRange": {"start": 1, "end": 40}, "shadowedSeqs": [],
            "provider": "stepfun", "model": "step-5-preview",
            "summary": [{"type": "text", "text": "用户要求重构 wire 客户端连接管理"}],
        })));
        assert_eq!(tl.rows.len(), 1, "summary 落一行");
        assert!(tl.rows[0].text.contains("45000"), "got: {}", tl.rows[0].text);
        assert!(tl.rows[0].text.contains("重构 wire"), "摘要首行入行");
        tl.fold(&ev("compaction/end", serde_json::json!({"compactionId": "c1", "turn": 3})));
        assert_eq!(tl.rows.len(), 1, "end 静默");
    }

    #[test]
    fn inbox_snapshot_projection_and_resync() {
        // snapshot 的 projections.values.inbox 是权威全量：解析 + 重同步整体替换。
        let mut tl = Timeline::default();
        let snap = |inbox: serde_json::Value| {
            serde_json::json!({"type":"snapshot","cursor":5,"hasMore":false,"records":[],
                "projections": {"values": {"inbox": inbox}}})
        };
        tl.fold_snapshot(&snap(serde_json::json!({
            "next-turn": [{"id":"a","content":[{"type":"text","text":"排队甲"}]}],
            "next-step": [],
        })));
        assert_eq!(tl.inbox_next_turn.len(), 1);
        assert_eq!(tl.inbox_next_turn[0].1, "排队甲");
        // 重同步：旧队列被权威全量替换（清空语义与行数据同源）。
        tl.clear();
        tl.fold_snapshot(&snap(serde_json::json!({"next-turn": [], "next-step": []})));
        assert!(tl.inbox_next_turn.is_empty());
    }

    #[test]
    fn deliverables_presented_dedupes_by_path() {
        let mut tl = Timeline::default();
        let ev = |turn: u64, files: serde_json::Value| serde_json::json!({
            "type":"event","event":{"type":"deliverables/presented","seq":turn,"time":0,
                "data":{"turn":turn,"callId":"c1","files":files}}
        });
        tl.fold(&ev(1, serde_json::json!([{"path":"out/a.md","description":"初稿"}])));
        tl.fold(&ev(2, serde_json::json!([{"path":"out/b.txt"},{"path":"out/a.md","description":"终稿"}])));
        assert_eq!(tl.deliverables.len(), 2);
        // path 去重后写覆盖：a.md 取最新描述；b.txt 无描述为空串。
        let a = tl.deliverables.iter().find(|(p, _)| p == "out/a.md").unwrap();
        assert_eq!(a.1, "终稿");
        assert!(tl.deliverables.iter().any(|(p, _)| p == "out/b.txt"));
        assert_eq!(tl.turn_deliverables.get(&1).map(Vec::len), Some(1));
        assert_eq!(tl.turn_deliverables.get(&2).map(Vec::len), Some(2));
    }

    #[test]
    fn prepend_page_merges_cross_page_tool_results_timings_and_deliverables() {
        let mut tl = Timeline::default();
        // 新页（已加载）：包含工具结果 + 第 2 条 PTC 子调用 + 第 2 轮交付物
        tl.fold(&serde_json::json!({
            "type":"event","event":{"type":"tool/result","seq":20,"time":2500,
                "data":{"message":{"toolCallId":"c-cross","isError":false,"content":[{"type":"text","text":"done"}]}}}
        }));
        tl.fold(&serde_json::json!({
            "type":"event","event":{"type":"tool/ptc-dispatch-start","seq":21,"time":2600,
                "data":{"parentCallId":"c-ptc","subCallId":"p2","name":"read","arguments":{}}}
        }));
        tl.fold(&serde_json::json!({
            "type":"event","event":{"type":"deliverables/presented","seq":22,"time":2700,
                "data":{"turn":2,"files":[{"path":"out/a.md","description":"新版"}]}}
        }));

        // 旧页（prepend）：包含对应 tool/call 开始时间 + 第 1 条 PTC 子调用 + 第 1 轮交付物
        let older = vec![
            serde_json::json!({
                "type":"event","event":{"type":"tool/call","seq":10,"time":1000,
                    "data":{"callId":"c-cross","toolName":"bash","arguments":{"command":"echo hi"}}}
            }),
            serde_json::json!({
                "type":"event","event":{"type":"tool/ptc-dispatch-start","seq":11,"time":1100,
                    "data":{"parentCallId":"c-ptc","subCallId":"p1","name":"ls","arguments":{}}}
            }),
            serde_json::json!({
                "type":"event","event":{"type":"deliverables/presented","seq":12,"time":1200,
                    "data":{"turn":1,"files":[{"path":"out/older.md","description":"旧文件"},{"path":"out/a.md","description":"旧版"}]}}
            }),
        ];
        tl.prepend_page(&older, false);

        assert_eq!(tl.tool_timings.get("c-cross").cloned(), Some((1000, 2500, None)));
        assert_eq!(tl.ptc_subcalls.get("c-ptc").map(Vec::len), Some(2));
        let a = tl.deliverables.iter().find(|(p, _)| p == "out/a.md").unwrap();
        assert_eq!(a.1, "新版");
        assert!(tl.deliverables.iter().any(|(p, _)| p == "out/older.md"));
        assert_eq!(tl.turn_deliverables.get(&1).map(Vec::len), Some(2));
        assert_eq!(tl.turn_deliverables.get(&2).map(Vec::len), Some(1));
    }

    #[test]
    fn wave2_projections_and_live_events() {
        let mut tl = Timeline::default();
        tl.fold(&serde_json::json!({
            "type": "snapshot",
            "projections": {
                "values": {
                    "title": "Demo",
                    "goal": {
                        "goal": {
                            "id": "g-1",
                            "revision": 3,
                            "objective": "完成 1:1 复刻",
                            "phase": "blocked",
                            "blockedReason": { "code": "USER", "message": "需要确认" },
                            "maxGoalRounds": 10
                        },
                        "roundsStarted": 2
                    },
                    "plan": { "active": false, "pending": true },
                    "contextPressure": { "projectedTokens": 45000, "contextWindow": 128000 },
                    "contextBreakdown": { "systemTokens": 3000, "toolsTokens": 12000, "messageTokens": 30000 },
                    "subagent": { "mode": "continuable", "label": "研究员", "seq": 1 },
                    "subagentCatalog": [
                        { "id": "sub-1", "mode": "continuable", "label": "研究员", "createdAt": 1 }
                    ],
                    "sessionStats": {
                        "turns": 4,
                        "steps": 9,
                        "llmMs": 8000,
                        "toolMs": 2000,
                        "ttftMs": 1800,
                        "ttftSteps": 4,
                        "decodeMs": 4000,
                        "decodeTokens": 200
                    }
                }
            },
            "records": [
                { "type": "event", "event": { "seq": 1, "type": "turn/start", "time": 1000, "data": { "turn": 5 } } },
                { "type": "event", "event": { "seq": 2, "type": "step/start", "time": 1010, "data": { "turn": 5, "step": 10 } } },
                { "type": "event", "event": { "seq": 3, "type": "step/end", "time": 1500, "data": { "turn": 5, "step": 10 } } },
                { "type": "event", "event": { "seq": 4, "type": "turn/end", "time": 2000, "data": { "turn": 5, "reason": { "kind": "completed" } } } }
            ]
        }));
        assert!(tl.plan_active);
        assert_eq!(tl.context_window, 128000);
        assert_eq!(tl.context_used_tokens, 45000);
        assert_eq!(tl.latest_input(), 45000);
        assert_eq!(
            tl.context_breakdown,
            Some(ContextBreakdown {
                system_tokens: 3000,
                tools_tokens: 12000,
                message_tokens: 30000,
            })
        );
        assert_eq!(tl.subagent_mode.as_deref(), Some("continuable"));
        assert_eq!(tl.subagents.len(), 1);
        assert_eq!(tl.turn_count, 4);
        assert_eq!(tl.step_count, 9);
        assert_eq!(tl.total_duration_ms, 10000);
        let g = tl.goal.as_ref().unwrap();
        assert_eq!(g.id, "g-1");
        assert_eq!(g.rounds_started, 2);
        assert_eq!(g.blocked_reason.as_deref(), Some("需要确认"));

        // 实时事件：goal round 递增 + plan/mode 关闭 + subagent/catalog 新增 + assistant reasoningTokens
        tl.fold(&serde_json::json!({
            "type": "event",
            "event": {
                "seq": 5,
                "type": "user/message",
                "time": 3000,
                "data": {
                    "source": { "kind": "goal", "round": 3 },
                    "message": { "content": [{ "type": "text", "text": "go" }] }
                }
            }
        }));
        assert_eq!(tl.goal.as_ref().unwrap().rounds_started, 3);
        tl.fold(&serde_json::json!({
            "type": "event",
            "event": { "seq": 6, "type": "plan/mode", "data": { "active": false } }
        }));
        assert!(!tl.plan_active);
        tl.fold(&serde_json::json!({
            "type": "event",
            "event": { "seq": 7, "type": "subagent/catalog", "data": { "childId": "sub-2", "mode": "one-shot", "label": "侦察" } }
        }));
        assert_eq!(tl.subagents.len(), 2);
        tl.fold(&serde_json::json!({
            "type": "event",
            "event": {
                "seq": 8,
                "type": "assistant/message",
                "data": {
                    "turn": 6,
                    "step": 1,
                    "usage": { "inputTokens": 100, "outputTokens": 50, "reasoningTokens": 12 },
                    "message": { "content": [{ "type": "text", "text": "ok" }] }
                }
            }
        }));
        let (ui, out, cr, cw, reas) = tl.token_usage_detailed();
        assert_eq!(ui, 100);
        assert_eq!(cr, 0);
        assert_eq!(cw, 0);
        assert_eq!(reas, 12);
        assert_eq!(out, 50);

        tl.fold(&serde_json::json!({
            "type": "event",
            "event": { "seq": 9, "type": "goal/change", "data": { "operation": "clear" } }
        }));
        assert!(tl.goal.is_none());

        tl.fold(&serde_json::json!({
            "type": "projection",
            "key": "plan",
            "value": { "active": true }
        }));
        assert!(tl.plan_active);
    }

    fn event_at(ety: &str, time: u64, data: Value) -> Value {
        json!({ "type": "event", "event": { "seq": 1, "time": time, "type": ety, "data": data } })
    }

    #[test]
    fn wave3_ptc_subcalls_workflow_retry_compaction_and_changes() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("turn/start", 1000, json!({ "turn": 1 })));
        tl.fold(&event_at("request/header", 1005, json!({ "model": "step-5", "provider": "stepfun" })));
        tl.fold(&event_at("step/start", 1010, json!({ "turn": 1, "step": 1 })));
        tl.fold(&event_at("assistant/message", 1150, json!({
            "turn": 1,
            "step": 1,
            "usage": { "inputTokens": 200, "outputTokens": 40, "cacheReadTokens": 50 },
            "message": {
                "id": "m-1",
                "content": [
                    { "type": "reasoning", "text": "thinking" },
                    { "type": "tool-call", "id": "call-ptc", "name": "run_code", "arguments": "{\"code\":\"print(1)\"}" }
                ]
            }
        })));
        tl.fold(&event_at("tool/ptc-dispatch-start", 1200, json!({
            "parentCallId": "call-ptc",
            "subCallId": "sub-1",
            "name": "read",
            "arguments": { "path": "a.rs" }
        })));
        tl.fold(&event_at("tool/ptc-dispatch", 1260, json!({
            "parentCallId": "call-ptc",
            "subCallId": "sub-1",
            "name": "read",
            "arguments": { "path": "a.rs" },
            "content": "fn main() {}"
        })));
        tl.fold(&event_at("tool/result", 1300, json!({
            "message": { "toolCallId": "call-ptc", "isError": false, "content": [{ "type": "text", "text": "done" }] }
        })));
        let tool_row = tl.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "call-ptc")).unwrap();
        let ti = tool_row.tool.as_ref().unwrap();
        assert_eq!(ti.stage, ToolStage::Done);
        assert_eq!(ti.sub_calls.len(), 1);
        assert_eq!(ti.sub_calls[0].name, "read");
        assert_eq!(ti.sub_calls[0].stage, ToolStage::Done);
        assert_eq!(ti.sub_calls[0].end_ms, 1260);
        assert!(tl.trajectory.iter().any(|t| t.kind == TrajKind::Request && t.request_num == Some(1)));
        assert!(tl.trajectory.iter().any(|t| t.kind == TrajKind::Assistant && t.ttft_ms.is_none()));
        assert!(tl.trajectory.iter().any(|t| t.kind == TrajKind::Subtool && t.parent_call_id.as_deref() == Some("call-ptc")));

        // Workflow lifecycle
        tl.fold(&event_at("tool-workflow/run-start", 1350, json!({ "runId": "wf-1", "name": "Swarm" })));
        tl.fold(&event_at("tool-workflow/agent-start", 1360, json!({ "runId": "wf-1", "seq": 1, "label": "Worker A", "phase": "review", "childId": "c1" })));
        tl.fold(&event_at("tool-workflow/agent-end", 1420, json!({ "runId": "wf-1", "seq": 1, "outcome": "completed" })));
        tl.fold(&event_at("tool-workflow/run-end", 1450, json!({ "runId": "wf-1", "stopReason": "done" })));
        let wf_row = tl.rows.iter().find(|r| r.kind == RowKind::WorkflowRun).unwrap();
        let wf = wf_row.workflow.as_ref().unwrap();
        assert_eq!(wf.status, "done");
        assert_eq!(wf.members.len(), 1);
        assert_eq!(wf.members[0].status, "completed");

        // Retry & Compaction & ChangedFiles
        tl.fold(&event_at("llm/retry", 1460, json!({
            "turn": 1, "step": 2, "retry": 2, "maxRetries": 5, "delayMs": 1500, "mode": "backoff",
            "failure": { "message": "429 rate limit" }
        })));
        assert!(tl.rows.iter().any(|r| r.kind == RowKind::Retry && r.retry.as_ref().unwrap().attempt == 2));

        let rows_before_compact = tl.rows.len();
        tl.fold(&event_at("compaction/start", 1470, json!({ "id": "cmp-1" })));
        assert_eq!(tl.compaction_active.as_deref(), Some("cmp-1"));
        assert_eq!(tl.rows.len(), rows_before_compact);
        tl.fold(&event_at("compaction/summary", 1480, json!({
            "id": "cmp-1", "shadowedTokenCount": 4200, "shadowedItemCount": 12,
            "summary": [{ "type": "text", "text": "summarized" }]
        })));
        assert!(tl.compaction_active.is_none());
        let cmp_row = tl.rows.last().unwrap();
        assert_eq!(cmp_row.kind, RowKind::Compaction);
        assert_eq!(cmp_row.compaction.as_ref().unwrap().shadowed_items, 12);

        // /compact command/done directly after Compaction row is deduplicated
        let cid = "cmd-c";
        tl.fold(&event_at("command/run", 1485, json!({ "commandId": cid, "name": "compact" })));
        tl.fold(&event_at("command/done", 1486, json!({ "commandId": cid, "kind": "ok", "text": "done" })));
        assert_eq!(tl.rows.last().unwrap().kind, RowKind::Compaction);

        tl.fold(&event_at("workspace/changes", 1490, json!({ "turn": 1, "files": ["a.rs", "b.rs"] })));
        assert_eq!(tl.rows.last().unwrap().kind, RowKind::ChangedFiles);
        assert_eq!(tl.rows.last().unwrap().changed_files.unwrap().turn, 1);

        tl.fold(&event_at("turn/end", 1500, json!({ "turn": 1, "reason": { "kind": "aborted" } })));
        let aborted_boundary = tl.rows.last().unwrap();
        assert_eq!(aborted_boundary.kind, RowKind::Boundary);
        assert_eq!(aborted_boundary.boundary.as_ref().unwrap().reason_kind, "aborted");
        assert!(aborted_boundary.boundary.as_ref().unwrap().input_tokens >= 200);
    }

    #[test]
    fn wave3_trigger_todos_prepend_and_projections() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("user/message", 2000, json!({
            "source": { "kind": "schedule" },
            "content": [
                { "type": "file", "name": "report.pdf", "size": 1024, "mediaType": "application/pdf" },
                { "type": "text", "text": "Run nightly audit" }
            ]
        })));
        let trig = tl.rows.iter().find(|r| r.kind == RowKind::Trigger).unwrap();
        assert_eq!(trig.source_kind, "schedule");
        assert_eq!(trig.attachments.len(), 1);
        assert_eq!(trig.attachments[0].name, "report.pdf");

        // todo_write snapshots previous list
        tl.fold(&event_at("todo/write", 2050, json!({ "todos": [{ "content": "step 1", "status": "pending" }] })));
        tl.fold(&event_at("tool/call", 2100, json!({ "callId": "tw-1", "name": "todo_write", "arguments": "{}" })));
        tl.fold(&event_at("todo/write", 2120, json!({ "todos": [{ "content": "step 1", "status": "completed" }] })));
        let tw_row = tl.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "tw-1")).unwrap();
        assert_eq!(
            tw_row.tool.as_ref().unwrap().prev_todos.as_deref(),
            Some(&[("step 1".to_string(), "pending".to_string())][..])
        );

        // Newer request #1 before prepend
        tl.fold(&event_at("request/header", 2200, json!({ "model": "step-5", "provider": "stepfun" })));
        assert_eq!(tl.trajectory.iter().filter(|t| t.kind == TrajKind::Request).count(), 1);

        // Prepend older page containing 1 earlier request
        tl.prepend_page(&[serde_json::json!({
            "type": "event",
            "event": {
                "seq": 1,
                "time": 100,
                "type": "request/header",
                "data": { "model": "step-5", "provider": "stepfun" }
            }
        })], false);
        let reqs: Vec<u64> = tl.trajectory.iter().filter(|t| t.kind == TrajKind::Request).filter_map(|t| t.request_num).collect();
        assert_eq!(reqs, vec![1, 2]);

        // Projections: tokenUsage & turnOutline
        tl.fold(&serde_json::json!({
            "type": "projection",
            "key": "tokenUsage",
            "value": { "uncachedInputTokens": 123, "outputTokens": 45, "cacheReadTokens": 67, "cacheWriteTokens": 8, "reasoningTokens": 9 }
        }));
        assert_eq!(tl.token_usage_detailed(), (123, 45, 67, 8, 9));
        tl.fold(&serde_json::json!({
            "type": "projection",
            "key": "turnOutline",
            "value": { "items": [{ "turn": 1, "seq": 10, "prompt": "hi", "response": "hello" }] }
        }));
        assert_eq!(tl.turn_outline.len(), 1);
        assert_eq!(tl.turn_outline[0].prompt, "hi");
    }

    #[test]
    fn request_header_populates_historical_model_spec_fallback() {
        let mut tl = Timeline::default();
        assert_eq!(tl.model_spec, None);
        tl.fold(&event_at("request/header", 100, json!({
            "provider": "minimax-cn",
            "model": "MiniMax-M2.7"
        })));
        assert_eq!(tl.model_spec.as_deref(), Some("minimax-cn/MiniMax-M2.7"));

        // 仅当 model_spec 尚为空时由 request/header 补齐；后续显式 model/selection 覆盖之
        tl.fold(&event_at("model/selection", 200, json!({
            "provider": "stepfun",
            "model": "step-5"
        })));
        assert_eq!(tl.model_spec.as_deref(), Some("stepfun/step-5"));
        tl.fold(&event_at("request/header", 300, json!({
            "provider": "openai",
            "model": "gpt-6"
        })));
        assert_eq!(tl.model_spec.as_deref(), Some("stepfun/step-5"));
    }

    #[test]
    fn live_chunk_records_ttft_and_request_captures_messages_tools() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("turn/start", 1000, json!({ "turn": 1 })));
        tl.fold(&event_at("step/start", 1050, json!({ "turn": 1, "step": 1 })));
        tl.fold(&event_at("request/header", 1050, json!({
            "turn": 1,
            "step": 1,
            "requestNum": 1,
            "provider": "stepfun",
            "model": "step-5",
            "messages": [{ "role": "user", "content": "hi" }],
            "tools": [{ "name": "read", "description": "read file" }]
        })));
        tl.fold(&event_at("assistant/live-chunk", 1180, json!({
            "turn": 1,
            "step": 1,
            "text": "Hel"
        })));
        tl.fold(&event_at("assistant/live-chunk", 1250, json!({
            "turn": 1,
            "step": 1,
            "text": "lo"
        })));
        tl.fold(&event_at("assistant/message", 1320, json!({
            "turn": 1,
            "step": 1,
            "message": {
                "id": "m-ttft-1",
                "content": [{ "type": "text", "text": "Hello" }]
            },
            "usage": { "inputTokens": 12, "outputTokens": 4 }
        })));

        let req = tl
            .trajectory
            .iter()
            .find(|t| t.kind == TrajKind::Request)
            .expect("request entry");
        assert!(req.messages_json.contains("\"role\": \"user\"") || req.messages_json.contains("\"role\":\"user\""));
        assert!(req.tools_json.contains("\"name\": \"read\"") || req.tools_json.contains("\"name\":\"read\""));

        let asst = tl
            .trajectory
            .iter()
            .find(|t| t.kind == TrajKind::Assistant)
            .expect("assistant entry");
        assert_eq!(asst.ttft_ms, Some(130));
    }

    #[test]
    fn assistant_stream_live_chunks_project_and_settle_with_real_ttft() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("turn/start", 1000, json!({ "turn": 1 })));
        tl.fold(&event_at("step/start", 1010, json!({ "turn": 1, "step": 1 })));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": { "type": "start", "attemptId": "att-1", "turn": 1, "step": 1 }
        }));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": {
                "type": "chunk",
                "attemptId": "att-1",
                "time": 1090,
                "chunk": { "type": "reasoning-delta", "index": 0, "text": "Think" }
            }
        }));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": {
                "type": "chunk",
                "attemptId": "att-1",
                "time": 1120,
                "chunk": { "type": "text-delta", "index": 1, "text": "Ans" }
            }
        }));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": {
                "type": "chunk",
                "attemptId": "att-1",
                "time": 1150,
                "chunk": { "type": "tool-call-delta", "index": 2, "id": "call-live-1", "name": "read", "argumentsDelta": "{\"file_path\":\"a.rs\"}" }
            }
        }));
        assert!(tl.rows.iter().any(|r| r.kind == RowKind::Reasoning && r.streaming && r.text == "Think"));
        assert!(tl.rows.iter().any(|r| r.kind == RowKind::Assistant && r.streaming && r.text == "Ans"));
        assert!(tl.rows.iter().any(|r| r.kind == RowKind::Tool && r.streaming && r.tool.as_ref().is_some_and(|t| t.stage == ToolStage::Preparing)));

        tl.fold(&event_at("assistant/message", 1300, json!({
            "turn": 1,
            "step": 1,
            "message": {
                "id": "m-settled-1",
                "content": [
                    { "type": "reasoning", "text": "Think" },
                    { "type": "text", "text": "Ans" },
                    { "type": "tool-call", "id": "call-live-1", "name": "read", "arguments": "{\"file_path\":\"a.rs\"}" }
                ]
            }
        })));
        assert_eq!(tl.rows.iter().filter(|r| r.kind == RowKind::Assistant).count(), 1);
        assert!(tl.rows.iter().all(|r| !r.streaming));
        let asst_traj = tl.trajectory.iter().find(|t| t.kind == TrajKind::Assistant).unwrap();
        assert_eq!(asst_traj.ttft_ms, Some(80));
    }

    #[test]
    fn settled_assistant_message_extracts_ttft_from_compact_stream() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("step/start", 2000, json!({ "turn": 1, "step": 1 })));
        tl.fold(&event_at("assistant/message", 2500, json!({
            "turn": 1,
            "step": 1,
            "stream": [
                { "type": "reasoning-chunks", "time0": 2120, "index": 0, "dt": [30], "texts": ["", "a"] },
                { "type": "text-chunks", "time0": 2300, "index": 1, "dt": [], "texts": ["hi"] }
            ],
            "message": {
                "id": "m-compact-1",
                "content": [
                    { "type": "reasoning", "text": "a" },
                    { "type": "text", "text": "hi" }
                ]
            }
        })));
        let asst_traj = tl.trajectory.iter().find(|t| t.kind == TrajKind::Assistant).unwrap();
        assert_eq!(asst_traj.ttft_ms, Some(150));
    }

    #[test]
    fn request_header_parses_nested_config_and_tools() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("request/header", 500, json!({
            "header": {
                "config": {
                    "provider": "openai",
                    "model": "gpt-6",
                    "reasoningEffort": "high"
                },
                "tools": [{ "name": "bash" }]
            },
            "reason": "initial"
        })));
        assert_eq!(tl.model_spec.as_deref(), Some("openai/gpt-6"));
        assert_eq!(tl.model_effort.as_deref(), Some("high"));
        let req = tl.trajectory.iter().find(|t| t.kind == TrajKind::Request).unwrap();
        assert_eq!(req.provider, "openai");
        assert_eq!(req.model, "gpt-6");
        assert!(req.tools_json.contains("\"bash\""));
    }

    #[test]
    fn user_and_assistant_attachments_parse_nested_attachment_and_read_image() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("user/message", 1000, json!({
            "source": { "kind": "user" },
            "message": {
                "content": [
                    {
                        "type": "image",
                        "attachment": { "attachmentId": "att-u1", "name": "shot.png", "mediaType": "image/png", "bytes": 4096 }
                    },
                    { "type": "text", "text": "look" }
                ]
            }
        })));
        let urow = tl.rows.iter().find(|r| r.kind == RowKind::User).unwrap();
        assert_eq!(urow.attachments[0].attachment_id.as_deref(), Some("att-u1"));
        assert_eq!(urow.attachments[0].size, 4096);

        tl.fold(&event_at("assistant/message", 1100, json!({
            "turn": 1,
            "step": 1,
            "message": {
                "id": "m-img-1",
                "content": [
                    { "type": "text", "text": "Generated:" },
                    { "type": "image", "attachment": { "attachmentId": "att-a1", "name": "chart.png", "mediaType": "image/png", "bytes": 2048 } },
                    { "type": "tool-call", "id": "call-img", "name": "read_image", "arguments": "{\"path\":\"x.png\"}" },
                    { "type": "tool-call", "id": "call-sh", "name": "bash", "arguments": "{\"command\":\"false\"}" }
                ]
            }
        })));
        let arow = tl.rows.iter().find(|r| r.kind == RowKind::Assistant).unwrap();
        assert_eq!(arow.attachments.len(), 1);
        assert_eq!(arow.attachments[0].attachment_id.as_deref(), Some("att-a1"));

        tl.fold(&event_at("tool/result", 1200, json!({
            "meta": { "kind": "image", "width": 100 },
            "message": {
                "toolCallId": "call-img",
                "isError": false,
                "content": [
                    { "type": "text", "text": "ok" },
                    { "type": "image", "attachment": { "attachmentId": "att-r1", "name": "x.png", "mediaType": "image/png", "bytes": 123 } }
                ]
            }
        })));
        let img_tool = tl.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "call-img")).unwrap();
        let iti = img_tool.tool.as_ref().unwrap();
        assert_eq!(iti.result_images.len(), 1);
        assert_eq!(iti.result_images[0].attachment_id.as_deref(), Some("att-r1"));
        assert_eq!(iti.result_meta.as_ref().and_then(|m| m.get("width")).and_then(Value::as_u64), Some(100));

        tl.fold(&event_at("tool/result", 1250, json!({
            "error": { "code": "NONZERO_EXIT" },
            "message": {
                "toolCallId": "call-sh",
                "isError": false,
                "content": [{ "type": "text", "text": "err\n[exit code: 2]" }]
            }
        })));
        let sh_row = tl.rows.iter().find(|r| r.tool.as_ref().is_some_and(|t| t.call_id == "call-sh")).unwrap();
        assert_eq!(sh_row.kind, RowKind::Error);
        assert_eq!(sh_row.tool.as_ref().unwrap().stage, ToolStage::Error);
    }

    #[test]
    fn turn_trigger_and_compaction_shadowed_seqs_real_wire() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("user/message", 100, json!({
            "source": { "kind": "subagent-settled" },
            "content": [{ "type": "text", "text": "Subagent done" }]
        })));
        assert!(tl.rows.iter().any(|r| r.kind == RowKind::Trigger && r.source_kind == "subagent-settled"));

        tl.fold(&event_at("compaction/summary", 200, json!({
            "id": "c-real",
            "shadowedTokenCount": 9000,
            "shadowedSeqs": [1, 2, 3, 4, 5],
            "summary": [{ "type": "text", "text": "Compacted five items" }]
        })));
        let cmp = tl.rows.last().unwrap().compaction.as_ref().unwrap();
        assert_eq!(cmp.shadowed_items, 5);
    }

    #[test]
    fn wave11_non_surface_and_job_events_do_not_leak_logs() {
        let mut tl = Timeline::default();
        for (idx, (ty, data)) in [
            ("job/registered", json!({ "jobId": "pwsh-1", "kind": "pwsh", "label": "py" })),
            ("job/settled", json!({ "jobId": "pwsh-1", "kind": "pwsh" })),
            ("developer/message", json!({ "content": [{ "type": "text", "text": "ctx" }] })),
            ("compaction/prune", json!({ "count": 3 })),
            ("feedback/record", json!({ "id": "f1" })),
            ("hook/invoked", json!({ "hook": "pre-turn" })),
            ("hook/result", json!({ "ok": true })),
            ("image/offload", json!({ "id": "img-1" })),
            ("schedule/change", json!({ "id": "sch-1" })),
            ("subagent/model-selection-policy", json!({ "policy": "inherit" })),
            ("team/member", json!({ "id": "tm-1" })),
            ("team/task", json!({ "id": "tt-1" })),
            ("web/deepseek-search-llm-request", json!({ "q": "foo" })),
            ("working-directory/change", json!({ "cwd": "C:\\temp" })),
            ("assistant/attempt", json!({ "stream": [{ "type": "text-delta", "delta": "hi" }] })),
            ("user/message", json!({ "surfaceOp": "replace", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "dup" }] })),
            ("future/unknown-telemetry-error", json!({ "detail": "raw json" })),
        ]
        .into_iter()
        .enumerate()
        {
            tl.fold(&event_at(ty, 1000 + idx as u64, data));
        }
        assert!(
            tl.rows.is_empty(),
            "non-surface events must not leak rows into timeline: {:?}",
            tl.rows.iter().map(|r| (&r.kind, &r.text)).collect::<Vec<_>>()
        );

        tl.fold(&event_at("llm/retry", 2000, json!({ "turn": 1, "retry": 1, "delayMs": 500, "message": "rate limit" })));
        assert_eq!(tl.rows.len(), 1);
        tl.fold(&event_at("llm/retry-started", 2001, json!({ "turn": 1, "retry": 1 })));
        assert_eq!(tl.rows.len(), 1);
        assert_eq!(tl.rows[0].retry.as_ref().unwrap().state, "started");
    }

    #[test]
    fn wave11_workspace_changes_deduplicates_per_turn() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("workspace/changes", 100, json!({ "turn": 3, "total": 2 })));
        assert_eq!(tl.rows.len(), 1);
        assert_eq!(tl.rows[0].text, "文件变更（2 个文件）");
        tl.fold(&event_at("workspace/changes", 200, json!({ "turn": 3, "total": 5 })));
        assert_eq!(tl.rows.len(), 1, "same turn should update ChangedFiles row in place");
        assert_eq!(tl.rows[0].text, "文件变更（5 个文件）");
        tl.fold(&event_at("workspace/changes", 300, json!({ "turn": 4, "total": 1 })));
        assert_eq!(tl.rows.len(), 2, "different turn pushes a second ChangedFiles row");
    }

    #[test]
    fn turn_end_aborted_clears_streaming_and_settles_running_tools() {
        let mut tl = Timeline::default();
        tl.fold(&event_at("turn/start", 100, json!({ "turn": 1 })));
        tl.fold(&event_at("step/start", 105, json!({ "turn": 1, "step": 1 })));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": { "type": "start", "attemptId": "att-1", "turn": 1, "step": 1 }
        }));
        tl.fold(&json!({
            "type": "assistant-stream",
            "frame": {
                "type": "chunk",
                "attemptId": "att-1",
                "time": 110,
                "chunk": { "type": "reasoning-delta", "index": 0, "text": "Think" }
            }
        }));
        tl.fold(&event_at(
            "tool/call",
            120,
            json!({
                "turn": 1,
                "step": 1,
                "callId": "call-1",
                "name": "bash",
                "arguments": "{\"command\":\"sleep 10\"}"
            }),
        ));
        assert!(tl.rows.iter().any(|r| r.streaming));
        assert!(tl
            .rows
            .iter()
            .any(|r| r.tool.as_ref().is_some_and(|t| t.stage == ToolStage::Running)));

        tl.fold(&event_at(
            "turn/end",
            150,
            json!({ "turn": 1, "reason": { "kind": "aborted" } }),
        ));
        assert!(tl.active_turn.is_none());
        assert!(tl.rows.iter().all(|r| !r.streaming));
        let tool_row = tl.rows.iter().find(|r| r.tool.is_some()).unwrap();
        assert_eq!(tool_row.tool.as_ref().unwrap().stage, ToolStage::Error);
    }
}
