# Parity Ledger：dsh-shell vs 官方桌面客户端

> 方法论移植自 opencode-rune 的 upstream-sync ledger：逐功能对拍，每条目记录状态与证据日期。
> 状态：**same**（行为一致）/ **differs**（有差异，须注明理由）/ **ours-only**（我们没有）/ **degraded**（有但弱化）/ **not-run**（未对拍）/ **n/a**（官方有但显式排除，见计划边界）
> 对拍基准：官方 Electron 桌面版 `@deepseek-ai/dsh` 0.2.x + 本仓库 Tauri 壳。

## 评级图例（优先级）

- **P0** = MVP 必须（dogfood 阻塞项）
- **P1** = MVP 应当（显著影响日用体验）
- **P2** = Phase 3 扩展
- **X** = 显式排除（计划边界外，inline React 插件等）

## 1. 会话核心链路

| 功能 | 官方包/机制 | 优先级 | 状态 | 证据/备注 |
|---|---|---|---|---|
| 会话列表 | ui-sidebar / session/list | P0 | **same** | 切片实证 2026-11-29（标题取自 projections） |
| 新建会话 | session/create | P0 | **same** | 切片实证 |
| 发送 prompt | session/prompt + composer | P0 | **same** | Enter 发送、Shift+Enter 换行 |
| 时间线渲染（user/assistant 消息） | ui-conversation | P0 | **same** | 按 step 完整渲染；无逐 token 流（协议本身不支持，官方亦同） |
| 工具调用/结果渲染 | ui-tool | P0 | **degraded** | 通用行渲染，无按工具专用卡片 |
| 思考过程（reasoning）渲染 | ui-conversation | P1 | **not-run** | 块存在，渲染未对拍 |
| 系统提示/注入上下文 | host injected | P0 | **same** | 折叠为日志行（正确决策——官方也不展示） |
| turn/step 状态指示 | ui-session-status | P0 | **not-run** | working 指示器进行中（UX round 2） |
| 权限审批问答 | ui-approval + waterfall | P0 | **not-run** | wire 闭环已实证；UI 进行中 |
| 会话重命名 | session/rename | P1 | **ours-only** | wire helper 待验证 |
| 会话归档/删除 | workspace/archiveSession | P1 | **ours-only** | |
| 会话搜索 | session/search | P2 | **ours-only** | |
| 历史分页 | snapshot hasMore + session/page | P1 | **ours-only** | wire 调查待做 |
| 会话 fork | session/fork | P2 | **ours-only** | |
| 取消生成 | session/cancel | P0 | **ours-only** | |
| queue/steer 模式 | session/prompt mode | P1 | **degraded** | 硬编码 queue |
| @引用/斜杠命令 | ui-input-trigger / ui-commands | P1 | **ours-only** | |
| 草稿/历史/inbox 队列 | composer 增强 | P2 | **ours-only** | |

## 2. 模型与账户

| 功能 | 官方包 | 优先级 | 状态 | 备注 |
|---|---|---|---|---|
| 模型目录/选择 | ui-model-selection + session/modelCatalog,selectModel | P1 | **ours-only** | wire 已实证可用（stepfun） |
| reasoning effort 选择 | 同上 | P2 | **ours-only** | |
| API key 管理 | ui-settings-models + credentials/set | P1 | **ours-only** | |
| 账户登录/余额 | ui-connector-account | P2 | **n/a** | deepseek-account 场景，低频 |
| subagent 模型配置 | ui-settings-subagent | P2 | **ours-only** | |

## 3. 工作区与文件

