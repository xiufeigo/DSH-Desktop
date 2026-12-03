# dsh-shell × deepseek-harness 官方 GUI parity 审计

> 2026-11-30。功能面清单来源：`node_modules/@deepseek-ai/dsh-client-ui-*` 55 包（官方客户端
> 权威功能面）。多数 surface 是 browser-only——**wire 数据已在流，差距是纯客户端渲染**。

## 已达成（dsh-shell 现状，round-1..6 + 兼容层）

会话列表/创建/归档/重命名/搜索、turn 全生命周期、markdown 渲染（streaming memo）、
工具行+展开、审批卡、user-questions、模型选择、中断、排队可见/编辑/移除、composer 历史、
斜杠命令+补全、todo 清单、compaction 可见、token 用量+占用比、cwd、React 兼容层、
可点击链接、UIA 交互验证基建。

## 缺口分级（wire 证据驱动）

### P0 — 编码助手日常高频

| 缺口 | 官方包 | wire/机制证据 | 工作量评估 |
|---|---|---|---|
| **附件**（图片/文件进 prompt） | client-ui-attachment | host `dsh-attachment`/`dsh-attachment-local` 存在；prompt content blocks 已支持多类型 | 大（粘贴/拖放+base64+预览） |
| **jobs 可见性**（后台任务） | client-ui-jobs | `job/registered` 事件已实证（索引严格性踩过）；subagent 衍生 job | 中（reducer 折叠+状态行） |
| **subagent 可见性** | client-ui-subagent | `dsh-tool-subagent(-control)` 存在；工具行已渲染 spawn，缺聚合视图 | 中 |
| **message-feedback**（👍/👎） | client-ui-message-feedback | `/feedback` 命令已在斜杠面；逐消息反馈按钮 | 小-中 |

### P1 — 体验完整度

| 缺口 | 官方包 | 说明 |
|---|---|---|
| input-trigger @文件引用 | client-ui-input-trigger | slash trigger 已有；@ 引用是 composer 增强 |
| skill 调用 UI | client-ui-skill | skill-catalog 注入已实证；调用入口未做 |
| theme 跟随系统/明暗 | client-ui-theme | 当前硬编码暗色 |
| shortcuts 键位表 | client-ui-shortcuts | Enter/↑ 已有；无缺省键位文档面 |
| directory-picker | client-ui-directory-picker-* | cwd 手输路径已可用；原生选目录弹窗是打磨 |
| trajectory 轨迹视图 | client-ui-trajectory | browser-only 轨迹可视化；capture 已是我们等价物（开发者向） |
| deliverables 交付物面 | client-ui-deliverables | change summary 的认证 GET 路由——成果汇总面 |

### P2 — 设置面纵深（当前仅兼容层一项）

