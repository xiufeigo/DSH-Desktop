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

## 模型选择（2026-11-29 R 实证）

- `session/modelCatalog`（无参数）→ `{default:{provider,model,reasoningEffort}, routableProviders, groups[]}`
- `session/selectModel` `{sessionId,provider,model,reasoningEffort?}` — 未配置的 provider 报 `session/model-unavailable`
- **profile 机制**：`--profile desktop` 被 Electron 独占（不可 bare 启动）；自定义 profile 需 `dsh plugin --profile <name> add` 创建；web/desktop 均基于 `dsh-base`+`dsh-web-app` bundle
- 自定义 provider 经 cordis.patch.yml 的 `llm-pi-ai` 条目 config.providers 注入；`agent-default-model` 条目设默认
- **YAML 陷阱**：`reasoningEfforts` 的 `off` 键在 YAML 1.1 解析器中变布尔 false（挪威问题）——PyYAML round-trip 会破坏它导致适配器不注册（报 `no adapter registered for provider`）。必须手写 YAML 或用引号
- stepfun/step-5-preview 全链路实证：selectModel ok → prompt → `assistant/message provider=stepfun` → turn/end completed。API key 解析链未完全摸清但工作正常

## waterfall 权限问答（2026-11-29 R 实证闭环）

- 帧：`{type:'waterfall', event:'approval/request', eventId, agentId:sessionId, request:{toolName,callId,reason,displayReason{en,zh}}}`
- 应答：`POST /api/$events/result`，payload `{args:{clientId,eventId,outcome:{kind:'result',value:true}}}`——value:true 批准（实测批准后事件流继续：approval/decided → tool/result → turn/end completed）
- outcome 三态（源码）：`{kind:'result',value?}` / `{kind:'next'}`（不处理，传递）/ `{kind:'rejected',error{name,message,code?}}`
- clientId 来自 $events ready 帧；result envelope 严格校验 exactKeys[clientId,eventId,outcome]
- 注意：触发的是 shell 命令沙箱提权审批；displayReason 同时带 en/zh 文案（UI 可直接用）

## snapshot 与事件细节（dsh-shell 切片实证）

- snapshot: `{type:'snapshot',header,cursor,records[],hasMore,projections{values{title}}}`；records 元素与 live event 同形；`hasMore:true` 有更早分页（切片未实现分页）
- user/message 判别：`data.source.kind` = `user`（真实，带 rpcId）| `runtime-context` | `skill-catalog`（host 注入噪音，每轮 2 条假用户消息）
- assistant/message content 块序：text / reasoning（可空或 4-8k 字符）/ tool-call（id 键是 `id`）
- tool/call 与 tool-call 块**重复**（同 id），reducer 需去重
- assistant/attempt：仅在 provider 失败 turn 观察到，data.stream 含 finish/error chunk；成功路径形状未知
- **步进模型最终确认**：step/start 与 assistant/message 之间零中间帧（多秒生成也一样）——UI 只能按 step 更新 + working 指示器，无逐 token 流
- session list 标题在 `items[].projections.values.title`
