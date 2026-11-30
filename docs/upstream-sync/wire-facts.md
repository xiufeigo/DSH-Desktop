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

## waterfall 权限问答（2026-11-29 R 实证闭环；**outcome 词汇表同日更正**）

- 帧：`{type:'waterfall', event:'approval/request', eventId, agentId:sessionId, request:{toolName,callId,reason,displayReason{en,zh}}}`
- 应答：`POST /api/$events/result`，payload `{args:{clientId,eventId,outcome:{kind:'result',value}}}`；应答 rpc 成功返回 `null`
- **⚠️ 更正（2026-11-29 R+S 双重实证）：审批 value 不是布尔！** approval 结果词表（dsh-user-approval 源码 OUTCOMES）：`"allowed-once"`（唯一授权）/ `"rejected"`（明确拒绝）/ `"cancelled"`（用户取消）/ `"unavailable"`（兜底失败关闭）。**任何词表外值——包括布尔 true/false——一律归一化为 `"unavailable"`**。早期条目"value:true 批准（实测事件流继续）"是**假阳性**：true 被归一化为 unavailable，turn 完成只是因为模型收到工具错误后自行收尾，提权从未发生
  - 实证矩阵：`value:"allowed-once"` → `approval/decided outcome:"allowed-once"` + 命令真正执行成功；`value:"rejected"` → `outcome:"rejected"`；`value:false` 与 `{kind:'rejected'}` → 均 `outcome:"unavailable"`
  - dsh-wire 的 `Outcome::approve()/deny()/cancelled()` 已按词表实现
- outcome 三态（waterfall 机制层，源码）：`{kind:'result',value?}` / `{kind:'next'}`（不处理，传递）/ `{kind:'rejected',error{name,message,code?}}`——注意区分：审批的"拒绝"是 `result` 携带字符串 `"rejected"`，与机制层 `kind:'rejected'`（handler 出错，效果落入 unavailable）是两回事
- clientId 来自 $events ready 帧；result envelope 严格校验 exactKeys[clientId,eventId,outcome]
- 触发方式实证：模型在 shell 调用上设 `sandbox_permissions:"danger-full-access"` 时提权审批必定触发（写工作区外路径 + 显式指示模型设置该参数是最可靠的探针手法）；follow 流上同时可见 `approval/asked` → `approval/decided` 事件对
- **第二 waterfall 家族实证**：`event:'user-questions/request'`——ask_user_question 工具触发，request 内含 questions 数组（header/id/multi_select/options）；Phase-2 问题 UI 与审批 UI 需分开实现
- 注意：displayReason 同时带 en/zh 文案（UI 可直接用）

## snapshot 与事件细节（dsh-shell 切片实证）

- snapshot: `{type:'snapshot',header,cursor,records[],hasMore,projections{values{title}}}`；records 元素与 live event 同形；`hasMore:true` 有更早分页（切片未实现分页）
- user/message 判别：`data.source.kind` = `user`（真实，带 rpcId）| `runtime-context` | `skill-catalog`（host 注入噪音，每轮 2 条假用户消息）
- assistant/message content 块序：text / reasoning（可空或 4-8k 字符）/ tool-call（id 键是 `id`）
- tool/call 与 tool-call 块**重复**（同 id），reducer 需去重
- assistant/attempt：仅在 provider 失败 turn 观察到，data.stream 含 finish/error chunk；成功路径形状未知
- **步进模型最终确认**：step/start 与 assistant/message 之间零中间帧（多秒生成也一样）——UI 只能按 step 更新 + working 指示器，无逐 token 流
- session list 标题在 `items[].projections.values.title`


## session/page 分页语义（2026-11-29 R 实证钉死）

