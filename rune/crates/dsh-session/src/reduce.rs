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
    /// tool-call arguments 原文（JSON 字符串，截断大写注）。
    pub args_full: String,
    /// (result 全文, is_error)；None = 结果未达。
    pub result_full: Option<(String, bool)>,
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
}

impl Row {
    pub fn new(kind: RowKind, text: impl Into<String>) -> Row {
        Row { id: 0, kind, text: text.into(), approval: None, tool: None, message_id: None, seq: None, time: None, usage_input: None, turn_dur: None }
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
    /// callId → (结果摘要, is_error)：结果先存表，行重建（同 step 替换）时带出，
    /// 这样合并不因 assistant 重发丢失。
    tool_results: std::collections::BTreeMap<String, (String, bool, String)>,
    /// token 用量：(turn,step) → (uncached_input, output, cache_read, cache_write)。
    /// host token-meter 同构——usage 按 step 替换式累计（同 step 重发覆盖，
    /// 跨 step 求和）；assistant/message 的 data.usage 直取（usageOf 实证路径）。
    usage_steps: std::collections::BTreeMap<(u64, u64), (u64, u64, u64, u64)>,
    reasoning_steps: std::collections::BTreeMap<(u64, u64), u64>,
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
    /// 多次交付取最新描述）；turn/callId 是溯源信息，UI v1 不呈示。
    pub deliverables: Vec<(String, String)>,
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
        let mut hit = 0u64;
        let mut total = 0u64;
        for &(i, _, cr, cw) in self.usage_steps.values() {
            hit += cr;
            total += i + cr + cw;
        }
        if total == 0 { 0.0 } else { hit as f64 / total as f64 }
    }

