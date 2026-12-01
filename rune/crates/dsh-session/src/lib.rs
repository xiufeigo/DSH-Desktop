//! dsh-session：dsh 会话的 headless 状态机 crate。
//! Round-5 抽取动机（rune-native-client-plan 12 节）：reduce.rs 本是纯数据
//! reducer（serde_json 唯一依赖、零 UI 耦合），却长在 binary crate 里——
//! headless 测试/未来 CLI 前端/协议工具无法复用。抽取后 UI（dsh-shell）
//! 只是它的一种宿主。

pub mod reduce;

pub use reduce::{
    ApprovalInfo, ChangedFilesRef, CompactionInfo, ContextBreakdown, GoalState, RetryInfo, Row,
    RowKind, SubagentEntry, Timeline, ToolRowInfo, ToolStage, TrajKind, TrajectoryEntry,
    TurnBoundaryInfo, TurnOutlineItem, UserAttachment, WorkflowMember, WorkflowRunInfo,
    floor_char_boundary,
};