| 事实 | 来源 |
|---|---|
| `throughSeq` 必填，是**含端点上界**（seq ≤ throughSeq）；缺它 → `gateway/input-invalid` boundary validation | R |
| throughSeq 必须 ≥ -1 的安全整数；**超过会话 tip 报错** `gateway/bad-request: session page through seq X is past cursor N`——错误信息本身泄露 tip，可作 tip 发现术 | R |
| `throughSeq: -1` 合法但恒空（seq ≤ -1 无记录）——不是"最新"语义 | R |
| `beforeSeq` 是**排他上界**：生效窗口 = `seq ≤ throughSeq AND seq < beforeSeq`（取 min 规则；throughSeq=4,beforeSeq=6 → seqs 0-4；throughSeq=10,beforeSeq=6 → seqs 0-5） | R |
| `maxMessages` 计数对象 = **user/message + assistant/message 记录**：从上界往前数第 N 条 message 起开窗（含），窗口自动覆盖 message 前后的 step/turn/request 等伴随记录。实证：maxMessages=1 → [15,16,17]（assistant/message+step/end+turn/end）；=2 → [12..17]（+user/message 及其 request/header+context）；=3 → [11..17] | R |
| maxMessages 非正整数 → `gateway/bad-request: maxMessages must be a positive safe integer` | R |
| `turnWindow:{minMessages,minTurns}` 同类开窗（按 turn 数扩张），与 maxMessages 可单独用 | R |
| `hasMore:true` = 窗口之前还有更早记录；**翻页配方：`beforeSeq = 当前页最老 seq` 链式回翻**——实证 5 跳重建链与全量页逐 seq 相等（chain == full） | R |
| 记录按 seq 升序；seq 每会话从 0 连续整数 | R |
| follow 快照的 `cursor` = 快照覆盖的最新 seq 水位线（= 快照 records 最大 seq），`hasMore` 标记是否有更早；follow 的 maxMessages/turnWindow 入参控制快照窗口（maxMessages=1 快照只有尾部 4 条 + hasMore:true） | R |

## session/search（2026-11-29 R 实证闭环+开启方法）

- **默认部署禁用**：`gateway/internal: session search is disabled: this deployment configures the session-query index with openAt "never"`——dsh-base cordis.patch.yml 注释自证：全文索引是 opt-in，`openAt: never` 时 SQLite 不打开
- **开启方法（官方扩展点，不改源码）**：`--patch <overlay.yml>` launcher 旗标，overlay 内容 `- id: session-query-sqlite
  config:
    path: ':memory:'
    openAt: first-search`——临时 home 全链路实证：token 查询命中 items=1 snippet 命中 prompt 文本；子串/前缀查询（"needle-xyzzy"）同样命中（分词索引）；无命中 query → `items:[] hasMore:false`；空 query → `gateway/bad-request: session search query must not be empty`
- **索引污染陷阱**：first-search 触发**全店扫描**，任一会话含本 harness 未知且未标 ignorable 的事件类型（如新版 harness 的 `job/registered`）→ 整个 search 失败 `session-search persistence observation failed ... refusing to interpret the log`。真实 home 当前即此状态（混用新旧版本客户端的 home 无法搜索）——错误里暴露原始日志路径 session.v4.jsonl.zstd
- **bin.js 参数序规则**（源码）：launcher 只解析自己的旗标（--profile/--patch/--dump-*），第一个不认识的 token 起全部透给 app——`--patch` 必须插在 `--profile X` 之后、`--no-open` 之前。dsh-host SpawnExtras.launcher_args 即此位

## session/rename / cancel / fork（2026-11-29 R）

- `session/rename` `{sessionId,title}` → `{title, seq}`，seq 是重命名产生的事件序号
- `session/cancel` idle 会话也返回 `{accepted:true}`（无错误）——UI 无需预判 running 态
- `session/fork` 全量 fork → `{sessionId}`；`atSeq:N` 从序号 N 分叉；不存在会话 → `session/not-found: session "..." not found`
- fork 副本继承标题出现在 session/list；fork 会话事件数 = 源 +1（尾部多一条 fork 相关事件，seq 重排连续）——快照实证源 0-17 fork 后 0-18

## 模型与技能类型面（2026-11-29 R）

