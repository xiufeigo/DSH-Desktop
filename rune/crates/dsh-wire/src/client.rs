//! 类型化客户端：port+cookie 持有者与各端点的薄包装。
//! 每个方法按契约组装 `{args:{request:{…}}}` payload（零参数端点 `{args:{}}`），
//! 结果 serde 反序列化为 [`crate::types`] 里的类型。全部阻塞式，无线程安全问题。
//!
//! payload 形状的实证细节见 `docs/upstream-sync/wire-facts.md`。

use crate::types::*;
use crate::{Result, WireError, rpc};
use serde::Serialize;
use serde_json::Value;
use std::fmt;

/// unary RPC 的类型化客户端。Clone 成本低（两个小型字符串）。
#[derive(Debug, Clone)]
pub struct Client {
    pub port: u16,
    pub cookie: String,
}

impl Client {
    pub fn new(port: u16, cookie: &str) -> Client {
        Client { port, cookie: cookie.to_string() }
    }

    /// 逃生舱：直接 unary RPC（等价自由函数 [`rpc`]）。
    pub fn rpc(&self, endpoint: &str, payload: Value) -> Result<Value> {
        rpc(self.port, &self.cookie, endpoint, payload)
    }

    /// 内部：`{args:{request:<body>}}` 包装 + 结果 serde 解析。
    fn call_typed<Req: Serialize, Res: serde::de::DeserializeOwned>(&self, endpoint: &str, request: &Req) -> Result<Res> {
        let payload = serde_json::json!({"args": {"request": request}});
        let value = self.rpc(endpoint, payload)?;
        serde_json::from_value(value).map_err(|e| WireError::Json(format!("{endpoint} result decode: {e}")))
    }

    // ---------- session 管理 ----------

    /// `session/rename`：返回 `{title, seq}`（seq 是重命名事件的序号）。
    pub fn session_rename(&self, session_id: &str, title: &str) -> Result<RenameResult> {
        self.call_typed("session/rename", &serde_json::json!({"sessionId": session_id, "title": title}))
    }

    /// `session/cancel`：中断进行中的 turn。返回是否受理（契约恒 true）。
    pub fn session_cancel(&self, session_id: &str) -> Result<bool> {
        let v = self.rpc("session/cancel", serde_json::json!({"args":{"request":{"sessionId": session_id}}}))?;
        Ok(v.get("accepted").and_then(Value::as_bool).unwrap_or(false))
    }

    /// `session/fork`：复制会话。`at_seq` 给定时从该序号处分叉（契约 optional）。
    pub fn session_fork(&self, session_id: &str, at_seq: Option<u64>) -> Result<ForkResult> {
        let mut req = serde_json::json!({"sessionId": session_id});
        if let Some(seq) = at_seq {
            req["atSeq"] = Value::from(seq);
        }
        self.call_typed("session/fork", &req)
    }

    /// `session/page`：会话历史分页。`through_seq` 必填（语义实证见 wire-facts）。
    pub fn session_page(&self, request: &PageRequest) -> Result<PageResult> {
        self.call_typed("session/page", request)
    }

    /// `session/search`：全文检索会话内容。
    pub fn session_search(&self, query: &str) -> Result<SearchResult> {
        self.call_typed("session/search", &serde_json::json!({"query": query}))
    }

    // ---------- 模型 ----------

    /// `session/modelCatalog`：零参数端点（payload `{args:{}}`，带 request 反而报错）。
    pub fn model_catalog(&self) -> Result<ModelCatalog> {
        let value = self.rpc("session/modelCatalog", serde_json::json!({"args":{}}))?;
        serde_json::from_value(value).map_err(|e| WireError::Json(format!("modelCatalog decode: {e}")))
    }

    /// `session/selectModel`：未配置/无适配器的 provider 报 `session/model-unavailable`。
    pub fn select_model(&self, session_id: &str, provider: &str, model: &str, reasoning_effort: Option<&str>) -> Result<SelectModelResult> {
        let mut req = serde_json::json!({"sessionId": session_id, "provider": provider, "model": model});
        if let Some(effort) = reasoning_effort {
            req["reasoningEffort"] = Value::String(effort.to_string());
        }
        self.call_typed("session/selectModel", &req)
    }

    // ---------- skills ----------

    /// `skills/list`：会话可见的技能清单（含路径、描述、何时用、模型可调用性）。
    pub fn skills_list(&self, session_id: &str) -> Result<SkillsResult> {
        self.call_typed("skills/list", &serde_json::json!({"sessionId": session_id}))
    }

    // ---------- workspace ----------

    /// `workspace/create`：按路径建/取 workspace（`created` 指示是否新建——幂等语义实证见 probe）。
    pub fn workspace_create(&self, path: &str) -> Result<WorkspaceCreateResult> {
        self.call_typed("workspace/create", &serde_json::json!({"path": path}))
    }

    pub fn workspace_rename(&self, workspace_id: &str, title: &str) -> Result<WorkspaceRenameResult> {
        self.call_typed("workspace/rename", &serde_json::json!({"workspaceId": workspace_id, "title": title}))
    }

    pub fn workspace_delete(&self, workspace_id: &str) -> Result<bool> {
        let v = self.rpc("workspace/delete", serde_json::json!({"args":{"request":{"workspaceId": workspace_id}}}))?;
        Ok(v.get("deleted").and_then(Value::as_bool).unwrap_or(false))
    }

    /// workspace/follow 流 payload：零参数端点 `{args:{}}`。
    /// **契约里没有 workspace/list——列表只能开 follow 流拿 baseline**（首帧即全量）。
    pub fn workspace_follow_payload() -> Value {
        serde_json::json!({"args":{}})
    }

    /// 解析 workspace/follow 流的 item 值为 [`WorkspaceEvent`]。
    pub fn parse_workspace_event(item_value: &Value) -> Result<WorkspaceEvent> {
        serde_json::from_value(item_value.clone()).map_err(|e| WireError::Json(format!("workspace event decode: {e}")))
    }

    // ---------- $events/result waterfall ----------

    /// `$events/result`：回答 waterfall 权限询问。
    /// 注意 payload 形状与常规端点不同——`{args:{clientId,eventId,outcome}}`，
    /// 无 request 包装层，且 envelope 严格校验 exactKeys[clientId,eventId,outcome]。
    /// `client_id` 来自 $events 流的首帧 ready。
    pub fn answer_waterfall(&self, client_id: &str, event_id: &str, outcome: &Outcome) -> Result<Value> {
        let payload = serde_json::json!({"args":{
            "clientId": client_id,
            "eventId": event_id,
            "outcome": outcome.to_value(),
        }});
        self.rpc("$events/result", payload)
    }
}

impl fmt::Display for Client {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "dsh-wire client 127.0.0.1:{}", self.port)
    }
}

/// 自由函数版 waterfall 应答（不想持有 [`Client`] 时用）；语义见 [`Client::answer_waterfall`]。
pub fn answer_waterfall(port: u16, cookie: &str, client_id: &str, event_id: &str, outcome: &Outcome) -> Result<Value> {
    Client::new(port, cookie).answer_waterfall(client_id, event_id, outcome)
}
