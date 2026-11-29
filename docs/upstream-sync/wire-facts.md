# Wire 协议事实台账（实证记录）

> 每条事实标注验证来源。upstream-sync ledger 的种子文档，随 Phase 推进持续累积。
> 验证方法：R = Rust wire_probe 实证，N = Node spike 实证，S = 源码阅读

## 帧与信封

| 事实 | 来源 |
|---|---|
| unary RPC envelope: `{type:'client-request', rpcId: <UUID字符串>, method: endpoint, payload}` | R（数字 rpcId 被 gateway/bad-request 拒绝） |
| 响应 `{type:'server-response', rpcId, result:{ok:true,value}|{ok:false,error{code,message,details}}}` | R/N |
| payload 形状 `{args:{<wire名>: …}}`；多数端点 wire 名 `request`，session/list 是 `_request` | N/S |
| mux streamId 必须是**字符串**（数字被 close: Policy "invalid Remote stream request"） | R |
| session/follow payload: `{args:{request:{address:{kind:'session',sessionId}}}}`（address 包装层，缺了同样 invalid） | R |
| $events payload: `{args:{}}` | R/N |

## session/follow 事件流（真实 home + 真实模型实证 2026-11-29）

帧包装 `{type:'item', streamId, value}`；value 两类：`{type:'snapshot', header{version,id,createdAt…}}` 全量快照，或 `{type:'event', event:{type,seq,time,data}}` 增量事件。

已观察 event.type 清单：
`user/message` `system/message` `assistant/message` `assistant/attempt` `turn/start` `turn/end` `step/start` `step/end` `request/header` `request/context` `session/title` `session/title-llm-request` `agent/inbox/spliced` `session-log-deepseek/delivery-accepted`（插件事件，说明插件命名空间事件会出现在 follow 流）

### assistant/message 结构（关键）

- `data.message.content[]`：最终内容块 `[{type:'reasoning',text},{type:'text',text}]`
- `data.message.source`：`{kind:'model',provider,model,replayState}`；`data.usage` token 统计
- **`data.stream[]`：流式重建日志**——`{type:'chunk',time,chunk:{type:'block-start'|'block-end',index,blockType}}`、`{type:'text-chunks',time0,index,dt[],texts[]}`（dt 是逐片送达的时间偏移，texts 是文本碎片）、`chunk.usage`、`chunk.finish{reason}`
- `surfaceOp:'append'`：表面应用方式
- **推论**：wire 层不做逐 token 实时推送；complete 消息携带来源时间戳的流式日志，客户端按 dt 重放打字机效果。长生成是否有中间增量事件**未验证**（2-token 响应太快）——需要长 prompt 复测
- reasoning 块有 `signature`（DeepSeek 推理签名，回放状态用）

## $events 全局流

- 首帧 `{type:'ready', clientId, host:{home}}`
- 后续 `{type:'emit', event:'api-session/status'|'api-session/activity'|'api-session/error', args:[sessionId, …]}`
- `{type:'waterfall', …}` 权限询问（未实证触发；回答走 unary `$events/result`，前提 `/connect?interactions=answer`）

## 认证

- `/connect?token=…&interactions=answer` → 302 + `dsh-auth-*` cookie（0.2.3-alpha+；rc.2 404）→ 回退 `/?token=` 303 同 cookie
- cookie 是 authority-bound HMAC v2，默认 30 天

## 版本差异

| 端点/行为 | rc.2 | 0.2.3-alpha+ |
|---|---|---|
| /connect | 404 不存在 | 可用 |

## 长生成实证（500 词 essay + 工具调用，2026-11-29 R）

- **无逐 token 增量事件**：4 个 assistant/message 每个完整到达（多步 turn：step/start+end ×4）
- 确认流式模型：complete 消息 + `stream[].text-chunks` 重放日志（单批 745 个文本碎片）
- 工具循环事件：`tool/call`、`tool/result`（各 ×5，模型写了 ocean-essay.md）
- `workspace/changes` 事件存在
- **reducer 设计含义**：客户端无需处理 token delta；按 step 渲染完整消息，可选按 dt 重放打字机效果。切片难度大幅下降