- `session/modelCatalog` 完整形状：`{default{provider,model,reasoningEffort?}, routableProviders[], groups[{id,name,models[{id,name,description?,reasoning?{efforts[{id,name,description?}],defaultEffort?}}]}], failures[{id,name,message}]}`——serde 类型全字段解析实证（3 groups: stepfun/deepseek-official/deepseek-account）
- `session/selectModel` 错误路径实证：未配置 provider → `session/model-unavailable: Select an available model before sending a message.`
- `skills/list` `{sessionId}` → `{skills:[{path?,name,description,whenToUse?,modelInvocable}]}`；**path 可缺席**（内置 skill 无路径）——serde 必须 Option

## workspace 面（2026-11-29 R）

- **无 unary list 端点**——列表只有一条路：`workspace/follow` 零参数流（payload `{args:{}}`），首帧 item `{type:'baseline',value:{items[workspace],archivedSessionIds[],pinnedSessionIds[]}}`，之后 `{type:'upsert'|'remove'|'order'|'archived'|'pinned', …}` 增量
- workspace 对象：`{workspaceId,path,title,sessionIds[],createdAt,updatedAt}`——createdAt/updatedAt 是 **ISO 日期字符串**不是 epoch
- `workspace/create` `{path}` **按路径幂等**：首次 `{workspace,created:true}`，同路径再次 `created:false` 且同 id
- `workspace/rename` `{workspaceId,title}` → `{workspace}`；`workspace/delete` → `{deleted:true}`
- create/rename 时 follow 流实时收到 upsert + order 事件（顺序不保证先于 unary 返回）

## mux 传输层（2026-11-29 R 实证）

- **空闲存活**：$events 流静默 100 秒无断线无帧——服务端无空闲超时，**不需要客户端 ping**；tungstenite read 路径自动回 pong（无 ping 到达过）。ConnectConfig.keepalive 留作 opt-in
- host 死亡（kill）→ 读线程收到 `IO error: 远程主机强迫关闭 (os error 10054)`，dsh-wire 终止事件 `{type:'transport-error',cause:'read'}` 先于 channel 断开送达（实证输出）
- 零参数端点（workspace/follow、session/modelCatalog、session/control 等 15 个）payload 必须 `{args:{}}`，多传 request 字段报 `gateway/arguments-invalid: args fields do not match the descriptor: unexpected "request"`

## session/list 形状补充（2026-11-29 R）

- 响应**只有 `items` 顶层键**——输入 schema 虽有 cursor 参数，响应无 cursor/hasMore；27+ 会话一次全返。items 元素键：`sessionId,updatedAt,agentAvailable,running,blank,cwd,projections`

## $events/result 错误路径（2026-11-29 R）

- bogus clientId/eventId → `gateway/internal: typert gateway: Remote event result identifies no active event stream`——端点可达性实证；正确性闭环（approve）已由 Spike 0.1 + wire_probe 证实

## user-questions waterfall（2026-11-29 深夜探针实证 + host 源码核对）

- 下行帧：`{type:"waterfall",event:"user-questions/request",eventId,agentId,request:{questions:[{id,question,header?,detail?,options?[{label,description?}],multiSelect?}]}}`——`signal`（AbortSignal）不可序列化**不下行**；`multiSelect`/`detail`/`description` 缺席即默认（false/无），serde 必须 Option；**request 里无 callId**（host `ask()` 只传 `{questions,agent?,signal}`）——客户端无法靠 waterfall 关联时间线 tool/call 行
- 应答值形状（host dsh-user-questions `answerSchema`/`answerBatchSchema`）：`outcome {kind:"result",value:{answers:[{id,selected:[label…],custom?}]}}`——selected 是 label 字符串数组（多选多个）；custom 是 "Other" 自由文本路径，与 selected 可并存
- auto-next 语义实证：`{kind:"next"}` 无其他 listener → 工具收 `UserQuestionError NO_PROVIDER`（tool/result isError:true）→ turn 带病继续——fail-safe 但非用户体验路径
- 正确应答实证：tool/result `isError:false`，content 为 `{"answers":[…]}` 原文——模型收到真实用户答案继续 turn

## mux 重连与 host 崩溃恢复（2026-11-29 深夜实证）

