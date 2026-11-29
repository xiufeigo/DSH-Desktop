//! wire 端点的 serde 类型（对照 `scripts/spike/out/contract.json` 的 Typert 契约手写）。
//!
//! 设计原则：
//! - 反序列化对未知字段**容忍**（serde 默认行为）——上游加字段不炸客户端；
//! - 契约中非 required 的字段一律 `Option`；
//! - 契约里的 opaque JSON（zod unknown/递归 `$defs/__schema0` 模式）映射为 `serde_json::Value`；
//! - seq/ordinal 用 u64（JS `JSON.stringify` 对整数值不输出小数点，实证安全），
//!   时间戳（ms，可带小数）用 f64。

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------- session/rename ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameResult {
    pub title: String,
    pub seq: u64,
}

// ---------- session/fork ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkResult {
    pub session_id: String,
}

// ---------- session/page 与 session/follow 共用的 address ----------

/// 会话寻址：普通会话或 subagent 子会话（契约 `session/page`/`session/follow` 的 address anyOf）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum SessionAddress {
    #[serde(rename = "session")]
    Session {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(rename = "subagent")]
    Subagent {
        #[serde(rename = "parentSessionId")]
        parent_session_id: String,
        #[serde(rename = "childSessionId")]
        child_session_id: String,
        /// 'one-shot' | 'continuable' | 'unknown'（保留字符串以容忍新值）
        mode: String,
    },
}