    pub fn token_usage(&self) -> (u64, u64) {
        let mut inp = 0u64;
        let mut out = 0u64;
        for &(i, o, cr, cw) in self.usage_steps.values() {
            inp += i + cr + cw;
            out += o;
        }
        (inp, out)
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
        self.usage_steps.clear();
        self.reasoning_steps.clear();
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
        self.inbox_next_turn.clear();
        self.inbox_next_step.clear();
        self.todos.clear();
        self.deliverables.clear();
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
                if let Some(p) = v.get("preset").and_then(Value::as_str) {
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

    fn log_once(&mut self, key: String, text: String) {
        if self.seen_once.insert(key) {
            self.push(RowKind::Log, text);
        }
    }

    fn close_step(&mut self) {
        self.open_step = None;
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
            "projection" => {
                if let (Some(k), Some(val)) = (
                    value.get("key").and_then(Value::as_str),
                    value.get("value"),
                ) {
                    self.apply_projection_value(k, val);
                }
            }
            other => self.log_once(
                format!("frame:{other}"),
                format!("未知帧类型 {other}: {}", compact(value, 160)),
            ),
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
        if let Some(ss) = value
            .get("projections")
            .and_then(|p| p.get("values"))
            .and_then(|v| v.get("sessionStats"))
        {
            self.apply_projection_value("sessionStats", ss);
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
        // 子行全部重发主时间线的 id（保持全局唯一稳定）。
        for row in &mut sub.rows {
            row.id = self.alloc_id();
        }
        let n = sub.rows.len();
        // 状态归并：工具结果/调用去重表、一次性日志键、审批 outcome 暂存。
        self.seen_tool_calls.extend(sub.seen_tool_calls.iter().cloned());
        self.seen_once.extend(sub.seen_once.iter().cloned());
        for (k, v) in sub.tool_results {
            self.tool_results.entry(k).or_insert(v);
        }
        for (k, v) in sub.decided_outcomes {
            self.decided_outcomes.entry(k).or_insert(v);
        }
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
                self.close_step();
                self.working = None;
                // source.kind 实证：user（真人，带 rpcId）/ runtime-context / skill-catalog。
                // 后两种是 host 注入的上下文，不是用户打字——落成一次性日志行。
                let kind = data
                    .get("source")
                    .and_then(|s| s.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("user");
                let text = blocks_text(data.get("content"), "text");
                let mut text = if text.is_empty() { compact(data, 200) } else { text };
                // 图片附件计数标注：image 块不进 text（blocks_text 只挑文本类），
                // 用户必须看见自己发出去的图——时间线是唯一回显面。
                let n_images = data
                    .get("content")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("image")).count())
                    .unwrap_or(0);
                if n_images > 0 {
                    text = format!("{text}
[{} 张图片]", n_images);
                }
                if kind == "user" {
                    self.push(RowKind::User, text);
                    if time > 0 {
                        if let Some(last) = self.rows.last_mut() {
                            last.time = Some(time);
                        }
                    }
                } else if kind == "goal" {
                    if let Some(round) = data
                        .get("source")
                        .and_then(|s| s.get("round"))
                        .and_then(Value::as_u64)
                        && let Some(g) = self.goal.as_mut()
                    {
                        g.rounds_started = round;
                    }
                }
                // host 注入上下文（runtime-context/skill-catalog/time-context）：
                // 官方 GUI 从不渲染——视觉噪声；capture 帧留档即开发排查面。
            }
            "system/message" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let _text = blocks_text(msg.get("content"), "text");
                // 系统提示词：官方 GUI 从不渲染——capture 帧留档即排查面。
            }
            "assistant/message" => self.fold_assistant(data, seq, time),
            "tool/call" => {
                self.close_step();
                let call_id = data.get("callId").and_then(Value::as_str).unwrap_or("");
                let name = data.get("name").and_then(Value::as_str).unwrap_or("?");
                self.working = Some(Working::Tool {
                    turn: data.get("turn").and_then(Value::as_u64).unwrap_or(0),
                    step: data.get("step").and_then(Value::as_u64).unwrap_or(0),
                    name: name.to_string(),
                });
                // 与 assistant/message 的 tool-call 块同 id 重复（实证）：已渲染则跳过。
                if !call_id.is_empty() && self.seen_tool_calls.contains(call_id) {
                    return;
                }
                let args = data
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.push_tool_row(call_id, name, args);
            }
            "tool/result" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let is_error = msg.get("isError").and_then(Value::as_bool) == Some(true);
                let text = blocks_text(msg.get("content"), "text");
                let brief = compact(&Value::String(text.clone()), 160);
                // 实证：关联 id 在 message.toolCallId（source.callId 同值）。
                let call_id = msg
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .or_else(|| msg.get("source").and_then(|s| s.get("callId")).and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();
                if !call_id.is_empty() {
                    let full = cap_full(&text);
                    self.tool_results.insert(call_id.clone(), (brief.clone(), is_error, full.clone()));
                    // 已有渲染行则原位合并（行文本重算，id 不变——view 不重挂）。
                    if let Some(row_id) = self.tool_rows.get(&call_id).copied() {
                        if let Some(row) = self.rows.iter_mut().find(|r| r.id == row_id) {
                            row.text = Self::tool_row_text(&row.text, &brief, is_error);
                            row.kind = if is_error { RowKind::Error } else { RowKind::Tool };
                            if let Some(ti) = row.tool.as_mut() {
                                ti.result_full = Some((full, is_error));
                            }
                        }
                        return;
                    }
                }
                // 无对应调用行（如调用行在上层窗口之外）：独立结果行兜底。
                if is_error {
                    self.push(RowKind::Error, format!("工具错误: {brief}"));
                } else {
                    self.push(RowKind::Tool, format!("← {brief}"));
                }
            }
            "turn/start" => {
                self.close_step();
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                if time > 0 {
                    self.turn_starts.insert(turn, time);
                }
                // 开始标记不落行——官方无此物；完成徽章（turn/end）独载时长。
            }
            "turn/end" => {
                self.close_step();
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
                let reason = data
                    .get("reason")
                    .and_then(|r| r.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                // 实证：reason.kind == "error" 时带 reason.error.{message,code}；
                // "aborted" 时嵌套 reason.reason.kind = "user"（用户取消，cancel-probe 捕获）。
                if reason == "error" {
                    let msg = data
                        .get("reason")
                        .and_then(|r| r.get("error"))
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("未知错误");
                    self.push(RowKind::Error, format!("turn {turn} 失败: {msg}"));
                } else if reason == "aborted" {
                    self.push(RowKind::Boundary, format!("turn {turn} 已中止"));
                    if let Some(row) = self.rows.last_mut() {
                        row.time = if time > 0 { Some(time) } else { None };
                    }
                } else {
                    // 时长后缀（官方「Completed in 3s」等价面）——start 缺失
                    //（跨页快照）则不显；<1s  granularity 抹平为 1s 防抖。
                    if let Some(ms) = dur {
                        let out_total: u64 = self
                            .usage_steps
                            .iter()
                            .filter(|((t, _), _)| *t == turn)
                            .map(|(_, v)| v.1)
                            .sum();
                        let secs = ms as f64 / 1000.0;
                        if out_total > 0 && secs > 0.5 {
                            self.last_rate = Some(out_total as f64 / secs);
                        }
                    }
                    let suffix = dur.map(|ms| {
                        let secs = ms / 1000;
                        if secs >= 60 {
                            format!("，用时 {} 分 {} 秒", secs / 60, secs % 60)
                        } else {
                            format!("，用时 {} 秒", secs.max(1))
                        }
                    }).unwrap_or_default();
                    // 官方形态：「已完成，用时 3 秒」——turn/原因细节不出现。
                    let head = if reason == "completed" { "已完成" } else { "已结束" };
                    self.push(RowKind::Boundary, format!("{head}{suffix}"));
                    if let Some(row) = self.rows.last_mut() {
                        row.time = if time > 0 { Some(time) } else { None };
                        row.turn_dur = dur;
                    }
                }
            }
            "approval/asked" => {
                self.close_step();
                let id = data.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let tool_name = data.get("toolName").and_then(Value::as_str).unwrap_or("?").to_string();
                let call_id = data.get("callId").and_then(Value::as_str).map(str::to_string);
                let reason = data.get("reason").and_then(Value::as_str).unwrap_or("").to_string();
                // decided 可能先折叠（跨页边界）：取回暂存 outcome。
                let outcome = self.decided_outcomes.remove(&id);
                let row_id = self.alloc_id();
                let info = ApprovalInfo { approval_id: id, tool_name, call_id, reason, outcome };
                self.rows.push(Row {
                    id: row_id,
                    kind: RowKind::Approval,
                    text: String::new(),
                    approval: Some(Box::new(info)),
                    tool: None,
                    message_id: None,
                    seq: None,
                    time: None,
                    turn_dur: None,
                    usage_input: None,
                });
            }
            "approval/decided" => {
                self.close_step();
                let id = data.get("id").and_then(Value::as_str).unwrap_or("");
                let outcome = data.get("outcome").and_then(Value::as_str).unwrap_or("?").to_string();
                let mut resolved = false;
                for row in &mut self.rows {
                    if row.kind == RowKind::Approval
                        && let Some(info) = row.approval.as_mut()
                        && info.approval_id == id
                    {
                        info.outcome = Some(outcome.clone());
                        resolved = true;
                        break;
                    }
                }
                if !resolved {
                    // asked 还没折叠（跨页或竞态）：暂存，asked 到达时取回。
                    self.decided_outcomes.insert(id.to_string(), outcome);
                }
            }
            "assistant/attempt" => {
                // 形状实证 + host 源码核对（dsh-agent-loop/lib/index.js ~1101、
                // dsh-agent-preset-registry SessionEventMap 类型声明）：
                // - data = {turn, step, stream: AssistantStreamRecord[]}——**没有 message 键**。
                // - 只在失败路径落账：流异常、finish.kind == error|aborted 时；
                //   成功路径永远是 assistant/message（interrupted:true 的部分内容也走
                //   assistant/message）——"成功形状未知"实为不存在。
                // - 实证变体一（2026-11-29 cancel-probe 捕获）：prompt 后 1.5s 取消——
                //   内容未到时中止，`{turn:1,step:1,stream:[]}` 空流；伴随
                //   turn/end reason={kind:"aborted",reason:{kind:"user"}}（双层嵌套）。
                // - 实证变体二（wire-facts provider 失败 run）：stream 含 finish/error chunk，
                //   chunk.type 至少含 "finish"（reason.failure.{message,code}）。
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
                                }
                            }
                            other => {
                                self.log_once(
                                    format!("chunk:{other}"),
                                    format!("assistant/attempt chunk {other}: {}", compact(&chunk, 140)),
                                );
                            }
                        }
                    }
                } else {
                    self.log_once(
                        "assistant/attempt".to_string(),
                        format!("assistant/attempt（无 stream 数组）: {}", compact(data, 140)),
                    );
                }
            }
            "step/start" => {
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
                self.working = Some(Working::Generating { turn, step });
            }
            "step/end" => {
                self.working = None;
                self.step_count += 1;
            }
            "session/title" => {
                if let Some(t) = data.get("title").and_then(Value::as_str).or_else(|| data.as_str()) {
                    self.title = t.to_string();
                }
            }
            "session/title-llm-request" => {}
            // request/context：上下文窗口是结构化数据（标题栏占用百分比的数据源），
            // 落成 JSON 日志行是噪声——拔出 catch-all 专用折叠。
            "request/context" => {
                if let Some(cw) = data.get("contextWindow").and_then(Value::as_u64) {
                    self.context_window = cw;
                }
            }
            // 机械会话配置事件：静默折叠。round-2 时代它们落日志行做协议透明度，
            // 但它们是每会话恒定的静态事实（权限/沙箱/审批策略/请求头），捕获文件
            // 才是调试真相源——时间线里 7-8 行灰字噪声挤占对话主体。
            // 注意必须显式静默而非删臂——删了会落进 other 兜底重新成日志行。
            "request/header" | "session-log-deepseek/delivery-accepted" | "session/end-seed"
            | "workspace/changes" | "snapshot" => {}
            // 权限/审批策略：会话开端的静态事实静默建基线，mid-session 变更是
            // 斜杠命令（/permission）的生效反馈——值变化才落行。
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
            // agent preset 切换生效反馈（agentPresets/select 的回声）——同 permission 基线语义。
            "agent-preset/selected" => {
                let v = data.get("agentPreset").and_then(Value::as_str).unwrap_or("");
                if !v.is_empty() {
                    if self.agent_preset.as_deref() != Some(v) && self.agent_preset.is_some() {
                        self.push(RowKind::Log, format!("agent 预设已切换: {v}"));
                    }
                    self.agent_preset = Some(v.to_string());
                }
            }
            // compaction 机械边界静默——summary 才是信息量载体（shadowedTokenCount + 摘要文本）。
            "compaction/start" | "compaction/end" => {}
                        "deliverables/presented" => {
                // files:[{path,description?}]——path 去重后写覆盖（同文件多次交付
                // 取最新）；schema 实证于 dsh-tool-present（tools/result 非错误才落）。
                if let Some(files) = data.get("files").and_then(Value::as_array) {
                    for f in files {
                        let path = f.get("path").and_then(Value::as_str).unwrap_or("").trim().to_string();
                        if path.is_empty() {
                            continue;
                        }
                        let desc = f.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                        match self.deliverables.iter_mut().find(|(p, _)| *p == path) {
                            Some(entry) => entry.1 = desc,
                            None => self.deliverables.push((path, desc)),
                        }
                    }
                }
            }