- mux 死亡后重连同端口即可（host 存活时）：重开 `$events` 流拿新 clientId + 重 follow 会话，**opening snapshot 是权威全量**——重同步语义 = 替换而非合并；重连期间 eventId 键控的 waterfall 句柄随旧连接作废
- **host 崩溃恢复链**：重 spawn（新 port/token）→ 重新 authenticate → mux 重连走同一路径。实证：taskkill 中段 → respawn → re-auth → 重连 0 失败 → 重 follow 全量快照
- **关键实证：host 重启后为中断的 turn 落 `turn/end reason.kind=interrupted`**——客户端不会遇到无声悬挂的 turn；会话事件数据由 host $DSH_HOME 落盘保住，重 follow 快照完整含终局

## modelSelection 投影（2026-11-29 host 源码 + live 实证）

- 会话 snapshot `projections.values.modelSelection` wire view = `{lastUsed: {provider,model,reasoningEffort?}|null, next: {...}|null}`——**next = 待生效/已选意图，lastUsed = 最近 request/header 实际使用**；当前值读取优先级 next ?? lastUsed，皆 null = 继承 catalog default（host dsh-api-session-controller modelSelectionProjection）
- `session/selectModel` 写 `model/selection` 事件（data `{provider,model,reasoningEffort?}`）进会话日志——follow 流增量到达即选择成功的被动确认，无独立回显 RPC
- `model/selection` 事件是 durable intent：projection 状态机 pending→lastUsed 的迁移由下一条 request/header 驱动（换模型后首个请求才真正生效）

## 会话管理端点（2026-11-29 host typert 描述符，未实证）

- `session/rename` 请求 `{args:{request:{sessionId,title}}}`（request 包装层，strict codec）→ 返回 `{title, seq}`——seq 是写入的标题事件序号
- `session/remove`：client.js 内部引用存在但 typert.host.js 描述符未直接命中（可能动态注册或别名）——**实现前需 live 探针实证形状**；删除后 host 广播 `api-session/removed(sessionId)` 事件
- 备录：round-4 会话管理工单（删除/重命名 UI）的 wire 起点；删除 UI 建议行内二段确认（✕ → 行内确认态）避免 overlay dialog 成本

## 会话归档（2026-11-29 live 实证）

- `workspace/archiveSession` `{args:{request:{sessionId}}}` → `{archivedSessionIds[]}` **全集**——实证：归档后响应集 size 1 且含本会话。host 无真删除（durable 日志不销毁），归档即"删除"UX；`stopActivity:true` 可选强制（活跃会话否则 `workspace/session-active` 拒绝）；unarchive/pin/unpin 端点同 controller 存在未实证
- `workspace/follow` baseline 实证：mux 零参流 `{args:{}}` 打开即收 `{type:'baseline',value:{…archivedSessionIds[]…}}` 全集——归档状态唯一权威来源（session/list items 不携带归档位）；增量 upsert/remove/order/archived/pinned 帧里 archived/pinned 同样携带全集数组
- 会话管理端点拼图修正：session controller 无 delete/remove——**会话生命周期管理全在 workspace controller**（archive/pin 维度）+ session/rename（标题维度）

## session/cancel 中断语义（2026-11-29 live 实证）

- `{args:{request:{sessionId}}}` → `{accepted:true}`——accepted 是中断意图受理回执不是终局；终局 = follow 流 `turn/end reason.kind=aborted`（本次实证完整链：cancel 5s 后 → accepted → turn/end aborted）
- idle 会话同样 accepted（早前实证）——UI 无需 running 预判，中断按钮可无脑可点

## $events emit 帧——会话列表实时更新通道（2026-11-29 capture 实证 + live 验证）

- `$events` 流除 waterfall/ready/cancel 外还有 `{type:"emit",event,args[]}` 帧——host 事件总线 relay：
  - `api-session/added` args[0] = 完整 summary `{sessionId,updatedAt,agentAvailable,running,blank,cwd,projections{kind:"sequenced",asOfSeq,values{title|null,goal,tokenUsage…}}}`——**本端建的会话也会收到且重复两帧**（upsert 幂等设计吸收）；title 初始 null（LLM 后补）
  - `api-session/status` args = `[sessionId, running:bool]`——生成启停脉冲
  - `api-session/activity` args = `[sessionId, timestamp]`——噪声级
  - `api-session/removed` args[0] = sessionId 字符串——dispose 触发（归档不触发）