impl SessionAddress {
    pub fn session(session_id: &str) -> SessionAddress {
        SessionAddress::Session { session_id: session_id.to_string() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnWindow {
    pub min_messages: u64,
    pub min_turns: u64,
}

/// session/page 请求（契约 required: address + throughSeq）。
/// 实证：throughSeq 必须是 ≥ -1 的整数（且在 JS 安全整数范围内），`-1` 的语义见 wire-facts。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRequest {
    pub address: SessionAddress,
    pub through_seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_seq: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_messages: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_window: Option<TurnWindow>,
}

/// session/page 响应的一条记录：与 follow 流内 `{type:'event',event}` 同形。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRecord {
    #[serde(rename = "type")]
    pub record_type: String,
    pub event: PageEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: u64,
    pub time: f64,
    /// 事件负载——契约是 opaque JSON（zod unknown），按事件类型自行解释。
    pub data: Value,
    #[serde(default)]
    pub ignorable: Option<bool>,
    #[serde(default)]
    pub source_event_seqs: Option<Value>,
    #[serde(default)]
    pub surface_op: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageResult {
    pub records: Vec<PageRecord>,
    pub has_more: bool,
}

// ---------- session/search ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    pub session_id: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub items: Vec<SearchItem>,
    pub has_more: bool,
}

// ---------- session/modelCatalog + session/selectModel ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effort {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningSpec {
    pub efforts: Vec<Effort>,
    #[serde(default)]
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub reasoning: Option<ReasoningSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelGroup {
    pub id: String,
    pub name: String,
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFailure {
    pub id: String,
    pub name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub default: ModelRef,
    pub routable_providers: Vec<String>,
    pub groups: Vec<ModelGroup>,
    pub failures: Vec<ModelFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectModelResult {
    pub selected: ModelRef,
}

// ---------- skills/list ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    #[serde(default)]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub when_to_use: Option<String>,
    pub model_invocable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillsResult {
    pub skills: Vec<Skill>,
}

// ---------- workspace ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub workspace_id: String,
    pub path: String,
    pub title: String,
    pub session_ids: Vec<String>,
    /// ISO 日期字符串（契约 type:string，不是 epoch 数字）。
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCreateResult {
    pub workspace: Workspace,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRenameResult {
    pub workspace: Workspace,
}

/// workspace/follow 流的 item 变体（契约 resultSchema anyOf 六态）。
/// baseline 是全量列表快照——**workspace 没有 unary list 端点，列表只能从这里拿**。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WorkspaceEvent {
    #[serde(rename = "baseline")]
    Baseline { value: WorkspaceBaseline },
    #[serde(rename = "upsert")]
    Upsert { workspace: Workspace },
    #[serde(rename = "remove")]
    Remove {
        #[serde(rename = "workspaceId")]
        workspace_id: String,
    },
    #[serde(rename = "order")]
    Order {
        #[serde(rename = "workspaceIds")]
        workspace_ids: Vec<String>,
    },
    #[serde(rename = "archived")]
    Archived {
        #[serde(rename = "archivedSessionIds")]
        archived_session_ids: Vec<String>,
    },
    #[serde(rename = "pinned")]
    Pinned {
        #[serde(rename = "pinnedSessionIds")]
        pinned_session_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceBaseline {
    pub items: Vec<Workspace>,
    pub archived_session_ids: Vec<String>,
    pub pinned_session_ids: Vec<String>,
}

// ---------- $events/result waterfall 应答 ----------

/// waterfall 三态 outcome（dsh-user-approval 源码 + 实证，见 wire-facts.md）：
/// - `result(value)`：处理并返回值。**approval/request 的 value 必须是词汇表字符串**：
///   `"allowed-once"`（唯一的授权）/ `"rejected"`（明确拒绝）/ `"cancelled"`（用户取消）——
///   任何词表外值（包括布尔 true/false！）一律被归一化为 `"unavailable"` 失败关闭。
///   （wire-facts 早期条目"value:true 批准"已被证伪更正，布尔 true 同样落入 unavailable。）
/// - `next`：不处理，传递给下一个 handler
/// - `rejected`：handler 出错（waterfall 机制层语义，非审批拒绝——审批拒绝用 result "rejected"）
#[derive(Debug, Clone)]
pub enum Outcome {
    Result(Value),
    Next,
    Rejected { name: String, message: String, code: Option<String> },
}

impl Outcome {
    /// 批准权限询问（唯一授权词 `"allowed-once"`）。
    pub fn approve() -> Outcome {
        Outcome::Result(Value::String("allowed-once".to_string()))
    }

    /// 明确拒绝权限询问（`"rejected"`）。
    pub fn deny() -> Outcome {
        Outcome::Result(Value::String("rejected".to_string()))
    }

    /// 用户取消（`"cancelled"`）——与拒绝区分开：UI 的"取消"按钮应发这个。
    pub fn cancelled() -> Outcome {
        Outcome::Result(Value::String("cancelled".to_string()))
    }

    /// 不处理，传递给下一个 handler。
    pub fn next() -> Outcome {
        Outcome::Next
    }

    /// 以错误拒绝（handler 抛错语义）。
    pub fn rejected(name: &str, message: &str) -> Outcome {
        Outcome::Rejected { name: name.to_string(), message: message.to_string(), code: None }
    }

    pub fn rejected_with_code(name: &str, message: &str, code: &str) -> Outcome {
        Outcome::Rejected { name: name.to_string(), message: message.to_string(), code: Some(code.to_string()) }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Outcome::Result(v) => serde_json::json!({"kind": "result", "value": v}),
            Outcome::Next => serde_json::json!({"kind": "next"}),
            Outcome::Rejected { name, message, code } => {
                let mut err = serde_json::json!({"name": name, "message": message});
                if let Some(c) = code {
                    err["code"] = Value::String(c.clone());
                }
                serde_json::json!({"kind": "rejected", "error": err})
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_wire_shapes() {
        assert_eq!(Outcome::approve().to_value(), serde_json::json!({"kind":"result","value":"allowed-once"}));
        assert_eq!(Outcome::deny().to_value(), serde_json::json!({"kind":"result","value":"rejected"}));
        assert_eq!(Outcome::next().to_value(), serde_json::json!({"kind":"next"}));
        assert_eq!(
            Outcome::rejected("user-denied", "no").to_value(),
            serde_json::json!({"kind":"rejected","error":{"name":"user-denied","message":"no"}})
        );
        assert_eq!(
            Outcome::rejected_with_code("user-denied", "no", "E1").to_value(),
            serde_json::json!({"kind":"rejected","error":{"name":"user-denied","message":"no","code":"E1"}})
        );
    }

    #[test]
    fn session_address_serializes_with_kind_tag() {
        let a = SessionAddress::session("abc");
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::json!({"kind":"session","sessionId":"abc"}));
    }

    #[test]
    fn workspace_event_parses_baseline() {
        let raw = serde_json::json!({
            "type": "baseline",
            "value": {
                "items": [{"workspaceId":"w1","path":"/x","title":"t","sessionIds":[],"createdAt":"2026-01-01","updatedAt":"2026-01-01"}],
                "archivedSessionIds": [],
                "pinnedSessionIds": []
            }
        });
        let ev: WorkspaceEvent = serde_json::from_value(raw).unwrap();
        match ev {
            WorkspaceEvent::Baseline { value } => assert_eq!(value.items[0].workspace_id, "w1"),
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[test]
    fn page_result_tolerates_extra_fields() {
        // 上游加字段不炸（forward compat）
        let raw = serde_json::json!({
            "records": [{"type":"event","event":{"type":"turn/start","seq":3,"time":1.5,"data":{},"futureField":1}}],
            "hasMore": false,
            "futureTopLevel": true
        });
        let page: PageResult = serde_json::from_value(raw).unwrap();
        assert_eq!(page.records.len(), 1);
        assert!(!page.has_more);
        assert_eq!(page.records[0].event.seq, 3);
    }

    #[test]
    fn model_catalog_parses_minimal() {
        let raw = serde_json::json!({
            "default": {"provider":"stepfun","model":"step-5-preview"},
            "routableProviders": ["stepfun"],
            "groups": [],
            "failures": []
        });
        let cat: ModelCatalog = serde_json::from_value(raw).unwrap();
        assert_eq!(cat.default.provider, "stepfun");
        assert!(cat.default.reasoning_effort.is_none());
    }
}