"compaction/summary" => {
                // 上下文压缩是重要会话时刻：N tokens 被折叠为摘要——用户需要知道
                // 上文不再是原文。schema 实证：shadowedTokenCount/summary(ContentBlock[])。
                let tokens = data.get("shadowedTokenCount").and_then(Value::as_u64).unwrap_or(0);
                let summary_text = blocks_text(data.get("summary"), "text");
                let first_line = summary_text.lines().next().unwrap_or("");
                let brief = compact(&Value::String(first_line.to_string()), 100);
                if brief.is_empty() {
                    self.push(RowKind::Log, format!("上下文压缩：{tokens} tokens 已折叠为摘要"));
                } else {
                    self.push(RowKind::Log, format!("上下文压缩：{tokens} tokens 折叠——{brief}"));
                }
            }
            "todo/write" => {
                // 全量重写语义：data.todos 是当前完整清单（非增量补丁）——整体替换。
                // 不落行：todos 是状态而非事件，UI 常驻条渲染（与 inbox 同哲学）。
                if let Some(tv) = data.get("todos") {
                    self.todos = parse_todos(tv);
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
                // 登记名称供 done 配对；执行行本身静默——done 是唯一反馈行。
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
                if kind == "error" {
                    self.push(RowKind::Error, format!("/{name} 失败: {text}"));
                } else if text.is_empty() {
                    self.push(RowKind::Log, format!("/{name} ✓"));
                } else {
                    self.push(RowKind::Log, format!("/{name}: {text}"));
                }
            }
            "agent/inbox/spliced" => {
                // 队列可见性的数据源：splice 三段式重放（host 投影同构——
                // data = {target, start, removedCount?, inserted[]}，
                // 等价 JS toSpliced(start, removedCount, ...inserted)）。
                // 界外钳制而非 panic：显示逻辑对漂移宽容，capture 才是调试真相源。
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
                // data = {provider, model, reasoningEffort?}（host projection apply 同款读取）。
                let spec = data.get("provider").and_then(Value::as_str).and_then(|p| {
                    data.get("model").and_then(Value::as_str).map(|m| format!("{p}/{m}"))
                });
                if let Some(spec) = spec {
                    self.model_spec = Some(spec.clone());
                    self.model_effort = data.get("reasoningEffort").and_then(Value::as_str).map(str::to_string);
                    let _ = spec;
                }
            }
            other => {
                let streamy = other.contains("delta")
                    || other.contains("text")
                    || other.contains("token")
                    || other.contains("content")
                    || other.starts_with("assistant/");
                if streamy {
                    self.log_once(other.to_string(), format!("{other}(未识别流式): {}", compact(data, 140)));
                } else if other.contains("error") || other.contains("fail") {
                    self.push(RowKind::Error, format!("{other}: {}", compact(data, 200)));
                } else {
                    self.log_once(other.to_string(), format!("{other}: {}", compact(data, 140)));
                }
            }
        }
    }

    /// 工具调用行文本：调用行 + 可选结果行（合并展示）。
    /// `existing` 是行里已有文本（含工具名/参数），结果追加为第二行。
    fn tool_row_text(call_line: &str, result_brief: &str, is_error: bool) -> String {
        // 重算幂等：调用行可能已含旧结果——取第一行（调用行）重拼。
        let head = call_line.lines().next().unwrap_or(call_line);
        if result_brief.is_empty() {
            head.to_string()
        } else {
            let arrow = if is_error { "✗" } else { "←" };
            format!("{head}\n{arrow} {result_brief}")
        }
    }

    /// 渲染一行工具调用并登记全生命周期表（去重 + 结果合并 + 稳定 id）。
    fn push_tool_row(&mut self, call_id: &str, name: &str, args: &str) -> u64 {
        if !call_id.is_empty() {
            self.seen_tool_calls.insert(call_id.to_string());
        }
        let call_line = format!("→ {name}  {}", args_brief(args));
        // 结果可能先到（跨 step 重发存活于 tool_results）：直接带出合并态。
        let (text, is_error, prior) = match self.tool_results.get(call_id) {
            Some((brief, err, full)) => (Self::tool_row_text(&call_line, brief, *err), *err, Some((full.clone(), *err))),
            None => (call_line, false, None),
        };
        let tool = ToolRowInfo {
            call_id: call_id.to_string(),
            args_full: cap_full(args),
            result_full: prior,
        };
        let id = self.alloc_id();
        self.rows.push(Row {
            id,
            kind: if is_error { RowKind::Error } else { RowKind::Tool },
            text,
            approval: None,
            tool: Some(tool),
            message_id: None,
            seq: None,
            time: None,
            turn_dur: None,
            usage_input: None,
        });
        if !call_id.is_empty() {
            self.tool_rows.insert(call_id.to_string(), id);
        }
        id
    }

    /// assistant/message：同一 (turn,step) 重发整段替换；新 step 追加。
    /// content 分块：reasoning → Reasoning 行，text → Assistant 行，tool-call → Tool 行。
    fn fold_assistant(&mut self, data: &Value, seq: u64, time: u64) {
        let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
        let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
        // token 用量：data.usage 直取（host usageOf 实证首选路径）——按 (turn,step)
        // 替换式登记，同 step 流式重发覆盖而非累加（usage 本就是请求级累计值）。
        let mut usage_input: Option<u64> = None;
        if let Some(u) = data.get("usage") {
            let inp = u.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
            let out = u.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
            let cr = u.get("cacheReadTokens").and_then(Value::as_u64).unwrap_or(0);
            let cw = u.get("cacheWriteTokens").and_then(Value::as_u64).unwrap_or(0);
            let reas = u.get("reasoningTokens").and_then(Value::as_u64).unwrap_or(0);
            self.usage_steps.insert((turn, step), (inp, out, cr, cw));
            if reas > 0 {
                self.reasoning_steps.insert((turn, step), reas);
            }
            if inp > 0 {
                usage_input = Some(inp);
            }
        }
        let content = data.get("message").and_then(|m| m.get("content"));
        // messageFeedback 评价键：message.id 是 wire 实证稳定 uuid——同 step 流式
        // 重发 id 不变（块内容变、身份不变），替换路径下行的评价归属不漂。
        let msg_id = data
            .get("message")
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // 组装这一 step 的渲染行：按 content 块的原始顺序（实证 [text, tool-call]）。
        // 行 id 先置 0，替换/追加时统一分配（替换路径按位复用旧 id 保稳定）。
        let mut out: Vec<Row> = Vec::new();
        // (out 内位置, callId)：行落位后补登 tool_rows，tool/result 才能原位合并。
        let mut tool_regs: Vec<(usize, String)> = Vec::new();
        let mut has_tool_calls = false;
        let mut first_tool_name = String::new();
        if let Some(Value::Array(blocks)) = content {
            for b in blocks {
                let ty = b.get("type").and_then(Value::as_str).unwrap_or("");
                match ty {
                    "text" => {
                        if let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            let mut r = Row::new(RowKind::Assistant, t);
                            if !msg_id.is_empty() {
                                r.message_id = Some(msg_id.clone());
                            }
                            r.usage_input = usage_input;
                            r.seq = Some(seq);
                            if time > 0 {
                                r.time = Some(time);
                            }
                            out.push(r);
                        }
                    }
                    "reasoning" => {
                        if let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            out.push(Row::new(RowKind::Reasoning, t));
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
                        let call_line = format!("→ {name}  {}", args_brief(&args));
                        let (text, is_error, prior) = match self.tool_results.get(id_key) {
                            Some((brief, err, full)) => (Self::tool_row_text(&call_line, brief, *err), *err, Some((full.clone(), *err))),
                            None => (call_line, false, None),
                        };
                        let mut row = Row::new(if is_error { RowKind::Error } else { RowKind::Tool }, text);
                        row.tool = Some(ToolRowInfo {
                            call_id: id_key.to_string(),
                            args_full: cap_full(&args),
                            result_full: prior,
                        });
                        out.push(row);
                        if !id_key.is_empty() {
                            tool_regs.push((out.len() - 1, id_key.to_string()));
                        }
                    }
                    _ => {}
                }
            }
        }
        if out.is_empty() {
            return;
        }

        // 工作相位：assistant 消息到达，生成结束；有工具调用则转入执行相位。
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
                // 同 step 重发：整段替换 [start,end)，行 id 按位复用旧的（位数对齐），
                // 超出的新行分配新 id——key 稳定，元素不重挂。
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
        // 落位后补登 tool_rows：callId → 行 id，tool/result 到达时原位合并。
        // 替换路径行 id 按位复用，指向自然跟随；追加路径指向新 id。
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
        assert!(row.text.contains("看图说话"), "text kept: {}", row.text);
        assert!(row.text.contains("[1 张图片]"), "image annotated: {}", row.text);
    }

    #[test]
    fn user_message_image_only_not_empty() {
        let mut tl = Timeline::default();
        tl.fold(&event("user/message", json!({
            "source": {"kind": "user"},
            "content": [{"type": "image", "mediaType": "image/png", "data": "aXY="}]
        })));
        let row = tl.rows.iter().find(|r| matches!(r.kind, RowKind::User)).expect("user row");
        assert!(row.text.contains("[1 张图片]"), "image-only visible: {}", row.text);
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
        assert!(kinds(&tl).contains(&RowKind::User));
        // turn/start 不落行（官方无开始标记）——仅 turn/end 完成徽章一行。
        assert_eq!(kinds(&tl).iter().filter(|k| **k == RowKind::Boundary).count(), 1);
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
    fn unknown_events_log_once() {
        let mut tl = Timeline::default();
        for _ in 0..3 {
            tl.fold(&event("some/unknown-thing", json!({"x": 1})));
        }
        let logs: Vec<_> = tl.rows.iter().filter(|r| r.kind == RowKind::Log).collect();
        assert_eq!(logs.len(), 1, "未知类型每种只记一行");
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

}