- **workspace/follow 不管 session 元数据**（items 是 path 容器非会话）——sidebar 实时性的正确通道就是 emit 帧；标题后补事件名未实证（fast smoke 里 LLM 标题来不及生成），防御按 added 同形 upsert 吸收

## session/create 请求 schema（2026-11-29 typert.host.js 实证 + live 闭环）

- request 全 optional：`{workspaceId?, cwd?, sessionId?, agentPreset?}`——cwd 指定会话工作目录，缺席=host spawn 目录
- result：`{sessionId, agentPreset?}`
- live 闭环实证：cwd 随 create 下行后，`api-session/added` emit 的 summary.cwd 精确回流同值——UI 侧以 emit/list 的 summary 为 cwd 显示数据源（create result 不含 cwd）

## session/search 全文搜索（round-5 实证）

- 请求 `{query: string}` → 响应 `{items: [{sessionId, snippet}], hasMore: bool}`（typert schema 实证）。
- **部署默认禁用**：`cordis.patch.yml` 的 `session-query-sqlite` 行 `openAt: never`——
  `ctx.sessionQuery` 仍挂载（精确读/标题/谱系可用），search 调用失败 `SESSION_QUERY_SEARCH_DISABLED`。
- **官方启用机制**：`--patch <overlay.yml>` launcher 参数（在 bundle patch 层之后应用，last-write-wins）；
  overlay 形状照 web 部署自己的 restatement：`- id: session-query-sqlite` + `config: {path, openAt}`，
  patch 替换整行 config 而非合并。`openAt: first-search` 首次搜索才 import node:sqlite。
- 索引严格性：搜索时同步观测日志持久化，遇未知事件类型（如新版 harness 的 `job/registered`）
  整体拒绝——用户真实 home 混有新版本日志时搜索不可用，客户端需优雅降级。

## prompt 队列 / inbox（round-5 实证）

- **所有 prompt 都经 inbox  transit**：即使空闲会话的第一条 prompt 也先 insert 再 remove
  （capture 实证三帧生命周期）——UI 排队指示是准确事实而非噪声。
- `agent/inbox/spliced` 增量事件：data = `{target: "next-turn"|"next-step", start,
  removedCount?, inserted[]}`——等价 JS `toSpliced(start, removedCount, ...inserted)` 重放
  （host agent-loop 投影定义同构，itemId 跨两箱唯一强制）。
- 插入项形状实证：`{id, role:"user", content:[{type:"text",text}], source:{kind,rpcId}}`。
- snapshot 投影 `projections.values.inbox` = `{next-turn[], next-step[]}`（权威全量，重同步整体替换）。
- `session/updateQueue`：`{sessionId, itemId, action:{kind:"remove"}}` → `{accepted:true}`
  （typert schema 实证；edit 动作同端点携带 content）。remove 不需 target 箱位——itemId 全局寻址。
- `session/control` 是无参 stream（SessionControlFrame 观察通道），**不是**审批策略的设置通道——
  审批/权限 setter 调查此路不通，需在 settings/controller 或 workspace 面继续。

## 斜杠命令系统（round-5 实证）

- **prompt 路径不拦截 `/`**：`/permission` 作 prompt 落普通 user/message 进 LLM（live capture 实证）——
  斜杠命令是独立的 host 执行系统，必须走 `commands/execute` RPC。
- `commands/execute`：`{agentId, line, submittedAttachments:[]}` 三独立参数（typert 描述符实证，
  scope context:agent wire:agentId——session 即 agent）；line 含前导斜杠。
  result = `undefined`（语法非命令或名称未注册）| `{commandId, result:{kind:success|error, text?}}`。
