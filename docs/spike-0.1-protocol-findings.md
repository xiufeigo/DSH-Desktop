# Spike 0.1 验证结论：dsh Host wire 协议

> 日期：2026-11-29
> 状态：**通过**（核心问题全部实证，残留风险已枚举）
> 资产：`scripts/spike/dump-contract.mjs`、`scripts/spike/protocol-spike.mjs`、`scripts/spike/live-prompt-spike.mjs`、`scripts/spike/out/contract.json`（72 端点全量 JSON Schema）、`scripts/spike/out/spike-report.json`、`scripts/spike/out/live-prompt-report.json`

## 一句话结论

**非浏览器第三方客户端可以驱动 dsh Host 的完整会话链路。全部 72 个 Typert 端点对 cookie 认证客户端可达，无一 browser-only。契约机器可读，Rust codegen 可行。**

## 实证结果（rc.2 = 0.2.0-rc.2，仓库 pin；alpha = 0.2.3-alpha.3，npm 最新 alpha）

### 认证（两条流程均验证通过）

| 流程 | 版本 | 机制 |
|---|---|---|
| 根路径浏览器 cookie | 全版本 | `GET /?token=<launch-token>` → 303 + `set-cookie: dsh-auth-<hash>=…` |
| `/connect` API Peer | 0.2.3-alpha+ | `GET /connect?token=…&interactions=answer` → 302 → `location: ./api/remote.mux` + cookie；`interactions=answer` 是 GUI 客户端回答权限询问的前提 |

rc.2 无 `/connect`（404）——该版本没有 API Peer 概念，但 cookie 机制相同。**建议客户端目标版本 ≥ 0.2.3-alpha 或直接采用双流程回退（已实现）**。

### Unary RPC

- `POST /api/<namespace>/<method>`，body `{type:'client-request', rpcId, method, payload}`，Cookie 认证
- **payload 必须是 `{args: {<wire参数名>: …}}`**——参数 wire 名来自契约（注意 `session/list` 是 `_request`，多数端点是 `request`）
- 响应 `{type:'server-response', rpcId, result: {ok:true,value}|{ok:false,error:{code,message,details}}}`；二进制结果走 multipart/form-data（metadata + bytes-N 附件表）
- 实证：`session/list` → `{ok:true,value:{items:[]}}`；`session/create` → 返回 `sessionId`；错误 envelope 结构稳定（`gateway/input-invalid` 含端点与字段名）

### 端点可达性（Spike 核心问题）

**72/72 端点对 cookie 客户端可达**：70 个返回 schema 校验错误（证明路由与 dispatch 存在、仅 payload 不合法），2 个（create/list）直接成功。**零个 access-denied / browser-only。**

覆盖面：session（21）、workspace（14）、account（11）、terminal（10）、settings（8）、workspaceFiles（5）、job（3）。

### 流式事件（live-prompt 实证，rc.2 与 alpha 一致）

`/api/remote.mux` WebSocket 复用多条逻辑流，帧为 JSON 文本：

- 客户端：`{type:'open',streamId,endpoint,payload}` / `item` / `end` / `cancel`
- 服务端：`item` / `end` / `error{code,message,details}`

`$events` 流（payload `{args:{}}`）首帧 `{type:'ready', clientId, host:{home}}`；跨会话事件以 `{type:'emit'}` 送达（实测 `api-session/status`、`api-session/activity`、`api-session/error`）；权限询问以 `{type:'waterfall', event, eventId, agentId, request}` 送达，客户端经 unary `$events/result` 回答（`interactions=answer` 前提）。

`session/follow` 流（payload 带 session address）实测事件类型：

```
snapshot, user/message, system/message, request/header, request/context,
turn/start, step/start, step/end, turn/end, assistant/attempt,
session/title, session/title-llm-request, agent/inbox/spliced
```

事件携带 `seq`/`time`/`data`——粒度足以驱动原生时间线 UI。

## 残留风险（未验证项与原因）

| 项 | 状态 | 原因/缓解 |
|---|---|---|
| assistant 文本 delta 事件形态 | 未实测 | 临时 home 无模型凭证；机制与其他事件相同，Phase 1 首日用真实凭证验证 |
| waterfall 权限问答闭环 | 未实测 | 需真实模型触发工具调用；wire 机制已验证（帧格式+`$events/result` 端点存在） |
| 大附件 multipart 上行 | 未实测 | 契约含 file/image content 类型；Phase 2 附件功能时验证 |
| 并发多客户端行为 | 未实测 | 低风险（web 多标签是官方场景） |

## 附带发现：本机真实 `$DSH_HOME` 已损坏（用户需知）

`C:\Users\xiufe\.dsh\profiles\web\` 的文件（`package.json` 等）与 `settings.yaml.imported` 内容为 NUL/空格填充，`sessions` 目录存在 `sessions.zeroed-20261121-161626` 重命名痕迹——指向 2026-11-21 的一次批量归零事件。症状：`dsh web` 在真实 home 启动即崩（`readProfileManifest` JSON.parse 失败）。**这意味着当前 Tauri 壳的 GUI 很可能已无法启动**（除非用户用 WSL 后端或桌面 profile 另行维持）。spike 全程使用临时 home，未触碰真实数据。修复建议：重命名 `profiles/web` 后让 dsh 重建（会话/凭证数据在共享区，未受损）。

## 对计划的修正

1. 契约 codegen 输入已落实：`typert.remote-client.js` 内嵌 Zod schema 工厂，可离线提取 JSON Schema（已产出 `contract.json`）——Rust codegen 不需要 TS 编译器链
2. payload 的 `{args}` 包裹与 wire 名规则已写入 spike 脚本，可直接作为 `dsh-wire` crate 的语义依据
3. 双认证流程都必须实现（rc 系列 + alpha+ 的 `/connect`）