| 功能 | 官方包 | 优先级 | 状态 | 备注 |
|---|---|---|---|---|
| 工作区列表/切换 | workspace/* | P0 | **ours-only** | 切片无工作区概念——**dogfood 阻塞** |
| 文件树/引用 | ui-sidebar-files + workspaceFiles/list | P1 | **ours-only** | |
| 文件预览/打开 | ui-sidebar-documentpreview | P2 | **ours-only** | |
| 附件上传（图片/文件） | ui-attachment + session/attachment | P1 | **ours-only** | multipart 未实证 |
| workspace/changes 通知 | 事件 | P1 | **ours-only** | 事件已观察到 |
| 目录选择器 | ui-directory-picker-* | P1 | **ours-only** | |

## 4. 终端

| 功能 | 官方包 | 优先级 | 状态 | 备注 |
|---|---|---|---|---|
| 终端面板 | ui-sidebar-terminal + terminal/* | P1 | **ours-only** | xterm 级别成本高；vte 类 Rust 方案待评估 |
| 任务（job）面板 | ui-jobs + job/* | P2 | **ours-only** | |

## 5. 插件与扩展

| 功能 | 官方包 | 优先级 | 状态 | 备注 |
|---|---|---|---|---|
| React 插件 inline 渲染 | ui-renderer + slots | X | **n/a** | 永久排除（计划边界） |
| React 插件页面/面板 | 同上 | X | **n/a** | Phase 4 兼容岛，另轨 |
| 插件市场 | ui-plugin-market | X | **n/a** | 同上 |
| Luau 插件系统 | （不存在于官方） | P2 | — | 我们的独有路线，Phase 3 |

## 6. 壳层与系统

| 功能 | 机制 | 优先级 | 状态 | 备注 |
|---|---|---|---|---|
| 中文 IME | OS + rune-edit | P0 | **same** | Spike 0.2 全项 PASS |
| 断线重连/状态重建 | connection 层 | P0 | **ours-only** | dogfood 阻塞 |
| Host 崩溃恢复 | sidecar 管理 | P0 | **degraded** | 孤儿进程风险已识别 |
| 窗口状态持久化 | shell | P2 | **ours-only** | |
| 快捷键体系 | ui-shortcuts | P1 | **ours-only** | |
| 系统通知 | ui-account-notifications 等 | P2 | **ours-only** | |
| 主题（明暗） | ui-theme | P1 | **degraded** | 硬编码暗色 |
| 设置面 | ui-settings* | P1 | **ours-only** | |
| 语音输入 | ui-settings 等 experimental | X | **n/a** | experimental bundle |

## 当前统计（2026-11-29 基线）

- P0 项 same/degraded: 5/10；其余 ours-only/not-run
- **dogfood 三大阻塞**：工作区概念缺失、权限审批 UI（进行中）、断线重连

## 对拍记录区

> 每次对拍在此追加一行：`日期 | 功能 | 官方版本 | 结果 | 证据`

| 日期 | 功能 | 官方版本 | 结果 | 证据 |
|---|---|---|---|---|
| 2026-11-29 | 会话核心链路垂直切片 | 0.2.0-rc.2/alpha | same（切片级） | rune/replay-final.png |
| 2026-11-29 | 权限 waterfall wire 闭环 | 0.2.0-rc.2 | same（协议级） | probe 日志 approval/decided→completed |

## 性能基线（2026-11-29，release build，Intel Arc Pro B50 / Dx12）

| 指标 | 预算 | 实测 | 状态 |
|---|---|---|---|
| 单文件 exe 体积 | — | 24.4 MB | 参照用（无运行时依赖，sidecar 外置） |
| 空闲内存（不含 sidecar） | < 150 MB | **83 MB** | ✅ 绿 |
| 冷启动（shell 自身） | < 1.5 s | 待精确测量（headless debug: gpu init 880ms + first frame 744ms；release 更快） | 观察中 |
| 用户感知启动 | — | host 启动主导（node boot 2-10s）；但窗口先出现再连接，感知良好 | 架构性缓解 |

## Round-2 进展（2026-11-29 下午，双轨并行）

### wire/host 轨道（已提交 7f3922f）

- **重大事实纠正**：waterfall 批准值是字符串词汇表 `"allowed-once"/"rejected"/"cancelled"`，非布尔——spike-0.1 的 `true` 实证是假阳性（fail-closed 归一化为 unavailable）。wire-facts.md 已就地纠正。
- typed Client 全覆盖：rename/cancel/fork/page/search/modelCatalog/selectModel/skills/list/workspace CRUD+follow，全部 live 实证。
- session/page 语义钉死：throughSeq 含端点、beforeSeq 排他、分页配方 beforeSeq=当前页最老 seq、chain==full 验证。
- session/search 部署默认关闭，overlay `--patch` 可启；真实 home 因新版事件中毒不可索引（Phase 2 search UX 受阻）。
- mux 终结事件+通道断开、keepalive 可选、connect_retry 退避；host stderr ring buffer、spawn_ext。
- codegen 结论：**可行，建议做**（53/72 机械，原型 live 验证，覆盖表集中）。
- 第二 waterfall 家族发现：`user-questions/request`（ask_user_question 工具）——需要独立 UI，应答形状未探。

### shell UX 轨道（已提交 09a5501/a5e016b/c3ff3ff/cc1ddfa）

- 审批卡 UI 全链路：waterfall 帧 → 时间线卡片（工具名/理由/Approve/Deny）→ `$events/result` 应答 → approval/decided 就地折叠。headless 视觉证据 round2-approve/deny.png。
- working indicator：step/start→end 生命周期，工具相位切换。
- tool-call 去重（assistant 内容块 vs tool/call 事件双向合并）、稳定行键、分页 prepend + 顶部自动加载。
- turn-abort 语义实证（cancel-probe）：aborted 双层嵌套 reason；assistant/attempt 两种实证变体记录。
- 22/22 reducer 测试（round-1 为 9）。
- **未完成**：markdown 渲染（task 7）；live UI 审批闭环的人工点击验证（协议层已实证，UI 层 headless 已证）。

### Round-2 集成验证（smoke live，2026-11-29 18:01）

- 启动链全绿：host-ready→auth→booted→mux-ready→48 会话列表→建会话→prompt accepted→snapshot→**完整 turn 生命周期事件全部到达**（tool/result、step/start+end、assistant/message、turn/end）。
- **初判误报，已纠正**：日志尾部的 `transport-error os error 10054` 不是空闲重置——smoke 模式本无自动退出（源码确认无 exit 逻辑），90s timeout 强杀进程树 → host 被 drop 杀掉 → mux 在 teardown 中报 reset，属正常关闭时序。**完整 turn 生命周期在 kill 前早已全部到达，集成无缺陷**。
- round-3 真实工单（不变）：mux 断连重连+会话重同步（真实网络/host 故障场景）、writer 线程退出卫生（wire agent 已记录阻塞形态）、host 崩溃 UX。

### Round-3 首批：markdown 渲染（2026-11-29 晚，已落地）

- rune-kit `markdown` feature 集成（pulldown-cmark 后端）；assistant 文本行全面 markdown 化，reasoning/user 保持纯文本。
- 视觉证据 `rune/round2-markdown.png`：标题、有序/无序列表、**表格**（表头底色）、行内 code、代码块（深底+正确软换行）、blockquote、链接、中文混排全部正确。
- 23/23 测试绿，编译零警告；memo 键修复防止重渲染。

### Round-3 全批落地（2026-11-29 深夜，A–E 五工单全实证）

**工单 A — smoke 自动退出**（34997d1）：`smoke_exit` 状态机（0=completed / 1=error·abort / 2=硬超时 `DSH_SHELL_SMOKE_TIMEOUT` 默认 120s / 3=boot 链失败）；`turn_end_kind` 同时扫增量事件帧与快照 records（重同步场景终局只在快照里）；`SharedHost`（`Arc<Mutex<Option<HostProcess>>>`）+ `kill_shared_host` 幂等原语，UI on_close 与 net 共用。实证：完整链 boot→auth→mux→建会话→prompt→turn/end completed → **exit 0 + host reaped 无孤儿 node 进程**。

**工单 B — writer 线程退出卫生**（34997d1）：mux writer 250ms tick 检查 `dead: AtomicBool`；reader 终止路径置 dead + `shutdown(Shutdown::Both)`——在飞行中的 writer send/flush 快速失败；对称修复读线程僵尸形态（消费方 drop 后空闲连接 read 永阻塞——写线程退出路径上的 shutdown 唤醒它）。读循环重构为 loop-returns-terminal-event 避借用冲突。12/12 wire 测试绿含 3 个退出卫生回归测试（双线程端到端 EOF 证据）。

**工单 C — mux 断连重连 + 会话重同步**（3e44ca1）：`MuxConn` 状态机（Live{mux,events_sid,follow_sid} vs 重连中）；mux 死亡 → 退避自动重连 → 重开 `$events` → 重 follow 当前会话——**opening snapshot 本就是权威全量**，reducer snapshot 折叠前清空 rows 即天然正确的重同步语义。UI：Conn::Reconnecting、时间线日志行、waterfall 随连接作废清空、PageLoaded 过期守卫（through_seq 失配丢弃）。测试钩子 `DSH_SHELL_MUX_KILL_AFTER=<ms>`。附带修复：`Timeline::push` 公开化——直接 rows.push 的行 id 全 0 导致 view key 撞车。实证：kill at 12s 中段 → 重连 0 失败 → 重同步 → turn completed exit 0；capture 恰好 2 个快照。24/24 reducer 测试。

**工单 D — host 崩溃 UX**（c3dd65e）：重连尝试前检查 host 活性（try_wait）——检出即走重生链（reap → 重 spawn 参数单源 → 重认证新 port/token → port/cookie 热更新）；重认证失败杀新生 host 回退整链（不留未认证半态）；NetEvent::HostRestarting/HostRestarted。dsh-host 新增 `pid()` 供精确故障注入。**真实 taskkill 实证**（非测试钩子）：pid 39224 被杀 → mux transport-error 10054 → 死亡检测 → respawn pid 50728 port 63626 → re-auth → 重连 → 重 follow → **turn/end reason.kind=interrupted** → exit 1。关键实证发现：host 重启后为中断的 turn 落 interrupted 终局——turn 不无声悬挂，客户端无需干预；会话数据由 $DSH_HOME 落盘保住。

**工单 E — user-questions waterfall UI**（f0a08d9）：wire 形状实证（探针 capture）——`request.questions[]` 每项 `{id,question,header?,detail?,options?[{label,description?}],multiSelect?}`，signal 不可序列化不下行。waterfall 无 callId 无法锚定时间线行 → composer 上方独立卡片区，eventId 键控。每题：header chip + 题面 + detail + 选项行 toggle（单选替换/多选累积）+ 自定义文本输入（host answerSchema 的 custom 自由文本路径）；提交门控每题至少一项。应答 `{answers:[{id,selected,custom?}]}` 走泛化后的同一 `$events/result` 路径。生命周期复用审批语义（cancel 清除/失败恢复/mux 死清空）。smoke 自动应答 `DSH_SHELL_SMOKE_QA`。**live 双跑实证**：auto-next 时工具收 NO_PROVIDER；实现后 tool/result `isError:false` 内容为真实答案 `{"answers":[{"id":"favorite_color","selected":["红色"]}]}` → turn completed exit 0。

**round-3 收尾状态**：全 workspace 编译零警告；reducer 24/24 + wire 12/12 测试绿。计划文档列出的 round-3 工单只剩 **dsh-session crate 抽取**（headless 状态机与 UI 分离——架构工单，非阻塞性 parity 缺口）。

### Round-4（2026-11-29 深夜起，Phase 2 收尾对照驱动）

round-3 完成错误恢复面后，对照 Phase 2 范围的剩余缺口：会话管理（重命名/删除/归档/搜索）、工具卡片全集、diff 渲染、附件、@引用/斜杠、composer 增强、subagent 可视化、**设置面（模型选择已落地）**、通知、窗口状态持久化。

**会话归档**（本轮）：host 无真删除——归档即"删除"UX（durable 日志保全）。net：mux 连通即开 `workspace/follow` 流（boot+重连双点），baseline/增量帧的 archivedSessionIds 全集为唯一权威；`workspace/archiveSession` RPC + 失败错误行。UI：sidebar 行 ✕ 触发器 + 行内二段确认（避免 overlay dialog 成本、原位替换保留位置上下文）、归档会话过滤、选中会话被归档（含他端）自动清选择防幻影。实证：live smoke `DSH_SHELL_SMOKE_ARCHIVE` 钩子——baseline set size 0 解析正确、turn 完结后归档响应全集含本会话、exit 0；headless demo 场景快照 armed 行/过滤/✕ 触发器视觉全对（`rune/archive-demo.png`）。

**中断生成**（本轮）：composer 在 working 相位渲染红色「■ 中断」按钮（停止语义）→ `session/cancel` RPC；accepted 只是受理回执，turn/end aborted 才是终局——即时反馈 Log 行桥接等待期。smoke 钩子 `DSH_SHELL_SMOKE_CANCEL=<ms>`（prompt 后定时中断，成功判据反转：aborted=exit 0）。**测试揪出真实 bug**：中断造成半截流式文本触发 reduce.rs `compact()` UTF-8 字节切片 panic（中文 3 字节字符边界）——根因修复 `floor_char_boundary` + 回归测试，同模式清查发现 main.rs MuxDied 的 reason 切片同类隐患（os error 是本地化中文）一并修复。实证：cancel accepted → turn/end aborted → exit 0；headless demo 快照停止按钮视觉正确；27/27 测试。

**会话列表实时化**（本轮）：`$events` emit 帧是 host 事件总线 relay——`api-session/added`（summary 全量，本端自建也收且重复两帧，upsert 幂等吸收）/`status`（running 脉冲）/`removed`。sidebar 自动add/标题后补/running 圆点指示/移除清选择，告别手动「刷新」。关键认知纠正：workspace/follow 的 items 是 path 容器不管 session 元数据——emit 才是正确通道。顺带修复 net.rs `preview()` 同类 UTF-8 字节切片隐患（中文 displayReason JSON 随时可能撞上）。实证：live smoke emit added 双帧到达 exit 0、headless demo 快照 running 圆点视觉正确、27/27 测试。

**工具行展开**（本轮）：工具行点击 toggle 展开块——callId 标注 + args 全文 + result 全文（32KB 截断上限 UTF-8 安全，reducer `cap_full`）。数据模型双轨：摘要行进 row.text，展开负载进 `row.tool`（ToolRowInfo）——结果全文几十 KB 时行重算路径不重复搬运。重建存活经 tool_results 表（同 step 重发 assistant 的整段替换实证覆盖）。顺带修复两处实证 bug：main.rs reasoning 500 字节切片同类 UTF-8 panic 隐患；**replay 场景流甄别陷阱**——round-4 加 workspace/follow 后流编号漂移（实证 capture：s1=$events 5帧、s2=workspace 1帧、s3=session 22帧），硬编码 s2 导致 replay 静默渲染空/错误内容，改为按 payload type ∈ {snapshot,event} 内容甄别。实证：30/30 测试（+3 回归：负载填充/重建存活/UTF-8 截断）、headless demo 快照展开块视觉正确、replay 快照渲染真实会话时间线。

**会话重命名**（本轮）：sidebar ✎ 触发器 → 行内编辑态（text_input 原位替换标题，预填并全选键入即替换，Enter/✓ 提交、× 撤回——与归档确认同一 idioms）。`session/rename {sessionId,title}→{title,seq}` RPC 回值是权威（host 可能 trim），不做乐观更新；空标题拒发。实证：`DSH_SHELL_SMOKE_RENAME` 钩子 live 验证 authoritative title echoed + exit 0；headless demo 快照编辑态行/双触发器视觉正确。

**composer 历史**（本轮）：shell 语义改造的输入框安全版——空输入框 ↑ 才进召回（多行光标导航权不被劫持的核心冲突回避），进入后 ↑/↓ 走位（顶端停住防穿出），↓ 越过最新条恢复草稿退出，键入即退出召回。入栈连续重复去重 + 100 上限滚动。关键 API 实证：rune `on_input_change` 文档明确「app 侧直接改 TextEdit 不重触发」——程序化替换文本不会误退召回。实证：33/33 测试（+3：空输入门槛/走位草稿恢复/去重上限）、live smoke 全链 exit 0 无回归。

**dsh-session crate 抽取**（round-5 首项）：round-3 遗留的唯一架构工单落地。reduce.rs（1357 行 timeline reducer）本是纯数据状态机（serde_json 唯一依赖、零 UI 耦合）却长在 binary crate 里——headless 复用/未来 CLI 前端/协议工具被 binary 边界锁死。`git mv` 保历史迁入 `crates/dsh-session`（lib），lib.rs `pub use` 面钉死公共契约（Timeline/Row/RowKind/ApprovalInfo/ToolRowInfo/floor_char_boundary）；唯一语义调整：`pub(crate)` 在 lib 语境升级 `pub`。30/30 reducer 测试随文件迁移、shell 3/3 composer 历史测试留守 binary、live smoke exit 0 行为零回归。

**会话 cwd 指定**（round-5）：编码助手基本面——会话指向哪个项目目录决定 agent 视野。typert schema 实证 `session/create` request 全 optional `{workspaceId?,cwd?,sessionId?,agentPreset?}`。sidebar cwd 输入行（空=host 默认）→ create 携带；emit added 的 summary.cwd 进 SessionInfo（list/emit 双源、空不覆盖合并规则同 title）；标题栏标题旁小字常显选中会话 cwd。实证：`DSH_SHELL_SMOKE_CWD` live 钩子——request 携带 → capture 里 emit added summary cwd 精确回流 `C:\sensorsdata\main\program\DSH-Desktop` + exit 0；headless 快照标题栏 cwd 小字 + sidebar 输入行视觉正确。

**token 用量显示**（round-5）：标题栏 `↑in ↓out` k 换算紧凑显示。机制实证自 host token-meter 源码：tokenUsage 投影由 `assistant/message` 的 `data.usage` 折叠，按 (turn,step) **替换式**累计（usage 是请求级累计值，同 step 流式重发覆盖而非累加）；reducer 同构实现 + 回归测试。live 实证：capture 真实样本 `{"inputTokens":7386,"outputTokens":71,"totalTokens":7457}` 非零到达。

**上下文占用百分比**（round-5）：`request/context` 事件（实证 `{provider,model,contextWindow}`）专用折叠——此前落 catch-all 成原始 JSON 日志噪声行，拔出后时间线更净。关键语义区分实证：占用≠累计——每 turn 输入已含前文，累计和是花费不是填充度；占用用最新 (turn,step) 全量输入（三 bucket 不相交，host bucketsFrom 实证 uncachedInputTokens=usage.inputTokens 原值）。标题栏 `↑花费 ↓产出 · 占用%`（浮点一位——1M 窗口下整除恒 0 的显示陷阱实证修复）。replay 真实 capture 快照实证：`↑7.4k ↓71 · 0.7%` + request/context 噪声行消失。

**时间线降噪**（round-5）：机械会话配置事件（permission/preset、sandbox/mode、approval/policy、request/header、inbox/spliced、workspace/changes 等 7-8 类）从日志行改显式静默——round-2 协议透明度时代已完成使命，capture 文件才是调试真相源；每会话恒定静态事实在时间线是纯噪声。agent/inbox/spliced 额外是 user/message 的队列回声（内容重复）。关键陷阱钉死：必须显式空臂而非删臂（删了落 other 兜底重新成行）；未知新事件类型的漂移透明度靠 other 兜底仍在。系统提示词/host 注入行保留（log_once 每会话一次，信号量合格）。replay 快照前后对照实证：8 行 JSON 噪声清零，对话成主体。

**sidebar 活跃排序**（round-5）：SessionInfo 加 updated_at（session/list 与 api-session/added 双路实证都是 epoch millis 数字——ISO 担忧属 workspace baseline 另一类型域，实证后简化解析）；api-session/activity emit（args=[id,epochMillis]）接线脉冲 bump。渲染时 Reverse(updated_at) 排序，键保持位置序（重排=原位内容更新非元素搬迁）。实证：demo 场景递变时间戳乱序输入快照——插入序最后的 demo0004(400) 正确上浮至顶；live capture 实证 activity 帧真实到达 + exit 0。顺带文档实证教训：defensive 代码的注释必须基于实证而非想象（初版 ISO 解析分支是没有证据的死重，实证后删简）。

**模型选择 UI**（d1c20c5）：mux 连通即查 `session/modelCatalog`（重连重查），rune-kit Select 分组下拉嵌入标题栏。关键设计：当前值双源——会话 snapshot 的 `modelSelection` 投影（next ?? lastUsed，host projection wire view）+ 增量 `model/selection` 事件；选择确认无显式回显，事件流被动确认（selectModel 写事件进会话日志）。实证：live catalog 3 groups 到达、headless modelsel 场景快照（trigger 显示投影值而非 default、分组 overlay 正确）、26/26 reducer 测试。

### 会话全文搜索（round-5）

- typert schema 实证双形状后实施：sidebar 搜索行 Enter 提交 → `session/search` RPC →
  结果模式替换会话列表（hit 标题 + snippet 预览）+ 过期守卫（query 已改则丢弃迟到结果）。
- **部署级发现**：搜索在上游是 opt-in（`openAt: never`）——客户端经官方 `--patch` overlay 机制
  在 spawn 时注入启用层（`:memory:` + `first-search`，照 web 部署 restatement 形状），
  只作用于本进程 spawn 的 host，不侵入用户共享 profile 配置。
- live 实证（混合 home：认证不可移植但索引链完整）：`search verified — self in 2 hits` exit 0；
  真实 home 因新版 harness `job/registered` 日志触发索引严格性拒绝——host 端事实，UI 降级为时间线错误行。
- 视觉实证：emit-demo.png 搜索态（搜索行 + 双 hit snippet 预览 + 选中高亮）。

### prompt 队列可见性 + 移除控制（round-5）

- 动机：排队本就工作（`send_prompt mode:"queue"` 实证）但零反馈——生成中发消息像掉进了黑洞。
- reducer：inbox 投影折叠——snapshot 权威全量替换 + `agent/inbox/spliced` 三段式 splice 重放
  （host 投影同构语义，界外钳制不 panic）；+2 回归测试（insert/remove/两箱独立/重同步清空）。
- UI：composer 上方排队行（⏳ 预览 + ✕ 移除）——next-step 在前（消费顺序语义）；
  remove 经 `session/updateQueue`，确认路径与 selectModel 同构（splice 回声被动到达，仅错误 surfacing）。
- live 实证（DSH_SHELL_SMOKE_QUEUE 钩子，生成中注入第二条 prompt）：capture 三帧完整生命周期——
  首 prompt insert → consume remove → 第二条 insert；插入项真实形状 `{id,role,content,source}` 确认解析正确。
- 副产物发现：**所有 prompt 都经 inbox transit**（空闲首条亦然）——排队指示是准确事实。
- 视觉实证：emit-demo.png 排队态双行（走真实 splice 折叠路径非塞字段）。

### 斜杠命令支持 + 权限预设切换（round-5）

- 起源调查：审批策略设置缺口——实证 `session/control` 是无参观察 stream 非设置通道；
  逐层溯源发现 host 命令系统（dsh-commands 自带 typert 面，`/permission` 等 6 命令注册于 commands 服务）。
- 实施：composer 前导斜杠路由 `commands/execute`（NoMatch 回退普通 prompt 不吞文本）；
  reducer 折叠 command/run+done 生命周期（run 静默登记名称、done 单行反馈）；
  `permission/preset`/`approval/policy` 从静默清单捞出——首现静默建基线、mid-session 变更落反馈行。
- live 实证（SMOKE_COMMAND 钩子 turn 中段触发）：`/permission` →
  `text=current preset workspace-write (available: read-only, workspace-write, danger-full-access)`；
  `/permission read-only` → `preset read-only` + capture 双 preset 事件序列（基线→变更）。
- 误诊记录：初期 NO MATCH 归因 agent 未就绪——真凶是 Git Bash MSYS 路径转换 mangling
  （`/permission` → `C:/Program Files/Git/permission`），已录 wire-facts 防再犯。
- 视觉实证：emit-demo.png 命令反馈行。36/36+2 reducer 测试（命令生命周期/preset 变更可见性）。

### todo 任务清单显示（round-6 首项）

- schema 实证：`todo/write` 全量重写语义（`{todos:[{content,status∈completed|pending|in_progress}]}`）
  + snapshot todos 投影 nullable 同构。
- reducer：事件/投影双源折叠——不落行（todos 是状态而非事件，与 inbox 同哲学）；
  UI 常驻条渲染于 composer 上方（☑/◐/☐ 三态 + 完成计数 header）。
- live 实证：smoke prompt 显式要求 todo_write——capture 真实帧 `{research oceans: in_progress, …}` 
  解析正确，turn completed exit 0。视觉实证：emit-demo.png 三态清单条。

### compaction 事件可见性（round-6）

- schema 实证三事件：`compaction/start {compactionId,turn}`、`compaction/summary {shadowedTokenCount,
  summary:ContentBlock[],shadowedRange,…}`、`compaction/end`——start/end 机械边界静默，
  summary 落信息行（token 计数 + 摘要首行）：上下文压缩是用户必须知道的时刻（上文不再是原文）。
- 触发依赖真实上下文填满，live smoke 不可行——验证三层：schema 实证 + 单测（静默/落行/首行截取）
  + demo 视觉。

### 斜杠命令自动补全（round-6）

- 发现性缺口修复：6 个内建命令此前无从得知。设计——输入 `/` 懒触发 `commands/list`
  目录拉取（每会话一次去重、失败静默不重扰）；composer 上方过滤建议行
  （`/前缀` 无前缀列全部、取前 6），点击整体置换 TextEdit 补全（与历史召回同模式）。
- 视觉实证：demo 场景 `/p` 输入正确过滤出 permission/plan 两行带描述。

### 排队项编辑 UI（round-6）

- updateQueue edit 动作全链：`{kind:"edit",content:[{type:"text",text}]}` schema 实证；
  ✎ 触发行内编辑（预填全文——reducer 存的即未截断全文）、Enter 提交、× 取消；
  确认靠 splice 回声被动到达，与 remove/rename 同哲学不做乐观更新。
- 视觉实证：demo 场景 q-demo-1 编辑态行 + q-demo-2 正常态双态快照。

### 交互验证基建 + 真实窗口全链实证（round-6 收官）

**方法论突破**：rune 经 AccessKit 暴露完整 UIA 可访问性树（所有 role/label 落地），
pywinauto 可后台靶向驱动真实窗口——InvokePattern（按钮）+ ValuePattern（文本）
不经前台焦点、不动物理输入。基建沉淀 `rune/scripts/uia-verify/`。

**事故教训**：全局键盘注入（send_keys）在活跃用户机器上把测试文本注入微信输入框
并误发工作群——铁律：禁止一切全局输入注入，只用元素靶向模式。已写入 README。

**真实 host 全链实证 6/6**：新建会话 → 发送清空输入框 → 用户行落时间线 → 生成中
排队可见 → turn 完结（思考行/注入行/token 显示/completed 标记全对）→ 队列自动消费；
归档二段确认全链；斜杠补全 `/`→6 项、`/p`→2 项过滤。

### React 兼容层（设置开关 + 按需加载，2026-11-30 用户决策）

**架构决策**：不用 Tauri——rune 客户端 spawn 的 host 本身就是 web profile，官方 React
web GUI 已带 browser-auth token 在同一进程 serve（dsh-gui startup.rs 实证：无 token 401）。
兼容层 = 系统浏览器打开 token URL，**零额外进程**；按需加载（OpenCode 浏览器网关同哲学）：
只有点击才产生浏览器进程，不用零内存占用。

**实施**：net 层 boot/重生双路径贯穿 web_url（`http://127.0.0.1:{port}/?token={token}`，
重生后 port/token 双变必须替换）；设置面板用 rune-kit Dialog（模态/焦点陷阱/Escape 内建，
弃用手搓 overlay）；toggle 持久化 `%APPDATA%/dsh-shell/settings.json`；提示文案交代
「未打开时 React 插件（client plugins）可能报错或不生效」。

**UIA live 实证 8/8**：齿轮开面板 → hint/toggle/按钮全在树 → toggle 写 false/true 持久化
→ 关闭态显示报错提示 → 真实浏览器打开 → × 关闭。curl 对照：无 token/错误 token 均 401。

**client plugins 真相**（harness 勘察）：`dsh-client-ui-plugin-manager` 是 React 组件生态
（设置面板/配置页/卡片，client.js 实证 react/react-dom 运行时）——rune 原生不可渲染，
这正是兼容层存在的原因。