- `commands/list`：`{agentId}` → `[{name,description,input?}]`——目录随 profile 变
  （本部署实证 6 个：`compact,export,feedback,goal,permission,plan`）。
- 生命周期会话事件：`command/run {commandId,name,args?,source}` + `command/done {commandId,kind,text?}`——
  done 不带名称，配对需 run 阶段登记。
- `/permission` 无参返回 `current preset X (available: …)`；`/permission <name>` 切换——
  preset 变更产生 `permission/preset`/`approval/policy` 事件（capture 实证 workspace-write→read-only 序列）。
- **Git Bash 陷阱**：`DSH_SHELL_SMOKE_COMMAND="/permission"` 被 MSYS 路径转换 mangling 成
  `C:/Program Files/Git/permission`——smoke 传参斜杠命令必须 `MSYS_NO_PATHCONV=1`。

## todo/write 任务清单（round-6 schema 实证）

- 会话事件 `todo/write`：data = `{todos: [{content, status}]}`——**全量重写**语义（非增量补丁），
  每次携带当前完整清单。
- status ∈ `completed | pending | in_progress`（schema 字面量实证）。
- snapshot 投影 `projections.values.todos`：nullable 数组同构——重同步权威源。
- 是"当前状态"而非历史事件——UI 应常驻渲染而非时间线行（与 inbox 投影同哲学）。

## 附件：session/prompt 图片块（2026-11-30 live 实证）

- content 数组混合块：`{"type":"image","mediaType":"image/png","data":<base64>,"name":?}` + `{"type":"text","text"}`——顺序 image 在前 text 殿后，空文本+有图合法。
- live 实证：1×1 PNG base64 块随 prompt 发送 → `accepted:true` → turn `completed`（host admission 校验 mediaType/base64/尺寸， malformed 会被拒）。
- 回显：user/message 事件的 content 数组含 image 块——客户端渲染需自行计数标注（blocks_text 只挑文本类）。
- file 块走 `receiptId` 上传流（v2 未实装）。

## jobs：后台任务 roster 流（2026-11-30 live 实证）

- `job/list` 流（payload `{args:{request:{sessionId}}}`）：整集替换帧 `{type:"rows",jobs:[JobView]}`——
  空集基线先行，lifecycle 变化即推新全集，无需增量合并（上游 service.d.ts 注释实证）。
- JobView 实证帧（Windows host）：`{"id":"pwsh-1","kind":"pwsh","label":"Start-Sleep -Seconds 20","owner":<sid>,"status":"running","startedAt":…,"output":{"total":0,"earliest":0}}`
- **kind 是开放命名空间**：Windows 上是 `pwsh` 非文档里的 `bash`（JobKindMap declaration merging）——客户端渲染不得假设枚举封闭。
- status 五态：running/stopping/completed/killed/failed；progress 进度行 live 时有、detail 终局原因。
- `job/kill` RPC：`{sessionId,jobId}` → `{outcome:"requested"|"already-finished"}`——fire-and-log，终局由 roster 回推。
- 触发方式：LLM bash/pwsh 工具后台模式（`Start-Sleep` 实证）或 subagent spawn。
- 未实装（v2）：`job/follow` 输出帧流（JobChunk at/text/channel/gapBefore + spillPaths）。

## @ 文件提及（2026-11-30 live 实证）

- `fileReferences/list` RPC：`{"args":{"agentId":<sid>,"query":<q>}}` —— envelope 一次实证通过；
  **agentId 即 sessionId**（单 agent 会话模型）。响应 `[{"path","kind":"file"|"directory"}]` host 侧索引+排序+排除。
- 引用语法纯文本（dsh-file-reference/grammar）：`@path` / `@"quoted path"`——无 content block 复杂度，
  host 注入 FILE_REFERENCE_PROMPT 指导模型用 read/list 工具解读。
- formatFileMention 规则：目录尾斜杠、含空格引号包裹。目录回填 `@dir/` 保持活动 token 可续钻。
- UIA 端到端实证链：`@car` → SetValue 触发 on_input_change（**SetValue 走完整输入管线**——
  先前"绕过 handler"假设被证伪）→ RPC 发射 → 候选行渲染 → Invoke 回填 `@rune/Cargo.toml `。

