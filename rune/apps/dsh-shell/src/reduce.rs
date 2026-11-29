//! reduce：session/follow 流帧 → 时间线行，数据驱动。
//! 形状实证（真实 home 157KB snapshot + live 流）：
//! - snapshot = { type, header, cursor, records[], hasMore, projections }
//!   records 每项与增量帧同形：{ type:"event", event:{ type, seq, time, data } }
//! - user/message:      data.content = [{type:"text",text}]，data.role="user"
//! - assistant/message: data.{turn,step,message:{content:[{type:reasoning|text|tool-call,…}]}}
//!   每个 step 一条完整消息；同 (turn,step) 重发时**替换**而非追加（流式增长语义）
//! - system/message:    data.message.content = [{type:"text",text}]
//! - tool/call:         data.{turn,step,callId,name,arguments(JSON 字符串)}
//! - tool/result:       data.message.{content:[{type,text}],isError}
//! - turn/start {turn}  turn/end {turn,reason:{kind}}  step/start|end {turn,step}
//! - session/title:     data.title 或 projections.values.title（snapshot）

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    User,
    Assistant,
    Reasoning,
    System,
    Tool,
    Error,
    Boundary,
    Log,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub kind: RowKind,
    pub text: String,
}

impl Row {
    pub fn new(kind: RowKind, text: impl Into<String>) -> Row {
        Row { kind, text: text.into() }
    }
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
    pub title: String,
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

fn compact(v: &Value, max: usize) -> String {
    let s = if v.is_string() { v.as_str().unwrap_or("").to_string() } else { v.to_string() };
    if s.len() <= max { s } else { format!("{}…", &s[..max]) }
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
    pub fn clear(&mut self) {
        self.rows.clear();
        self.open_step = None;
        self.seen_once.clear();
        self.seen_tool_calls.clear();
        self.title.clear();
    }

    fn push(&mut self, kind: RowKind, text: impl Into<String>) {
        self.rows.push(Row::new(kind, text));
    }

    fn log_once(&mut self, key: String, text: String) {
        if self.seen_once.insert(key) {
            self.rows.push(Row::new(RowKind::Log, text));
        }
    }

    fn close_step(&mut self) {
        self.open_step = None;
    }

    /// session/follow item 帧的内层 value（`{type:"snapshot"|"event",…}`）。
    pub fn fold(&mut self, value: &Value) {
        let ty = value.get("type").and_then(Value::as_str).unwrap_or("?");
        match ty {
            "snapshot" => self.fold_snapshot(value),
            "event" => self.fold_record(value),
            other => self.log_once(
                format!("frame:{other}"),
                format!("未知帧类型 {other}: {}", compact(value, 160)),
            ),
        }
    }

    /// 单条 `{type:"event",event:{…}}` 记录（增量帧与 snapshot.records 项同形）。
    fn fold_record(&mut self, record: &Value) {
        let ev = &record["event"];
        let ety = ev.get("type").and_then(Value::as_str).unwrap_or("?");
        let data = ev.get("data").cloned().unwrap_or(Value::Null);
        let seq = ev.get("seq").and_then(Value::as_u64).unwrap_or(0);
        self.fold_event(ety, &data, seq);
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
        for r in records {
            self.fold_record(r);
        }
        if value.get("hasMore").and_then(Value::as_bool) == Some(true) {
            self.push(RowKind::Log, "（历史还有更早的页，hasMore=true — 切片未实现分页）");
        }
    }

    fn fold_event(&mut self, ety: &str, data: &Value, seq: u64) {
        match ety {
            "user/message" => {
                self.close_step();
                // source.kind 实证：user（真人，带 rpcId）/ runtime-context / skill-catalog。
                // 后两种是 host 注入的上下文，不是用户打字——落成一次性日志行。
                let kind = data
                    .get("source")
                    .and_then(|s| s.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("user");
                let text = blocks_text(data.get("content"), "text");
                let text = if text.is_empty() { compact(data, 200) } else { text };
                if kind == "user" {
                    self.push(RowKind::User, text);
                } else {
                    self.log_once(
                        format!("user/message:{kind}"),
                        format!("（host 注入 {kind} 上下文，{} 字符，不渲染全文）", text.len()),
                    );
                }
            }
            "system/message" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let text = blocks_text(msg.get("content"), "text");
                // 系统提示词每条都几千字符且各会话雷同：折叠成日志行。
                if !text.is_empty() {
                    self.log_once(
                        "system/message".to_string(),
                        format!("（系统提示词，{} 字符，不渲染全文）", text.len()),
                    );
                }
            }
            "assistant/message" => self.fold_assistant(data),
            "tool/call" => {
                self.close_step();
                let call_id = data.get("callId").and_then(Value::as_str).unwrap_or("");
                // 与 assistant/message 的 tool-call 块同 id 重复（实证）：已渲染则跳过。
                if !call_id.is_empty() && self.seen_tool_calls.contains(call_id) {
                    return;
                }
                if !call_id.is_empty() {
                    self.seen_tool_calls.insert(call_id.to_string());
                }
                let name = data.get("name").and_then(Value::as_str).unwrap_or("?");
                let args = data
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.push(RowKind::Tool, format!("→ {name}  {}", args_brief(args)));
            }
            "tool/result" => {
                self.close_step();
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                let is_error = msg.get("isError").and_then(Value::as_bool) == Some(true);
                let text = blocks_text(msg.get("content"), "text");
                let brief = compact(&Value::String(text), 160);
                if is_error {
                    self.push(RowKind::Error, format!("工具错误: {brief}"));
                } else {
                    self.push(RowKind::Tool, format!("← {brief}"));
                }
            }
            "turn/start" => {
                self.close_step();
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                self.push(RowKind::Boundary, format!("turn {turn} 开始"));
            }
            "turn/end" => {
                self.close_step();
                let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                let reason = data
                    .get("reason")
                    .and_then(|r| r.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                // 实证：reason.kind == "error" 时带 reason.error.{message,code}。
                if reason == "error" {
                    let msg = data
                        .get("reason")
                        .and_then(|r| r.get("error"))
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("未知错误");
                    self.push(RowKind::Error, format!("turn {turn} 失败: {msg}"));
                } else {
                    self.push(RowKind::Boundary, format!("turn {turn} 结束 · {reason}"));
                }
            }
            "assistant/attempt" => {
                // 实证（stepfun 报错 run）：data.stream = [{type:"chunk",time,chunk:{type,…}}]，
                // chunk.type 至少含 "finish"（reason.kind = error|completed…）。
                // 是否逐步重发未知——按增量 chunk 逐条抠文本，finish 错误落 Error 行。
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
            "step/start" | "step/end" => {
                // 太碎，不渲染（turn 边界已经够读）；留一行便于排查时对照 seq。
                self.log_once(
                    format!("{ety}-note"),
                    format!("（{ety} 事件存在，切片不逐条渲染；seq {seq}）"),
                );
            }
            "session/title" => {
                if let Some(t) = data.get("title").and_then(Value::as_str).or_else(|| data.as_str()) {
                    self.title = t.to_string();
                }
            }
            "session/title-llm-request" => {}
            "permission/preset" | "sandbox/mode" | "approval/policy" | "request/header"
            | "request/context" | "session-log-deepseek/delivery-accepted" | "session/end-seed"
            | "agent/inbox/spliced" | "workspace/changes" | "snapshot" => {
                self.log_once(ety.to_string(), format!("{ety}: {}", compact(data, 140)));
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

    /// assistant/message：同一 (turn,step) 重发整段替换；新 step 追加。
    /// content 分块：reasoning → Reasoning 行，text → Assistant 行，tool-call → Tool 行。
    fn fold_assistant(&mut self, data: &Value) {
        let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(0);
        let step = data.get("step").and_then(Value::as_u64).unwrap_or(0);
        let content = data.get("message").and_then(|m| m.get("content"));

        // 组装这一 step 的渲染行：按 content 块的原始顺序（实证 [text, tool-call]）。
        let mut out: Vec<Row> = Vec::new();
        if let Some(Value::Array(blocks)) = content {
            for b in blocks {
                let ty = b.get("type").and_then(Value::as_str).unwrap_or("");
                match ty {
                    "text" => {
                        if let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            out.push(Row::new(RowKind::Assistant, t));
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
                        let id = b
                            .get("id")
                            .or_else(|| b.get("callId"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if !id.is_empty() {
                            self.seen_tool_calls.insert(id.to_string());
                        }
                        let name = b.get("name").and_then(Value::as_str).unwrap_or("?");
                        let args = b
                            .get("arguments")
                            .or_else(|| b.get("args"))
                            .map(|a| if a.is_string() { a.as_str().unwrap_or("").to_string() } else { a.to_string() })
                            .unwrap_or_default();
                        out.push(Row::new(RowKind::Tool, format!("→ {name}  {}", args_brief(&args))));
                    }
                    _ => {}
                }
            }
        }
        if out.is_empty() {
            return;
        }

        match self.open_step {
            Some((t, s, start, end)) if t == turn && s == step => {
                // 同 step 重发：整段替换 [start,end)。
                let n = out.len();
                self.rows.splice(start..end, out);
                self.open_step = Some((turn, step, start, start + n));
            }
            _ => {
                let start = self.rows.len();
                self.rows.extend(out);
                self.open_step = Some((turn, step, start, self.rows.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert_eq!(kinds(&tl).iter().filter(|k| **k == RowKind::Boundary).count(), 2);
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
}