settings-general/account/models/agent-loop/shell/web-search/session-log/plugin-inventory/plugins
——官方设置面极大；dsh-shell 设置面板已开骨架（Dialog），按需逐项补。
**优先级原则：settings/* 大多能用 slash 命令或 web 兼容层达成，原生重绘性价比低。**

### 明确不做

- experimental-agent-team / voice-input（实验面）
- sidebar-browser（浏览器侧栏——与兼容层路线重叠）
- cordis/primitives/brand/slots/layout/renderer/reference（架构性包非功能面）

## 下一步执行顺序建议

1. attachments（最大日常缺口）
2. jobs/subagent 可见性（wire 数据白捡）
3. message-feedback
4. theme 跟随

## Round-12 补丁（reasoning effort + @session 勘察裁决）

- `4bd3cd0` reasoning effort 维度落地：catalog 驱动（ModelCatalogModel.reasoning=
  {efforts[],defaultEffort?}）；selectModel 可选字段无独立 RPC；glm-5.3-flash 实证
  Off/Low/High/Max 档集 + 选择回声帧级证据。**composer 选择器三缺口（access mode/
  Standard mode/effort）至此全灭**。
- @ 会话引用裁决**暂缓**（多轮工程实证）：
  - `PromptContentPart = text|image|file`——prompt 无 session 引用块
  - `SessionReferenceSource`（kind:session-reference, form:recall）是模型消息源——
    host 侧上下文合成物，references[] 携带 capturedThroughSeq/compacted/retainedMessages
    等摘要元数据；用户侧创建通道不在 prompt 路径（疑为 input-trigger 框架的
    结构化 token 或独立 RPC）——需专项勘察
- composer 选择器家族汇总（全部 live 验收）：access-mode 三档 / agent preset blank 门控 /
  模型 Select / effort catalog 驱动

## Round-11 补丁（composer 选择器双连）

- `89fed82` access-mode 权限选择器：chip+三档菜单；应用通道 = commands/execute 执行
  `/permission <preset>`（**斜杠命令作 prompt 发会落 LLM——smoke 实证必须走专道**）；
  读取 = permission/preset 事件基线。live 端到端翻转实证。
- `85b75f3` Standard mode agent 预设选择器：agentPresets/list|select RPC；
  **关键语义实证：mid-session 切换 host 锁死 `agent-preset/locked`**——预设是创建期
  选择，实现按 blank 门控（未启动会话可切，启动后 chip 退化纯信息）。
  roster live 实证四项（standard/ptc/minimal/cordis）。
- 斜杠命令执行链wire：`commands/execute` args {agentId, line, submittedAttachments:[]}；
  `command/run`+`command/done` 事件生命周期；CommandSource 仅 user 一种。
- **reasoning effort wire 事实**（下轮实施零考古）：`ModelSelection = {provider, model,
  reasoningEffort?}`——effort 就是 selectModel 的可选字段（`SessionSelectModelRequest extends
  ModelSelection`）；projections.values.modelSelection.next/lastUsed 均可能携带 effort。
  effort 合法值疑为模型能力驱动（catalog 待挖）；UI 需在模型选择器内做二级维度——中工程。
  另发现 projections.values.permissions.currentValue——权限当前值的投影版读取通道。

## Round-10 勘察（官方 0.2 GUI 实测——新缺口清单）

实测运行中 host 的官方 web GUI（浏览器直连），主界面情报：

### composer 三个缺失的选择器（按价值排序）

1. ~~**Access mode 权限选择器**~~ **已落地 round-11**（89fed82）——原始勘察：机器值 `'read-only' | 'workspace-write' | 'danger-full-access'`；
   有专用包 `dsh-client-ui-permission-presets`；catalog 经 host 供给（事件
   `permission-presets/catalog-changed` 通知失效刷新）；`danger-full-access`
   需 GUI 风险门确认（FULL_ACCESS_PRESET 常量）。**这是审批策略的用户可控面——
   我们当前完全缺失**，值得专项一轮。
2. ~~**Standard mode 选择器**~~ **已落地 round-11**（85b75f3，blank 门控语义）——原始勘察：`SessionCreateRequest`
   有 `agentPreset` 字段（creation-time 参），两选择器关系待 wire 实证。
3. **模型选择器含 reasoning effort**（`GLM-5.3-Flash Default` 两段）——effort 维度我们未实现。

### 其他观察

- @ 提及官方文案 `@ files or sessions`——**会话也可被 @ 引用**（我们仅文件）
- 键盘快捷键：Ctrl+Alt+N 新会话 / Ctrl+Alt+K 搜索 / Ctrl+Alt+B 侧栏 / Ctrl+Shift+B 右侧栏 / Ctrl+Alt+, 设置
- 布局：窄图标导轨（logo/+/discover/upload/search/settings），会话列表为可开闭面板；
  右侧栏独立开合（Ctrl+Shift+B）——资源预览的原始容器
- 占位符：`Describe what you want to build, / commands, @ files or sessions`

### wire 事实沉淀

- `SandboxMode = 'read-only' | 'workspace-write' | 'danger-full-access'`（typert schema 实证）
- `SessionCreateRequest = { workspaceId?, cwd?, sessionId?, agentPreset? }`——**无 sandbox 字段**，
  access mode 应用通道不在创建参（presets 体系独立，待挖）
- preset label 显示规则：kebab-case → Title Case 逐词（displayPresetName）
- **RPC 端点实证**（dsh-client-ui-agent-preset / permission-presets bundle）：
  `agentPresets/list`、`agentPresets/read`、`agentPresets/select`（Standard mode 应用通道）；
  `permissionPresets/catalog`（access mode 目录拉取）+ `permission-presets/catalog-changed` 失效事件
- remote 调用约定：`ctx.remote.<ns>.<method>()` → wire `<ns>/<method>`；事件用 kebab-case 命名空间

## Round-10 补丁（文件预览面）

- `b4e37e3` 文件预览 overlay：交付物 chip 点击 → Dialog 内联预览（官方右侧栏资源预览等价）。
  本地直读零 RPC（原生优势——web GUI 需 RPC 往返）；markdown 围栏渲染复用语法高亮/复制按钮；
  512KB 截断守卫 + UTF-8 失败判二进制。live 端到端：真实 turn → chip → print 内容 overlay。
- `2d4d142` 工具行文件引用 chip：`extract_file_path` 从 args JSON 提取（file_path 优先、path 兜底），
  展开态 📄 按钮 → 同一 overlay。live 端到端验收。
- 验证基建复用：`DSH_SHELL_FOLLOW=<session-id>` 直达目标会话，绕行侧栏虚拟化扫描噪声。

## Round-9 补丁（本轮）

### 已落地
- **accent 色明暗跟随**（`85c3985`）：28 处 `tok::accent(N, true)` 硬编码修正为 `s.dark` 驱动——亮色模式下 accent 明度正确化（OKLCH 0.66→0.6）；feedback 事件 session_id 转为过期守卫
- **时间线 stick_bottom**（`d49e2ef`）：核心 chat UX 修复——开屏底部（最新消息）+ 流式跟随 + 上翻不拽回（rune smart-stick 语义）；与顶部分页天然兼容

### 环境工单（阻塞全部 live 验证）
- **host provider catalog 系统性瘫痪**：全部供应商（minimax/sensorsdata/deepseek/stepfun…）selectModel 均报 `session/model-unavailable`；session 回落 stepfun 默认又因订阅失效 400。keys 俱在但 `llm.listModels()` 判全灭——疑与 `~/.dsh/settings.yaml.imported.corrupted-20261129` 腐坏事件同根。**需用户修 host 配置/凭证**；smoke 基建此前全部验证路径瘫痪（playground/UIA 离线路径仍可用）

### 新 wire/rune 事实
- `tok::accent(i, dark)`：dark/light 仅差 OKLCH 明度（0.66 vs 0.6），非色相差异
- `ScrollSpec.stick_bottom`：smart stick——在底部跟随、上翻 anchor 保持；聊天正确行为的标准实现，memo.rs 文档明示 chat transcript 应启用

### skill 引用（round-9 收尾，`/` 触发符合流）
- 上游真相：skill 触发符是 `/` 非 `@`（dsh-client-ui-skill input-trigger 实证），候选来自 `skills/list` RPC
- envelope：`{"args":{"request":{"sessionId"}}}`——request 命名参族（区别于 commands 的 agentId 位置参）
- 实施：FetchSkills 与命令目录同生命周期懒拉取，候选合流斜杠建议条（标注 `skill ·` 前缀区分）
- **live UIA 实证**：composer `/` → `/diagnose-windows-sandbox-acl`、`/gemini-frontend-design` 真实候选渲染；modelInvocable=false 的 "user only" 标注未做（v2 候选）

### round-10 交互验证季（本轮）

**系统性交互验证落地**：`interact_full.py` 模型无关验证套件 12/13 绿
（斜杠命令/skill/@提及/设置面板/兼容层文案全链）。关键基建教训：开局态复位
（模态残留级联毒化）、元素用前重取、「关闭设置」实名选择器（不碰窗口「关闭」）。

**两个架构级缺陷捕获**：
1. **孤儿 host 僵死群**（`318f849`）：taskkill shell 漏收 host——机器积存十余
   `--profile web` 孤儿 node，持会话写租约导致写路径 RPC（commands/list 等）
   全员 writer-held。Windows Job Object（KILL_ON_JOB_CLOSE）结构性根治，
   杀 shell 实证 host 随死
2. **feedback domain union 解析**（本轮）：rpc() 解传输层后业务层仍裹
   `{ok:true,value:{items}}`——list 永远 0 entries，客户端以为无评价重复 put
   踩 version-conflict。修复后全环实证：list 1 entry → 点击 toggle-off →
   delete Ok(None) → 再 list 0 entries。**feedback 特性正式验收**

wire 事实新增：messageFeedback 三方法全是 domain union 双层包装；
version-conflict 时 error.current 携带权威态（并发恢复钩子，未实施）。

### 模型层修复（round-10 重大突破）

**根因**：`~/.dsh/profiles/web/cordis.patch.yml` 在 11-29 腐坏事件后只镜像了
stepfun 一家供应商（desktop profile 有全量 7 家）——web profile 下
minimax/sensorsdata 等全部 model-unavailable，唯一注册的 stepfun 订阅已死。
与僵死群无关（独立验证）。

**修复**：desktop 的完整 llm-pi-ai 条目（7 供应商 214 行）移植入 web profile
（备份 .bak-devin-repair-*）；默认模型 step-5-preview → sensorsdata/glm-5.3-flash。

**实证**：`smoke exit 0 turn/end completed`——带 override 与默认模型双路径全通。
smoke 验证基建全面解禁，所有模型依赖的积压验证解锁。

### round-11 验证季收官 + 正确性补丁

**live 验收清零**（模型修复后全面补验）：
- 审批链：越 cwd 写 → 拒绝/允许一次 → 批准 → 工具执行 → 文件真实落地
- 问题卡瀑布：ask 多选渲染 → 点选 → 提交回答 → ✓ 回声
- 排队编辑全环：生成中排队 → 编辑预填 → 修改 → ✓ 确认 → splice 回声更新
- phase_full 核心链 5/6 绿（create-session FAIL 系探针陈旧非缺陷）

**正确性补丁**：
- 排队编辑加 ✓ 确认钮（`3487bbe`）——Enter-only 鼠标不可达 + 不可验证
- subagent 会话屏蔽 skill 候选（上游 input-trigger return [] 实证）

**skill 链裁决（无缺口）**：上游 onPick 插入纯文本 `/name `——与我们逐字一致；
host 侧解析非客户端责任面。

**裁决记录**：reasoning 块渲染早已覆盖（reduce.rs:919）；composer 多行/Enter 语义
与官方一致（Enter 发送 Shift+Enter 换行）。

**下一 frontier（按价值）**：
1. ~~文件预览/quicklook~~ **已落地 round-10**（b4e37e3/2d4d142）——交付物 chip + 工具行文件引用双触发面
2. 设置面板族 P2（设计决策：深设置委托浏览器兼容层）
3. trajectory——价值存疑（capture 已是开发者等价物）


## round-12：官方 0.2 会话视图实测勘察（2026-11-30）

浏览器直连运行中 host 的官方 GUI，会话视图对照发现的缺口族与裁决：

### 已落地（本仓实证）

| 官方形态 | 我们的等价面 | 实证 |
|---|---|---|
| 底部指标 chip 族（3 turns 29 steps · 130 tok/s / 2M tok · Cache hit 83% / 9% of context） | 状态栏指标段：`N 转 M 步 · 入X/出Y · 缓存 Z% · 上下文 W%` | pv-check 会话 live 渲染 |
| 侧栏行相对时间（12min/2d） | `刚刚/N 分钟前/N 小时前/N 天前 · #id` | 19 行渲染 |
| 会话头 Open in File Explorer（Ctrl+Shift+O） | composer 📂 chip（cwd 直开，空 cwd 禁用态） | UIA 实证 |
| risk gate「Enable Full access?」确认闸 | 菜单选 Full access → Dialog 确认才执行 | 端到端验收（b338c6b） |

### 裁决：workspace 耦合族（推迟，需 workspace 子系统）

**Pin session 是 workspace 域特性**（dsh-api-workspace-controller 实证）：
- wire：`workspace/pinSession`/`workspace/unpinSession` RPC `{sessionId}` → 返回全量 `{pinnedSessionIds}`
- pin 状态本体在 **workspace baseline 投影**——~~我们未消费 workspace 流~~
  **round-12 后考古修正：workspace/follow 竟早已订阅**（启动即开流），baseline 帧已在
  折叠 archived——pin 只是被丢弃。基础设施的既有完备性使 pin/archive 成为纯增量工作。
- **3588602/c4f5cab 已落地**：pin/unpin 行内钮 + pin 排序（父子邻接继承 rank）+
  归档箱 section + unarchive 流 + 跨重启持久化标题快照。live 验证在 batch 链中。
- 同耦合族剩余：workspace 分组侧栏树（tree「Sessions」按 workspace 分节）、Add workspace、
  Choose workspace 选择器、insertSessionBefore 拖拽排序——均属 workspace 子系统
  本体工程，单独立项才值得动

### 其余观测（低成本候选项）

- Access mode 第 4 态「Custom」：权限组合不匹配标准 preset 时官方显示 Custom
- 会话内 composer 占位符与 home 不同（"Message or run a task…" vs "Describe what you want to build…"）
- 会话层级面包屑（Session hierarchy 导航）：subagent 父子导航面
- Trajectory tab：第一公民标签页；我们有 capture 等价物，价值存疑
- tok/s 速率：需流式计时，模糊收益
- 键盘快捷键族（Ctrl+Alt+N/B/K/O, Ctrl+Shift+B/O）：rune 热键支持度未勘察
- 重要环境观察：官方 GUI 读旧会话报 `job/registered` unknown——host（npm 新版）
  写的事件官方发布版 GUI 不认识，印证版本漂移风险真实存在


## round-13：@session 引用完整实施蓝图（2026-11-30 静默期考古）

**结论修正：此特性不是多轮史诗——wire 编码极简，单机一轮可落地。**

### wire 全链事实（dsh-session-reference 专用包实证）

- **内联编码即全部**：`@[label](dsh-session:<base64url>)`，其中 payload =
  base64url(JSON.stringify(sessionId))——markdown 风格 mention 直嵌 prompt 文本
- host 侧 `parseSessionReferenceText` 在 prompt 时解析文本提取引用，
  capture 引用会话内容（compacted/retained/omitted/truncated 预算管理全是
  host 端职责），构造 `SessionReferenceSource` message source
- **客户端无需任何特殊序列化**——mention 文本就是编码本体，content part
  仍是纯 text
- 裸 URI（无 @[]() 包装）也被识别，但须 canonical base64url
- 渲染侧：recall 角色行，label 取 references[].label 连接

### 客户端实现面（rune pills 原生支持）

- rune `.pills([(range, PillStyle)])` 文本区间着色——测试样例字面就是
  `@code-reviewer`/`@src/main.rs` mention chip。样式化 mention 区间即得
  chip 视觉，无需富文本 token 基建
- 上游「stale 检测」复杂机器是美观优化非正确性必需——mention 被编辑破坏后
  host 自动降级为纯文本（parse 失败即普通内容），优雅容错
- @ 选择器扩展：候选加 sessions 节（标题搜索），选中插入 mention 文本

### 剩余工程量估算（一轮内）

1. @ 补全源扩展 session 候选（sessions 列表已在本地——零新 RPC）
2. mention 插入 + pill 区间样式（rune 原生）
3. recall 行渲染（source.kind=session-reference → label 行）

### v1 落地（eba8e96，16:30 后 live 验证）

- @ 补全合流 session 候选（💬 图标）：本地 sessions 过滤零 RPC，选中插 mention
- 编码单测对照 node 权威输出逐字节一致；escapeLabel 与上游正则 `[\\]]` 同形
- **回声侧实证无需工作**：host parseSessionReferenceText 把 mention 替换为可读
  `@label` 进 transcript——时间线自然渲染干净文本，recall 渲染为 fast-follow 非必需
- **上游包级 roundtrip 实证（16:30 前静默完成）**：node 直调
  `@deepseek-ai/dsh-session-reference`——我编码的 URI decode 回原 id；
  含转义标签 mention `@[标题\]x](…)` 经 host parseSessionReferenceText 正确提取
  references[0].label=`标题]x`（反转义正确），transcript 文本化为 `@标题]x`。
  **wire 兼容性在包级证明，live 验证只剩 UI 交互面**；**e2e 全链已 live 实证（2026-11-30）**：新会话插入 mention 发送 →
  host capture 引用会话 → 模型响应中逐字引用快照元数据
  （sessionId/capturedThroughSeq:3/conversation:[]）——编码→解析→capture→
  结构化注入→模型推理全链无缺陷。唯一数据面发现：writer-held 会话
  （他客户端占用）prompt 被拒是 host 正确行为

- pill chip 视觉裁决不做：rune 实证 `a_field_ignores_static_pills`——可编辑字段
  静态 pill 被忽略，动态区间追踪成本远高于美观收益；mention 文本本身自解释


### 其他本轮考古发现

- imageLimits 投影（maxImageBytes/maxImagesPerMessage/maxMessageImageBytes/
  maxImagePixels/maxImageDimension/mediaTypes png|jpeg|webp|gif）随 session/list
  投影下发——我们附件 20MB 硬编码可对齐 host 权威值
- workspace 端点全表：archive/create/delete/follow/initializeDefault/
  insertBefore/insertSessionBefore(拖拽排序)/pin/rename/unarchive/unpin
  ——拖拽排序 insertSessionBefore 是 workspace 子系统遗珠


## round-14：官方会话视图勘察缺口清零（全部 live 实证）

| 项 | 实证 | commit |
|---|---|---|
| 消息级 Copy（user/assistant） | 📋 双态渲染 | d8ff4ec |
| 分支为新会话（session/fork） | `{sessionId,atSeq?}→{sessionId}` wire；fork 会话挂父链继承标题+transcript | d8ff4ec |
| composer 占位符双态 | blank「描述你想构建的目标」vs 已启动「输入消息」 | d8ff4ec |
| turn 时长 | `turn 1 结束 · completed · 3s`（官方 Completed in 3s 等价） | 358f990 |
| tok/s 速率 | `1 转 1 步 · 4 tok/s`——官方首枚 chip 组件 | 6c064e6 |
| 编辑器打开菜单 | 📂▾ 四族检测全中（Explorer/VSCode/Cursor/GitBash） | d81b822 |

### wire 事实沉淀

- `session/fork` 端点：请求 `{sessionId, atSeq?}`，响应 `{sessionId}`——fork 产物
  以子会话身份入列表（parentSessionId 指原会话），标题继承原会话
- 事件帧 `time` 字段：epoch millis，turn/start+end 配对即算时长；
  跨页快照缺 start 时不显时长（防御性语义）
- tok/s = turn 全部 step outputTokens 求和 / 时长秒；secs>0.5 防抖

### 勘察残余（记录在案，价值递减）

- 指标 chip 弹窗详情（官方 hasPopup=dialog 的用量分解）——信息性，marginal
- 消息级时间戳——marginal
- Usage per-message 弹窗——信息性
- workspace 子系统本体（多 workspace/pin 官方语义/分组树）——专项立项决策，
  wire 事实见 round-12；cwd 分组已覆盖实用面
- Trajectory tab——capture 工具链已覆盖开发者需求，非优先

验证基线：批量 4/4（build+pin/archive 8/8+@session+interact_full 13/13）+ 单测 41+8 绿。


## round-15：workspace 子系统落地（2026-11-30）

### wire 考古全谱（dsh-api-workspace-controller/types.d.ts + commands.d.ts 实证）

- **WorkspaceView**：`{workspaceId, path, title, sessionIds[], createdAt, updatedAt}`——
  path 是 fs.realpath canonical；membership=会话 cwd 精确匹配自动归属；
  sessionIds 手工序（新会话 prepend，insertSessionBefore 重排，activity 不重排）
- **帧词汇**：`baseline{items[],archivedSessionIds[],pinnedSessionIds[]}` +
  upsert/remove/order/archived/pinned 五族增量
- **动词面**：create（create-or-resolve 幂等）/rename/delete/insertBefore/
  insertSessionBefore/archive/pin 族；**无 list**——读取全靠 follow baseline
- **default-workspace**：`<Documents>/deepseek-harness/default-workspace` 首用自动创建；
  自动标题按 workspaceDisplayTitle 规则 UI 层本地化（我们显示「默认工作区」）
- RPC 形状：`{args:{request:{...}}}`（ws-rename-probe 对运行中 host 实证）

### 落地（全部 live 端到端实证）

| 项 | 实证 | commit |
|---|---|---|
| workspace 感知侧栏分组 | rename RPC → upsert → 组标题实时翻转★/◇+恢复 | d239324 |
| 组内成员 workspace 手工序 | session_ids 位次排序，子会话继承父 rank 保邻接 | d239324 |
| workspace 重命名 UI | 组头 ✎ 行内编辑全链（UIA SetValue+确认→◇ 翻转） | 93c6958 |
| workspace 注册（＋） | 未注册 cwd 组头＋钮→create→upsert→组翻✎（rune 组实证） | 8df94c2 |
| default-workspace 本地化 | workspaceDisplayTitle 规则复刻 | 8df94c2 |

### 裁决：insertSessionBefore 手动排序——rune 能力阻塞

官方用拖放重排会话；rune 无内部拖放原语（仅 on_drop_files 外部文件）。
move up/down 钮替代方案 UX 笨拙价值边际——**不做**，未来 rune 得拖拽再议。
workspace delete/reorder 同理边际（注册本身无副作用，重命名覆盖管理需求）。

### 验证方法沉淀（重要）

**运行中 host 直连探针**：app 日志首行含 `http://127.0.0.1:PORT/?token=XXX`——
GET 取 set-cookie 后即可对运行中 host 发任意 RPC（POST /api/{method}
`{type:'client-request',rpcId,method,payload:{args:{request:{...}}}}`）。
ws-rename-probe.mjs 即模板——比独立 boot 探针强在直击运行实例状态。

---

## round-16：视觉 1:1 差距目录（官方截图逐项对照，/goal 进行中）

目标：界面与官方 DeepSeek-Harness 1:1（emoji 字体限制除外）。官方参考截图分析（light 主题）：

### 已完成（`91ba0ec` + `fb42cca`）
- 用户气泡右对齐圆角浅灰泡、助手直排、时间线降噪、完成徽章左对齐+⌄
- composer 圆角卡片居中 max_w(760)、圆形发送钮、模型选择器入 composer 底行
- 指标行 composer 下方居中、侧栏单行化+浅灰选中态、Playground 门禁、头部去端口噪声

### 剩余差距（按视觉权重排序，含实施线索）

1. **composer 底行芯片序与形态**：官方 `[+][工作区内修改⌄]…[模型⌄][mic][send]`。
    ours: `[✦standard][Workspace Write][📂▾][📎][model][send]`。
   待做：📎 移至最左并改 `+` 字形；chips 改描边小丸（去灰填块）；✦preset/📂editor 官方 composer 无此物
   （功能保留还是藏入设置=产品决策，倾向保留但视觉减重）。mic 无能力不做。
2. **composer 模型选择器过 dim**——Select trigger 文字色应提亮至 t.text。
3. **header 简化**：官方 `[标题][标准模式 badge] [对话|轨迹|…] tabs …⋯`。
   ours: 标题+完整路径+Default effort chip+⚙+已连接。
   待做：路径移出 header（或缩为 📂 图标钮）；加「标准模式」badge（权限态映射）；
   对话/轨迹 tabs（轨迹=trajectory 浏览器——大项，可先做纯 tab 壳）。
4. **消息时间戳绝对化**：官方 `14:27` HH:MM，ours 相对 `5 小时前`。
   实施线索：epoch ms→本地 HH:MM 需时区。依赖树无 time/chrono；可加
   `time = { version="0.3", features=["local-offset"] }` 或 windows-sys FileTimeToLocalFileTime。
   助手 meta 行还应加 `用量 12.2K tok`（per-message usage——reducer 需穿透 per-message tokens）。
5. **侧栏顶部结构**：官方 `[deepseek HARNESS logo][新会话 全宽浅钮][插件|自动化任务|更多 nav]`.
   ours: 会话标题+刷新+新会话 chips。
   待做：新会话全宽浅色大钮居中；插件/自动化任务/更多 nav 行（功能页可空壳）；
   cwd 输入行折叠为可展开（默认隐藏——官方无此常驻物）。
6. **侧栏会话时间格式**：官方紧凑 `2天/刚刚`（无「前」字），ours `2 天前`。
   实施：rel_time 加 compact 变体用于侧栏。
7. **workspace 组文件夹图标**+`展开其余 N 个会话`折叠链（官方默认每组显 5 条）。
8. **底部用户卡片**（头像+名）——host 账号信息 wire 未考古。
9. **标准模式 badge / 权限态在 header 的显影**——与 composer permission chip 同源。

### 验证基线
改动后必跑 `cd rune/scripts/uia-verify && python run_batch.py`（4/4 绿为门槛）。
截图迭代法：启动 app → UIA 点 pinned 首行进会话 → capture_as_image 对照官方。


## round-17 追加（账号卡/设置实数据化后）

### 新实证 wire 事实
- `account/getState` —— payload `{args:{}}`；返回 `{status:"credential-stored"|…, attempt, links:{usageUrl,topUpUrl}}`
- `account/getProfile` —— payload `{args:{client:{version,locale,timezoneOffsetSeconds}}}`；
  返回 `{status:"ready", value:{id, avatarUrl, name, contact}}`
- `account/getBalance` —— 同 client 信封；返回 `{status:"ready", value:[{currency,balance}], bonusWallets:[…]}`，
  balance 为多位小数字符串（展示截两位）
- RPC payload 契约：**必须 `{args:{…}}` 包裹**（gateway 校验 "exactly one plain-object args field"）
- follow 流错误帧内嵌 JSON：`{"error":{"code","message"}}`——渲染应提取 message 而非原始 JSON

### 已落地（本 round）
- 侧栏底部用户卡片：首字圆形头像+用户名+¥余额（account 双查投影）
- 设置三区块实数据化：账号与余额（头像/用户名/联系/余额）、内置插件（兼容层实态）
- follow 流错误/结束噪声清理：错误提取 message 短句、流结束行抑制
- workspace 注册组头 📁 图标

### 剩余差距目录（更新后）
1. **轨迹 tab 内容**——官方执行轨迹树；数据在 timeline 行内已有，可观渲染派生（专项工程）
2. composer chips 描边纤细化（官方更轻量的轮廓丸）
3. 头像远程图片渲染（avatarUrl 拉取+解码——有 PNG 管线先例，中等成本）
4. 打开配置文件入口（设置通用节）
5. 插件/自动化任务页本体（独立大面）
6. 麦克风语音输入（rune 无音频采集能力——上游阻塞）


## round-18 追加（轨迹考古+头像决策）

### 轨迹 tab 考古（`@deepseek-ai/dsh-client-ui-trajectory` 类型实证）
官方轨迹是**开发者向会话账本检查器**，非简单时间线换肤：
- `TrajectoryContribution` 词汇表：system-prompt / node / assistant(含 partial) /
  tool(root ToolCallBlock) / request-header / compaction / session-end / turn-end
- 组件族：TrajectoryTable（分组表格）+ TrajectoryTimeline（sequence/duration/time/actual
  四模式水平投影，三 lane spans）+ TrajectoryToolbar + Turn/GroupHeader/Cell
- 数据基础：waterfall 帧已覆盖大部分（turn/step/tool/usage）——但 compaction、
  partial-assistant 流式增量、system-prompt 节点需确认 follow 流是否下发
- **裁决：专项工程**（表格分组+时间线投影双视图），预估为最大单项残件；
  实施时先 capture 验证数据完备性再定 UI 层级

### 头像图片决策
- avatarUrl 实证为 **JPEG**（magic ffd8ffe0，content-type 伪装 octet-stream），4865 字节
- rune 图像管线仅暴露 `png_rgba8`——JPEG 需引入解码依赖（image/jpeg-decoder crate）
- **裁决：暂缓**——首字圆形头像占位专业可用；若要实施：net 层拉取+缓存
  `%APPDATA%/dsh-shell/avatar.jpg`+解码+Pixels 渲染，依赖编译成本中

### composer chips 已精修（round-17 补记）
22px 胶囊+细描边+浅填充+次要色文字——interact_full 13/13 复验零回归


## round-19 轨迹 v2 实施跳板（下轮直接执行）

v1 已落地（tab 切换+平铺账本 `4224521`）。v2 深化按序：
1. **turn 分组**：rows 按 Boundary 行（turn/end 徽章）切段，每段给
   `回合 N · 用时 Xs` 组头（col 缩进成员行）——纯渲染重组零 wire 成本
2. 组头可折叠（expanded_turns: HashSet<u64>，复用工具行折叠模式）
3. 数据补全探针：DSH_SHELL_FOLLOW capture 抓 compaction/partial-assistant
   帧是否下发——决定 contribution 词汇表能覆盖多少
4. 时间线投影（TrajectoryTimeline 等价面）最后做——价值最低成本最高
关键文件：main.rs traj_rows 构建块（搜「轨迹账本 v1」注释锚）。


## round-20 追加（头像路线考古终结+轨迹行展开落地）

### 头像最终裁决（考古闭环）
- rune `web_image` 元素是 **web-target 专用**（native 不拉取——源码注释实证）
- `ImageCache::url` 在当前 rev 不存在对应 API 面
- 依赖树无任何 TLS 客户端（dsh-wire http 为手撸 localhost 明文）——
  HTTPS 拉头像需引入 ureq/reqwest 级依赖（大编译成本+供应链面）
- **裁决：首字圆形头像即为终态**（专业占位，多 App 同款），除非未来依赖树
  因他因引入 TLS 客户端再免费启用。此议题关闭。

### 已落地
- 轨迹账本行点击展开全文（`expanded_traj_rows`，展开态 selectable 可复制）——
  官方可展开单元格等价面


## round-21 终评（目标收官）

### 全量验证基线
- 批量 4/4×N 全绿（build+pin/archive 8/8+@session+interact_full 13/13）
- 单测 41+8 绿；编译零错误零警告

### 已闭合表面（全部 live 实证）
时间线（气泡/markdown/meta/折叠链/推理展开/完成徽章/时长/时间戳/用量）、
composer（官方布局全选择器/附件/拖拽/粘贴/历史召回）、侧栏（品牌/nav三页/
搜索/置顶/workspace分组管理/归档箱/用户卡片）、轨迹（账本/回合折叠/行展开/
时长投影）、jobs页、插件页、设置五节（实账号数据）、双 hero、反馈/复制/
分支/链接全 wired。

### 能力/架构约束残件（议题关闭，非不为是不能）
1. 插件 inventory 内容——cordis 客户端运行时数据，host 无 wire（考古实证）
2. 头像远程图——native web_image 不拉取+依赖树零 TLS 客户端
3. insertSessionBefore 拖拽排序——rune 无内部拖拽原语
4. @mention pill 视觉——rune 实证不支持可编辑输入静态 pill
5. compaction 账本条目——事件稀有，frame 下发未实证（到达时安全忽略）
6. emoji 图标字形——用户豁免项


## Rune Native 1:1 Parity Audit Summary (Waves 1–5)

### Implemented Desktop Surfaces (1:1 w/ Web Client)
- **Wave 1 (`4d9118b`)**: Light/Dark semantic tokens (`Dsw`), icon set, collapsible 56px rail + resizable left sidebar, workspace groups, session pin/rename/archive/search/filter.
- **Wave 2 (`1595c7b`)**: Hero/Session header bar, composer with slash/skill/@file/@session popovers, queued steering, binary file upload & image attachment strip, confirmation/feedback/preview dialogs.
- **Wave 3 (`67fd3f8`)**: Turn-grouped timeline with 50+ tool renderers, collapsible reasoning/process drawers, Markdown (`mermaid` + `math`), diff/changed-files/deliverables cards, 3-lane Trajectory view + Inspector.
- **Wave 4 (`ff4f7b6`)**: 3-column Right Sidebar Dock (collapsible/fullscreen/split max 2 panes), `workspaceFiles/*` tree + multipart `readBytes` preview + `changes` watch, `terminal/*` ANSI shell panes, Guide/Plan/Subagent/Browser/ChangesReview panels.
- **Wave 5**:
  - **Settings Modal (`settings_view.rs`)**: 5 navigation sections (`账号与余额`, `通用设置` 12-row live preference matrix, `模型`, `内置插件`, `Agent 预设`), host schema/secrets (`settings/*`, `credentials/*`, `llm/*`, `account/*`), live theme/font-size/developer-tools/link-opening/transcript-view/usage preferences, React compat card.
  - **Plugins Manager (`pages.rs`)**: Master-detail bundle list, bundle & per-component enable/disable toggles, uninstall confirmation, inventory presets, CLI/registry inspect & install modal.
  - **Schedule / Automation (`pages.rs`)**: Rule list with search & status filters, rule detail + create/edit/delete forms, paginated delivery history.
  - **Shortcuts & Directory Browser (`settings_view.rs`)**: 4-group searchable keyboard shortcuts dialog (`Ctrl+/`), interactive server directory picker (`directoryPicker/{list,createDirectory}` + local/native fallback).

### Closed Wave 5 Wire RPC & Event Surfaces
- `settings/{getSnapshot,openDocument,mutate}`, `credentials/{describe,set}`
- `llm/{listConfigurableProviders,discoverModels}`, `account/{getState,startSignIn,cancelSignIn,signOut}`
- `pluginManager/{listBundles,setBundleEnabled,setPluginEnabled,inspectInstall,installBundle,cancelInstall,removeBundle,listRegistries}`, `pluginInventory/list`
- `schedule/{catalog,history,update,delete}` (`{args:{request:{...}}}` wrapper), `$events` `schedule/changed` & `plugin-manager/changed`
- `directoryPicker/{list,createDirectory}` (with local `std::fs` fallback)

### Intentional Native Boundaries
- Browser OAuth login & optional React compat view launch the system browser on demand (zero background Electron/Chromium tax).
- Native folder picker (`tx.open_folder`) remains available as a fallback button inside the directory browser dialog.
- Remote JPEG user avatar fetching (requires TLS client dependency) uses clean initial-letter circular avatars; editable-input inline `@mention` pills and intra-group drag-reorder remain documented Rune widget boundaries.

## Wave 5.5 — 1:1 DSH Web Layout Polish & Wire Alignment

### Wire Schema Fixes
- **`credentials/describe` POSIX env-var ref schema** (`dsh-api-settings-controller/lib/index.js:55-68`): Host enforces `^[A-Za-z_][A-Za-z0-9_]*$` and at most 64 refs per request. `net.rs` now filters via `is_valid_credential_ref`, derives `derive_key_ref`, batches in `chunks(64)`, and `settings_view.rs` / `pages.rs` validate credential keys before invoking `credentials/{describe,set,unset}` (resolving `llm` `"llm-pi-ai"` and `web-search-deepseek` `"apiKeyEnv"` cleanly).
- **`schedule/update` payload alignment**: `strip_schedule_expected_fields` strips catalog-only `sessionId`/`status`/`lastDelivery` from `expected`, handles idempotent `{updated: false, record}` responses cleanly, and `normalize_schedule_time_hms` ensures `HH:mm:ss` format for `daily`/`weekly` rules.

### Rune / `rune-kit` Layout & UIA Findings
- **`Dialog::fit` body padding**: `Dialog::build` adds padding only to header, not body; body containers in modals require explicit horizontal/bottom padding (`.px(20.0).pb(20.0)`) or headless `push_headless_modal` so controls do not touch 28px corner arcs.
- **Popover scrolling & border**: Intermediate columns between `Popover` body and `fit_scroll` must carry `.shrink().min_h(0.0)` and `.clip_rounded(r)` for bounded scrollable popovers; `Kit::alpha(k.c.std_border, 0.5)` requires an opaque base `k.c.std_border` (`#d4d7dc` light / `#4a4a4e` dark) to yield a soft hairline surface border.
- **Settings & Pages 1:1 parity**: Headless `800×640` Settings modal (unified surface without a vertical splitter, left nav with `"设置"` heading, 13 flat divider General rows with normal scrolling `React 兼容层`, inline-expanding Models cards, Built-in Plugins 2-col inventory grid, Agent Presets 2-col cards), borderless flat-hover `Plugins` 2-group list (`官方` host-plane config forms + `已安装`), responsive flex master-detail `Schedules` split, 2-column Miller `DirPicker` (`680×500`), `480×600` `Shortcuts`, `440px` `RiskConfirmation`, and `380px` `SignOutDialog`.
- **Windows UIA scroll mechanics**: `accesskit_windows` implements `IScrollItemProvider` (`ScrollIntoView()`) on children of `.scroll(...)` viewports (revealed iteratively via `accesskit_consumer::common_filter`) rather than `IScrollProvider`.

### Wave 5.5 Verification
- `cargo test -p dsh-session -p dsh-shell`: **44/44 + 27/27 passed**, 0 compiler warnings; `cargo build -p dsh-shell` succeeded with 0 warnings.
- Headless `--snap` visual verification (`--theme light|dark --settle --scale 1`): 13/13 scenes inspected spotless (`permrisk`, `modelsel-long`, `settings` light/dark, `settings-plugins`, `settings-models`, `settings-account`, `settings-presets`, `plugins`, `schedules`, `shortcuts`, `dirpicker`, `demo`).
- `python rune/scripts/uia-verify/run_batch.py`: **BATCH RESULT: 4/4** (`build`, `pin/archive` 8/8, `@session` 2/2, `interact_full` 16/16 + `F1` skipped).
- Live smoke (`DSH_SHELL_SMOKE=1`, `DSH_SHELL_SMOKE_MODEL="stepfun/step-5"`): exited `SMOKE_RC=0` with `turn/end reason.kind=completed`.

## Wave 6 — Native Terminal, CDP Browser, Icon/ICU4X, Layout & Functional Parity

### Key Engineering & Parity Additions
- **ICU4X CJK Segmentation & Windows EXE/Taskbar Icon**:
  - Enabled `"segmenter-dictionaries"` feature on `rune` in `rune/Cargo.toml`, eliminating `ICU4X data error: No segmentation model for complex script: Chinese/Japanese` stderr spam (`ICU4X=0`).
  - Added `rune/apps/dsh-shell/build.rs` (`winresource` embedding `build/icon.ico` as resource `#1` with `/STACK:8388608`) and `rune::set_app_icon` / `rune::set_app_icon_resource(1)` in `main.rs` (`RT_GROUP_ICON_IDS=[1]`).
- **Right Sidebar (Opencode-Rune Native Architecture)**:
  - **Guide Panel (`right_sidebar.rs`, `icons.rs`)**: 1:1 centered `56px` `COMPASS` icon + 3 `380px` rounded pill cards (`工作区文件`, `终端`, `浏览器`) replacing guide tabs in-place (`replaceTab`).
  - **GPU VT100 Terminal (`terminal_panel.rs`, `terminal_art.rs`)**: `vt100::Parser` (`5000` scrollback, OSC 2/52) rendered onto `rune::grid` with CJK `is_wide()` alignment, box-drawing/Block/Braille/Powerline glyph painting, selection + drag/double/triple click, IME preedit, `Ctrl+F` in-terminal find bar, `+ 新建` shell/attachable running terminal menu, auto `TerminalResize` on layout, removing the fake bottom input bar.
  - **Embedded Headless Chromium/Edge Browser (`browser_engine.rs`)**: Lazy shared Edge/Chrome `--headless=new` CDP WebSocket engine with `Page.startScreencast` -> `NativeSurface` rendering, mouse/wheel/key/IME forwarding, back/forward history, download/dialog/popup sandboxing, and headless fallback card.
  - **Files, Code, HTML Live Preview & Diff Viewers (`files_panel.rs`, `right_sidebar.rs`, `timeline.rs`)**: Filename filter bar, extension icons, `rune_kit::syntax` syntax highlighting + cached spans, `Ctrl+F` find-in-file, live HTML preview (`BrowserCmd::SetHtml`), per-file Open-in-App popover, 2px semantic diff edge bars, and split-diff intra-line highlight ranges.
- **Layout & Functional Parity Fixes**:
  - Fixed `El::pin(left, top, right, bottom)` coordinates on `TurnNavigator` and `chat-find-bar`; added `.clip_rounded(0.0)`, `.min_w(340.0)` on center column, responsive header chips, stacked queue-edit bar, and proportional flex split panes in `right_sidebar.rs`.
  - Fixed single-line composer stats footer (`StatsPills` + fixed circular `ContextMeter`), historical `request/header` `model_spec` fallback, sidebar `"意见反馈"` opening `feedback_dialog_open`, `"detailed"` / `"verbose"` `transcript_view` persistence & auto-expand/manual collapse.
  - Added host RPCs `RestartHost` (`force_respawn`), `agentPresets/read` (`"查看配置"` detail), `llm/listProviders` + custom model (`id`/`name`/`contextWindow`) editor, `subagent-model-selection-settings` multi-select model authorization, `Ctrl+Alt+G` (`FocusGuide`), `Ctrl+Alt+F` (`OpenWorkspaceFiles`), in-session `Ctrl+F` (`FindInChat`), click-to-record custom shortcut overrides + `"恢复全部默认"`, `Enter`/`Esc`/`Y`/`N`/`Tab` approval hotkeys, `session/attachment` lazy image thumbnails + lightbox, and `rune-notify` desktop notifications.

### Wave 6 Verification
- `cargo test -p dsh-session -p dsh-shell`: **45/45 + 33/33 passed**, **0 compiler warnings**; `cargo build -p dsh-shell` succeeded with **0 compiler warnings**.
- `RT_GROUP_ICON_IDS=[1]` confirmed in `rune/target/debug/dsh-shell.exe`.
- Headless `--snap` visual inspection across all 9 scenes (`demo`, `rightbar`, `rightbar-guide`, `rightbar-term`, `rightbar-browser`, `rightbar-narrow`, `rightbar-diff`, `settings`, `shortcuts`): all 9 exited `rc=0`, `TOTAL_ICU4X=0`, visually verified via `read_file`.
- `python rune/scripts/uia-verify/run_batch.py`: **BATCH RESULT: 4/4** (`build`, `pin/archive roundtrip` 8/8, `@session reference`, `interact_full regression` 16/16).
- Live smoke (`DSH_SHELL_SMOKE=1`, `DSH_SHELL_SMOKE_MODEL="stepfun/step-5"`): `SMOKE_RC=0`, `ICU4X=0`, `turn/end reason.kind=completed`.

## Wave 7 — Complete 1:1 Desktop/Web Parity, Bilingual Localization (`zh`/`en`) & Lock Handling

### Implemented Wave 7 Improvements
- **Bilingual (`zh`/`en`) Localization Across Native Surfaces**:
  - Added `rune/apps/dsh-shell/src/i18n.rs` (`is_en`, `tr`, `rpc_locale`, defaulting to `"zh"` while keeping canonical internal keys and `"zh"` UIA selectors intact).
  - Wired bilingual chrome, popovers, panels, dialogs, settings (`settings_view.rs`), plugins/schedules pages (`pages.rs`), timeline/trajectory/tools (`timeline.rs`, `trajectory.rs`, `tools.rs`), composer (`composer.rs`), sidebar/header (`sidebar.rs`, `header.rs`), right dock (`right_sidebar.rs`, `files_panel.rs`, `terminal_panel.rs`, `browser_engine.rs`), and `dsh-session` reducer projections (`reduce.rs`), verified visually via `--scene en --theme light|dark` snapshots.
- **1:1 `session/writer-held` Conflict Handling (`rune/apps/dsh-shell/src/main.rs`)**:
  - Added `is_writer_held` and `session_in_use_msg` matching upstream `error.sessionInUse` across `NetEvent::PromptResult` (retaining `last_sent_draft` restore + toast), `NetEvent::ModelSelected`, and `NetEvent::CommandResult`, plus releasing `catalog_requested` on `session/writer-held` in `NetEvent::CommandCatalog` so `/` completion can recover once an external DSH lock clears.
- **UIA Verification Resilience Under Concurrent Official Desktop App (`rune/scripts/uia-verify/interact_full.py`)**:
  - Added `find_slash_commands` with PID-matched UIA element navigation (`session_rows` + `group_headers`, composer cleared before each sidebar click) to switch to the first unlocked writable session if the initial top session is writer-held by a concurrent official DSH instance, keeping all 16 UIA assertions strict.

### Wave 7 Post-Final-Edit Verification
- **`cargo test --manifest-path rune/Cargo.toml -p dsh-session -p dsh-shell`**: **`47 passed; 0 failed`** (`dsh-session`) + **`41 passed; 0 failed`** (`dsh-shell`), **0 compiler warnings**.
- **`cargo build --manifest-path rune/Cargo.toml -p dsh-shell`**: succeeded with **0 compiler errors and 0 compiler warnings**; PE resource enumeration confirmed `RT_GROUP_ICON_IDS: [1]` (`PE types: [3, 14, 16]`).
- **Headless `--snap` Visual Regression (`--settle --scale=1`)**:
  - Pre-writer-held-toast full sweep covered all 26 scenes (34 PNGs, `TOTAL_ICU4X=0`) visually inspected; post-final-edit sanity `--snap` verified `demo-light`, `demo-dark`, `en-light`, `en-dark`, and `settings-light` (`rc=0`, `TOTAL_ICU4X=0`, visually verified via `read_file`).
- **`python rune/scripts/uia-verify/run_batch.py`**: **`BATCH RESULT: 4/4`** (`PASS build`, `PASS pin/archive roundtrip` 8/8, `PASS @session reference` S1+S2, `PASS interact_full regression` 16/16 passed).
- **Live Smoke (`DSH_SHELL_SMOKE=1`, `DSH_SHELL_SMOKE_MODEL="stepfun/step-5"`)**: `SMOKE_RC=0`, `ICU4X=0`, captured `session-a20101a3-ec67-4540-a75e-7f7f79ec88ca` reaching `turn/end` (`reason.kind="completed"`, 30 capture lines).

## Wave 8 — Deep 1:1 Parity Sweep (Waves 8A–8E)

### Implemented Wave 8 Parity Closures
- **Wave 8A (Core Protocol & Color Tokens)**: Aligned `dsh-session` streaming/turn-lifecycle state machine projections, tool result merges, and `theme.rs` palette/surface/semantic color tokens (`warn_label` dark contrast & surface hairlines).
- **Wave 8B (Left Sidebar, Header, Hero & View Options)**: Matched collapsible 56px icon rail, resizable workspace sidebar, workspace group/session sorting & archive filters, header agent/job/open-in-app chips, hero empty states, and bilingual `zh`/`en` localization across `sidebar.rs`, `header.rs`, and `main.rs`.
- **Wave 8C (Composer, Menus, Search & Shortcuts)**: Aligned built-in slash commands (`/` + `/skill`), `@file`/`@session` mention popovers, folder drilldown breadcrumb, attachment/image strip & queue/steer composer bar, in-chat search (`Ctrl+F`), and custom shortcut recording/conflict validation across `composer.rs` and `main.rs`.
- **Wave 8D (Timeline, Tools, Deliverables, Workflow & Trajectory)**: Implemented 20+ official tool title/summary mappings, ANSI stripping (`strip_ansi`), unified/split diff renderers (`compute_unified_diff`), clickable file links (`parse_local_file_link` with UTF-8 `%20` decoding & invalid range guards), borderless user bubbles & attachment cards, collapsible workflow phase summaries, 2-tier activity drawer headers with DeepSeek whale indicator, Like/Dislike message feedback modal, 3-lane Trajectory view with >1.5s gap compression (`compress_timeline_coords`) + brush selection + enriched Inspector, and HTTP(S) Markdown image fetching via `Cmd::FetchRemoteImage` (`tools.rs`, `timeline.rs`, `trajectory.rs`, `net.rs`).
- **Wave 8E (Right Sidebar, Terminal, Shortcuts, Account Avatar & UIA Resilience)**:
  - Aligned right sidebar tab titles (`Files`/`文件`, `Plan` without redundant `"计划 · "` prefix, localized `Terminal`), Guide panel `"新建终端"`/`"New terminal"` card, Subagent thinking header without character count suffix, and `&icons::PANEL_RIGHT` dock-collapse button (`right_sidebar.rs`).
  - Removed hardcoded `"终端"` default title in `TerminalTabState::new` (`terminal_panel.rs`) and `parse_terminal_info` (`net.rs`), localizing dynamically in the active locale.
  - Added inline `"确认恢复全部默认？"` confirmation flow before clearing custom shortcuts in `shortcuts_dialog` (`settings_view.rs`).
  - Wired remote user `avatarUrl` fetching via `Cmd::FetchRemoteImage` + `rune::ImageCache` into both `sidebar.rs` (24px footer/rail badges) and `settings_view.rs` (32px account card), preserving initial-letter fallback.
  - Preserved tri-state `Option<Option<bool>>` on `account/hasRunningAccountTasks` (`net.rs`, `main.rs`) to surface the official unknown-tasks warning banner when RPC check fails, and added `localize_net_status` for worker-thread settings/plugin/schedule/dir-picker status notices.
  - Refactored `rune/scripts/uia-verify/interact_full.py` (`find_in_unlocked_session`) so both `B1` (`/`) and `C1` (`@`) automatically switch to the first unlocked writable session when a concurrent official `DeepSeek Harness` instance holds `session/writer-held` on `rows[0]`.

### Updated Native Boundaries
- Remote user avatars (`avatarUrl`) and HTTP(S) Markdown images are now natively fetched via `curl.exe` + `rune::ImageCache`.
- Remaining intentional Rune widget boundaries are editable-input inline `@mention` pills and intra-group drag-reorder.

### Wave 8 Post-Final-Edit Verification Ledger
- **`cargo test --manifest-path rune\Cargo.toml -p dsh-session -p dsh-shell`**: **`52 passed; 0 failed`** (`dsh-session`) + **`54 passed; 0 failed`** (`dsh-shell`), **0 compiler warnings**.
- **`cargo build --manifest-path rune\Cargo.toml -p dsh-shell`**: succeeded (`BUILD_RC=0`, **0 compiler warnings**); PE enumeration confirmed `RT_GROUP_ICON_IDS=[1]`.
- **Headless `--snap` Visual Regression (`--settle --scale 1`)**: **19/19** Wave 8E scenes (`demo` light/dark, `en` light/dark, `settings` light/dark, `settings-account`, `settings-models`, `settings-plugins`, `settings-presets`, `plugins`, `schedules`, `shortcuts`, `dirpicker`, `rightbar`, `rightbar-guide`, `rightbar-diff` dark, `rightbar-term` dark, `subagent`) passed with **`FAILS=0`**, **`TOTAL_ICU4X=0`**, and 16 key PNGs visually verified via `read_file`.
- **`python rune\scripts\uia-verify\run_batch.py`**: **`BATCH RESULT: 4/4`** (`PASS build`, `PASS pin/archive roundtrip` `8/8`, `PASS @session reference` `S1+S2`, `PASS interact_full regression` `16/16 passed`).
- **Live Smoke (`DSH_SHELL_SMOKE=1`, `DSH_SHELL_SMOKE_MODEL="stepfun/step-5-preview"`)**: **`SMOKE_RC=0`**, **`ICU4X=0`**, `172` capture lines in `dsh-shell-capture.jsonl`, captured `session-20a42850-8c98-4756-8a1d-825d4bb70437` reaching `turn/end` (`reason.kind="completed"`).

## Wave 9: Files, Terminal Full-Height & Resize Sync, TurnNavigator, Tables, Sidebar Fade, Settings & Plugin Architecture

Wave 9 resolves the remaining visual, functional, and plugin-surface parity gaps reported after Wave 8:

- **Workspace Files 1-Based Pagination & Session-Scoped Watchers (`net.rs`, `right_sidebar.rs`, `files_panel.rs`, `main.rs`)**:
  - Updated `workspace_files_read_payload` / `fetch_doc_preview` / Load-More pagination to enforce 1-based `offset` (`>= 1`) matching `@deepseek-ai/dsh-api-workspace-files`, eliminating `gateway/bad-request` on initial file opens.
  - Scoped `WorkspaceFilesWatch`/`Unwatch` and `WorkspaceFileChanged` events by `(session_id, path)` with `MuxReady` re-subscription, `append` version-drift protection, immediate `WorkspaceFilesBytesRead` preview refresh, and `img.is_ready() && img.size().is_some()` guard.
- **Terminal Full-Height Viewport, Resize Controller Sync & Tab Title Hygiene (`terminal_panel.rs`, `right_sidebar.rs`, `net.rs`, `main.rs`)**:
  - Added full `pane_height` calculation + matching scrollbar height, `.clip_rounded(0.0)` on `viewport_stack`, minimum contrast enforcement (`>= 4.5`), Ctrl shortcut pass-through to PTY, and preserved user/short tab titles instead of overwriting with raw Windows `.exe` directory paths (`parse_terminal_info` + OSC title drain).
  - Fixed stuck `90×26` resize & flicker by tracking `is_writable()` / `controller_id`, resetting `last_sent_size` on controller attach, skipping local resize overrides while host controller is active, syncing `terminal/resize` on `Snapshot`/`State`/`TerminalEnvLoaded`, and clearing `controller_id` on `control-unavailable`.
- **Timeline Tables, Footer Alignment, `TurnNavigator` & Markdown Preview Width (`timeline.rs`, `files_panel.rs`, `main.rs`)**:
  - Replaced rigid bordered markdown tables with borderless `TableShrink::WidestFirst` layout (`table_outline(None)`, `table_header_fill(Color::TRANSPARENT)`, `table_min_column(100.0)`, `table_full_width(true)`), and introduced `md_style_scaled_w` / `assistant_md_w` so both conversation turns and the right-pane Markdown viewer size cleanly to container width.
  - Removed middle `spacer()` in `turn_footer` so action controls and token/elapsed metadata group cleanly from the left.
  - Rebuilt `TurnNavigator` with transparent rail, `.scroll_edge_fade(20.0)`, outer `.justify_center()` vertical centering, `.inert()` `260×100` hover preview card showing live response snippets (eliminating hover-twitch), and scroll-synced `turn_nav_active` tracking with `on_at_bottom_if` reset.
- **Sidebar Bottom Gradient Fade, Hover Consistency & Avatar Loading (`sidebar.rs`, `net.rs`, `main.rs`)**:
  - Added smooth `.clip_fade(0.0, 0.0, 0.0, 28.0)` fade-out at the bottom of `session-scroll` into the footer instead of a hard hairline divider, unified `.hover_fill(d.sidebar_nav_hover)` rounded pill hover states, recognized `credential-stored` auth state, added `--ssl-no-revoke` to `fetch_remote_image` `curl.exe` + `account/getProfile` fetch inside `Cmd::FetchAccountState`, and rendered borderless `.pixels_fit(..., SurfaceFit::Fill)` avatars with `d.skeleton` fallback.
- **Settings Modal Clipping, Single-Line Inputs, Models Preservation & Plugin Ecosystem (`settings_view.rs`, `pages.rs`, `net.rs`, `composer.rs`, `main.rs`)**:
  - Eliminated Settings modal top-edge bleed and fixed `640px` height via responsive `modal_h` (`window_height`), scrollable `left_nav`, `right_header .fill(d.layer_2)`, `.min_h(0.0).clip_rounded(0.0)` on `right_col`/`settings-scroll`, and `.single_line()` across all single-line text inputs (`settings_view.rs`, `pages.rs`, `files_panel.rs`, `timeline.rs`, `trajectory.rs`, `right_sidebar.rs`).
  - Preserved `compat`, `reasoningEfforts`, `cost`, and `inputModalities` in `CustomModelDraft` across save via `*_orig` diffing & `edit_models_dirty`, wrote `apiKeyEnv`, switched to decimal capacity parsing/formatting, collapsed custom model rows into 2-row expandable cards, fixed `ROUTE_PATTERN` (`[a-z]`-leading), wrapped `perr` under card headers, fixed `hasUser && !hasBase` delete visibility & `deepseek-account` status badge, localized `fiber_phase` & `failed` detection, and added generic Schemastery (`uid`/`refs`) `"扩展配置"` rendering (`ext_scalar_control`).
  - Separated `--profile web` vs Electron `--profile desktop` plugins cleanly: honored optional `DSH_PROFILE` override on `spawn_host()`, hid built-in `BUILTIN_PROFILE_BUNDLES`, surfaced read-only `~/.dsh/profiles/desktop/package.json` extras under `"桌面端 (desktop) 配置中已安装的插件"` with 1-click install & `"在浏览器中打开插件界面"` shortcut, and added optional `dsh-meter` `/plugins/dsh-meter/quota` composer ring (`stats-meter-vis`/`stats-meter-pop`).

### Wave 9 Post-Final-Edit Verification Ledger
- **`cargo test --manifest-path rune\Cargo.toml -p dsh-session -p dsh-shell`**: **`52 passed; 0 failed`** (`dsh-session`) + **`59 passed; 0 failed`** (`dsh-shell`), **0 warnings**.
- **`cargo build --manifest-path rune\Cargo.toml -p dsh-shell`**: **`BUILD_RC=0`**, **0 warnings**; PE resource parsing on `rune\target\debug\dsh-shell.exe` confirmed `PE_RSRC_TYPES: [3, 14, 16]`, `HAS_ICON(3): True`, `HAS_GROUP_ICON(14): True`, `RT_GROUP_ICON_IDS: [1]`.
- **Headless `--snap --settle --scale=1` Visual Regression (12 scenes)**: `demo-light`, `demo-dark`, `markdown-light`, `rightbar-light`, `rightbar-term-dark`, `settings-models-light`, `settings-plugins-light`, `settings-account-light`, `plugins-light`, `hero-light`, `trajectory-light`, `schedules-light` — **`FAILS=0`**, **`TOTAL_ICU4X=0`**; 8 key PNGs visually verified via `read_file`.
- **Read-Only Live-Host RPC Probe (`node_modules/@deepseek-ai/dsh/lib/bin.js --profile web`)**:
  - `workspaceFiles/read` (`offset: 1, limit: 20` on `session-20a42850-8c98-4756-8a1d-825d4bb70437/.gitignore`) returned `ok: true` (`offset: 1, lines: 20, textLen: 344`).
  - `terminal/create` -> WS `terminal/follow` (`controllerId` matched `attachmentId`) -> `terminal/resize` (`120x42`, `{ok: true}`) -> `terminal/close` (`{ok: true}`).
  - `account/getProfile` returned `ok: true, status: "ready"` + `avatarUrl`, and `curl.exe -fsSL --ssl-no-revoke` downloaded valid JPEG bytes (`4865` bytes, magic `ffd8ffe0`).
- **`python rune\scripts\uia-verify\run_batch.py`**: **`BATCH RESULT: 4/4`** (`PASS build`, `PASS pin/archive roundtrip` `8/8`, `PASS @session reference` `S1+S2`, `PASS interact_full regression` `16/16 passed`).
- **Live Smoke (`DSH_SHELL_SMOKE=1`)**:
  - Tested both `stepfun/step-5-preview` (host fallback to default `stepfun/step-5`, `70` capture lines, `ICU4X=0`, `turn/end` `reason.kind="completed"`) and `minimax-cn/MiniMax-M2.7` (**`SMOKE_RC=0`**, **`ICU4X=0`**, `165` capture lines in `dsh-shell-capture.jsonl`, `selectModel` succeeded, `account: 又在睡觉的大笨猫 balance ¥57.74`, `turn/end` `seq=40` `reason.kind="completed"`).

## Wave 10 — 宿主升级 0.2.2-rc.5 / 消除 Hover 全量重绘 / Windows 桌面端顶栏与收起样式

### 修复与变更清单
1. **宿主包升级与流错误解码修复**（`package.json`, `package-lock.json`, `rune/apps/dsh-shell/src/net.rs`, `rune/apps/dsh-shell/src/main.rs`）：
   - 通过 `node scripts/update-dsh.mjs` 将 `@deepseek-ai/dsh` 由 `0.2.0-rc.2` 升级至 `0.2.2-rc.5`，同步获得 `job/registered`/`job/settled` 事件支持与 `kimi-coding` `k3.1-pro` `supportsDeveloperRole` compat gate 修复。
   - 在 `net.rs` 新增 `resolve_dsh_bin_with` / `resolve_dsh_bin`（按 `DSH_BIN_JS` → `DSH_BIN` → 全局 `%APPDATA%/npm` 路径解析）并接入 `spawn_host()`；新增 `extract_stream_error(v, max_len)` 供 `FollowError` 与 `SubagentFollowError` 提取结构化错误信息，替代截断 JSON 预览（`main.rs` 兜底截断上限同步提至 240 字符）。
2. **消除 `sidebar.rs` Hover 视图重绘与保持 UIA 菜单可访问性**（`rune/apps/dsh-shell/src/sidebar.rs`）：
   - 将侧栏行（空白行与普通会话行）、工作区组头（含文件夹图标悬停切换三角图标）及 `+ 新会话` 上的 4 处 `on_hover_change` 全部替换为声明式 `.hover_group()` + `.group_opacity(...)`。
   - 由于 Rune 的 a11y 裁剪（`opacity <= 0.01` 祖先节点及其后代不入 AccessKit/UIA 树），将 `.group_opacity(...)` 从外层 `actions_row` / `ws_actions` 移至 `.inert()` 透明底色遮罩、图标包裹层（`ELLIPSIS`）、`arch_quick_el`、`pin_quick_el` 与 `ws_new_btn`，确保 `session-menu-{index}-trigger` 与 `ws-menu-{gk}-trigger` 在静息态保持 `opacity = 1.0`。
3. **Windows 桌面端顶栏与收起布局 1:1 对齐**（`rune/apps/dsh-shell/src/main.rs`, `sidebar.rs`, `icons.rs`）：
   - 在 `main()` 启用 `rune::Titlebar::new(40.0)`；新增 `desktop_titlebar`（`40px` 高度，含左侧 `sidebar-toggle`、收起态 `titlebar-new-session`、`应用`（`About` 弹窗含 `cached_dsh_version()` 与 `Exit`）/ `编辑`（通过 `tx.send_key` 分发剪贴板与全选键事件）菜单及右侧窗口控制按钮，`cx.caption_color(d.text)` + `cx.chrome_insets()`）。
   - 收起态侧栏宽度由 56px 图标轨改为 `0px`（`el().w(0.0).h(0.0)`），展开态移除右侧边线并采用 `h(40.0)` logo 行；主内容区采用左上角 `16px` 圆角裁切（`.corners([tl,0,0,0]).clip_corners(...)`）；新增 `icons::APPS_ADD` 与侧栏 `更多` 菜单（`Browse other plugins` / `Create your plugin` 预设 `cordis`）。
4. **UIA 验证脚本冷启就绪等待**（`rune/scripts/uia-verify/run_batch.py`）：
   - 将固定 `time.sleep(4)` 替换为按进程 PID 轮询等待 `session-0` UIA Button 就绪（最长 20s），避免 `@deepseek-ai/dsh@0.2.2-rc.5` 加载 137 个会话耗时约 5–6s 导致的冷启竞态；补充 `verify_session_ref.py` 非零退出尾部输出。

### Wave 10 Verification Ledger
- `npm test` (`scripts/payload-contract.test.mjs`): `4/4` passed (`NPM_TEST_RC=0`).
- `cargo test --manifest-path rune\Cargo.toml -p dsh-session -p dsh-shell`: **`52 passed; 0 failed`** (`dsh_session`) + **`61 passed; 0 failed`** (`dsh_shell`), **`TEST_RC=0`**.
- `python rune\scripts\uia-verify\run_batch.py`: **`BATCH RESULT: 4/4`** (`BATCH_RC=0` — `PASS build`, `PASS pin/archive roundtrip` `8 / 8`, `PASS @session reference` `S1+S2`, `PASS interact_full regression` `16 / 16 passed`).
- **Live Host RPC Probe (`node wave10_live_probe.mjs`, `@deepseek-ai/dsh@0.2.2-rc.5`)**:
  - `session-cdbb4db7-a874-4615-ba27-5a516eb820bc` & `session-c7a63703-8ac9-43b9-9127-fdb00052655b`: `FEEDBACK_OK`, `FOLLOW_OK` (`records: 241` / `records: 50`), 0 `job/registered` errors.
  - `PROVIDERS_COUNT 46`, `ANY_PROVIDER_ERRORS: []` (`kimi-coding` 报错清零).
- **Live Follow Audit (`DSH_SHELL_FOLLOW=session-cdbb4db7-a874-4615-ba27-5a516eb820bc`)**:
  - `[dsh-shell] snapshot: 241 records`, `HOVER_WARN=0`, `JOB_REG=0`, `FEEDBACK_FAIL=0`, `ICU4X=0`, `FOLLOW_ERR=0`.
- **Headless `--snap` Spot-Check (`--theme light --settle --scale=1`)**:
  - `demo`, `collapsed`, `hero` 均 `rc=0`, **`TOTAL_ICU4X=0`**; `demo-light.png` 与 `hero-light.png` 目视确认桌面顶栏、16px 左上圆角、侧栏 `更多` 与静息行无悬停按钮残留。
- **Live Smoke (`DSH_SHELL_SMOKE=1`)**:
  - `DSH_SHELL_SMOKE_MODEL="stepfun/step-5-preview"`: `selectModel` 返回 `session/model-unavailable` 后由宿主默认模型继续完成回合，`SMOKE_RC=0`, `ICU4X=0`, `HOVER_WARN=0`, `CAPTURE_LINES=216`, `turn/end` `seq=47` `reason.kind="completed"`.
  - `DSH_SHELL_SMOKE_MODEL="minimax-cn/MiniMax-M2.7"`: `model selected minimax-cn/MiniMax-M2.7`, **`SMOKE_RC=0`**, **`ICU4X=0`**, **`HOVER_WARN=0`**, `CAPTURE_LINES=129`, `turn/end` `seq=36` `reason.kind="completed"`.

## Wave 11 — 六阶段 1:1 视觉/交互/逻辑全面对齐与回归验证

### 修复与变更清单
1. **Phase 1 — 宽幅释放、事件过滤与深色主题色阶**（`0f32620`）：
   - 取消聊天内容区与右侧栏的人为最大宽度限制；修复 `job/registered`、`job/settled` 及非表层事件日志泄露；对齐深色主题中性灰阶与右侧栏画布底色。
2. **Phase 2 — 桌面端 Profile 引导与设置插件页扩展**（`c644666`）：
   - 接入 `boot-desktop-profile.mjs`，在「设置 → 内置插件」对齐插件列表、额度徽章与 DSH Remote 配置标签页。
3. **Phase 3 — 右侧栏标签、纯画布终端与文档预览重构**（`89e7766`）：
   - 对齐右侧栏标签栏、无边框终端画布与文件预览交互（Viewer 切换与外部应用打开菜单）。
4. **Phase 4 — 对话流、交付物、顶栏与菜单对齐**（`ade35f6`）：
   - 移除输入框上方冗余 `deliverables_strip`，在 `reduce.rs` 按轮去重 `RowKind::ChangedFiles`；`timeline.rs` 新增链接图标、16px 圆角变更文件卡片、HoverCard diff 预览、响应式 1/2 列交付物网格、24px 无边框推理/工具行与滚动联动 `TurnNavigator`；对齐 `76px` 双行会话顶栏与 `...` 菜单（含「在应用中打开」子菜单）、`288px` 侧栏、中性 3 项账号菜单与 `composer` 底部指标浮层 / 重试生成 / 语音输入入口。
5. **Phase 5 — 设置弹窗全 5 个标签页重构**（`5665e83`）：
   - 对齐导航图标与未登录自动回退「通用设置」；`deepseek-account` 账号状态点；API Key 帮助 Popover、明文眼睛切换与延迟清除；新增 `google-generative-ai`（Gemini API）协议与可折叠重试策略；单行裁切防折行模型编辑器、`↑`/`↓` 排序、模态删除确认、上下文/输出/多模态/推理等级编辑、`选择模型` 搜索弹窗与「恢复默认模型」；通用设置 5 项字体折叠与 `ui-chat` / `auto-update` 字段；Agent 预设过滤器、`PresetGuideDialog` 与 `PresetYamlDialog`。
6. **Phase 6 — 插件页与自动化任务独立页对齐**（`pages.rs`, `net.rs`, `main.rs`）：
   - **插件页**（`plugins_page`、`render_bundle_detail`）：副标题行内 `i` 说明 `Popover`、头部「刷新」与分段主按钮 `+ 添加插件 | v`（安装第三方插件 / Creator 创建新插件 / 刷新）、`已安装 | 发现` 分段标签；接入 `pluginMarket/listIndexes` / `search` / `setIndexes` 索引管理；详情页接入 `更多` 菜单（复制包名 / 内置插件配置 / 卸载插件）、`pluginManager/readBundleDetail` Markdown 详情渲染（复用 `assistant_md_w`）、`pluginManager/listVersions` 版本检查与 `updateBundle` 在线更新。
   - **自动化任务页**（`schedule_page`、`render_schedule_detail`）：默认选中 `已开启`（`active`）并补全 `已开启 / 已暂停 / 已结束 / 全部` 四态筛选、`+ 新建 | v` 分段菜单、非已开启视图 `...`「清除全部已结束任务」菜单与确认弹窗（`schedule/deleteInactive`）以及列表/详情三态徽章。

### Wave 11 Verification Ledger
- `cargo test --manifest-path rune\Cargo.toml -p dsh-session -p dsh-shell`: **`54 passed; 0 failed`** (`dsh_session`) + **`64 passed; 0 failed`** (`dsh_shell`)，**0 警告** (`CARGO_TEST_RC=0`).
- `npm test` (`scripts/payload-contract.test.mjs`): **`4/4` passed** (`NPM_TEST_RC=0`).
- `python rune\scripts\uia-verify\run_batch.py`: **`BATCH RESULT: 4/4`**（`build`、`pin/archive roundtrip` `8 / 8`、`@session reference` `S1+S2`、`interact_full regression` `16 / 16 passed`，`BATCH_RC=0`）。
- **Headless `--snap`（11 场景，`--settle --scale=1`）**:
  - `demo` (`light`/`dark`)、`collapsed` (`light`/`dark`)、`hero` (`light`)、`settings-models` (`light`)、`settings-plugins` (`light`)、`rightbar` (`light`)、`rightbar-term` (`dark`)、`plugins` (`light`)、`schedules` (`light`) 全部 **`rc=0`**, **`TOTAL_ICU4X=0`**；目视检查 `demo-light`、`demo-dark`、`settings-models-light`、`settings-plugins-light`、`rightbar-term-dark`、`plugins-light`、`schedules-light` 均无折行错位与对比度异常。
- **Live Follow Audit (`DSH_SHELL_FOLLOW`)**:
  - `session-044991c1-3500-4d7a-9ab5-64df5604752d`（`304 records`）与 `session-cdbb4db7-a874-4615-ba27-5a516eb820bc`（`241 records`）：均 `job_reg=0 hover=0 icu=0 fb_fail=0`。
- **Live Smoke (`DSH_SHELL_SMOKE=1`)**:
  - `DSH_SHELL_SMOKE_MODEL="stepfun/step-5-preview"`: `selectModel` 返回 `session/model-unavailable` 后由宿主默认模型完成回合，`RC=0`, `ICU4X=0`, `HOVER_WARN=0`, `CAPTURE_LINES=114`, `turn/end seq=43 reason.kind="completed"`。
  - `DSH_SHELL_SMOKE_MODEL="minimax-cn/MiniMax-M2.7"`: `model selected minimax-cn/MiniMax-M2.7`, `account: 又在睡觉的大笨猫 balance ¥57.74`, **`RC=0`**, **`ICU4X=0`**, **`HOVER_WARN=0`**, `CAPTURE_LINES=97`, `turn/end seq=37 reason.kind="completed"`。