## job/follow 输出流（2026-11-30 live 实证）

- `job/follow` 流：`{"args":{"request":{"sessionId","jobId"}}}`，帧三型——
  `opened`（锚，携带 JobView + from offset，到达即重置累积）/ `output`（chunks[]+next 游标+lossy）/
  `status`（终局与输出同流防竞态）。
- JobChunk：`{at,text,channel?,gapBefore?}`——host coalesce 保序；gapBefore/lossy=retention 丢头。
- UIA 端到端实证链：LLM 起 `ping 127.0.0.1 -n 8` 后台任务 → roster 行 → chevron 展开 →
  follow 流 → 输出扩展区逐行渲染（含 Ping statistics 全文尾）。
- 注意：pwsh 输出非 UTF-8 编码（GBK）——host 透传字节，中文行乱码是上游事实非客户端缺陷。

## file 附件 receipt 上传流（2026-11-30 live 实证）

- `fileUploads/upload` RPC：`{"args":{"agentId":<sid>,"request":{"data":<base64>,"name"}}}` → `{receiptId, file}`。
- prompt file 块只接受 `{"type":"file","receiptId"}`——**无 inline 文件块**（schema 实证），必须先传后引。
- receipt 一次性授权语义实证：user/message 回显的 file 块物化为 `{type:"file",attachment:{…}}`——
  receiptId 已被消费不再出现，attachment 注入元数据。
- receipt 绑定 agent scope——上传与 prompt 必须同会话（send-time 上传设计天然满足）。
- 客户端防卫：20MB/文件内存上限（host admission 另有批量上限——超限经 PromptResult 落时间线）。

## subagent 子会话链接（2026-11-30 live 实证）

- `api-session/added` 子会话帧携带 `parentSessionId` + `origin:"subagent"`——capture 帧级证据。
- 子会话是普通会话：进 session/list、可 follow、可打开——差的只是视觉归属。
- **父会话的 subagent tool/result 不携带 childSessionId**（实证：result content 仅文本块）——
  父子关联的唯一权威通道是子会话 added 帧的 parentSessionId，反向（父→子枚举）需客户端自建索引。
- `session/follow` 支持 subagent 寻址 `{kind:"subagent",parentSessionId,childSessionId,mode}`——
  one-shot/continuable 模式区分存在（subagents/prompt RPC 可对 continuable 子会话追加 prompt）。

## messageFeedback 评价链（2026-12-01 live 实证 + 架构级 blocker）

- `messageFeedback/list` `{sessionId}` / `put` `{sessionId,messageId,rating,ifVersion}` /
  `delete` `{…,ifVersion}`——envelope 均为 `{"args":{"request":{…}}}`（list 实证通路）。
- assistant/message 的 message.id 是稳定 uuid——回放与流式同形，评价目标键可靠。
- rating 二值 positive/negative；put 成功回 value.version（改评/撤销的乐观并发键）。

### ✅ 裁决（2026-12-01 反转）：write-handle 拒锁是残留租约假象，非架构 blocker

smoke 反馈探针（DSH_SHELL_SMOKE_FEEDBACK=1）实证：live 会话上
`messageFeedback/put` **直接成功**（version 回写 + list echo=true）。
withSession 上游实现语义：live 会话走 `live.append` 直通道（不抢持久化写锁），
cold 会话才走写所有权获取——此前测试的会话是被杀 host 残留租约占用的 cold 会话，
报错是 lease 语义正确行为（官方客户端同样会遇到）。**mux 路由 RPC 架构演进取消**——
per-connection rpc() 对 feedback 路径无影响。

### ✅ 子会话 follow 修复（2026-12-01 实证闭环）

subagent 子会话必须用 `{kind:"subagent",parentSessionId,childSessionId,mode}` 寻址
（mode:"unknown" 客户端缺省——续命性只在 subagents/prompt 追加时关键）。
修复后 UIA 实证：点选子会话 → follow 无错误 → 完整时间线加载（122 文本节点）。
