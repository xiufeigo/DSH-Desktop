# dsh Rune 原生客户端实施计划

> 版本：v1.0（2026-11-29）
> 状态：待评审
> 依据：opencode-rune 已验证的「移植 + 对拍」范式、deepseek-harness 上游架构调研、本仓库 Tauri 壳现状

---

## 1. 战略目标

构建一个 **Rune 原生（Rust）的 deepseek-harness 桌面客户端**，逐步替代 Electron/Tauri 壳成为主力界面，同时保留 React 插件生态的按需兼容通道。

分层的成功定义：

| 层级 | 定义 |
|---|---|
| 最低成功 | 核心会话链路（会话管理 + 流式对话 + 权限审批 + 工具展示）原生可用，日常使用可替代官方桌面版 |
| 目标成功 | 第一方功能面 80% 覆盖 + 安装器/自动更新/签名发布 + 页面型 React 插件可按需运行 |
| 理想成功 | 功能对齐 + Luau 插件生态启动 + CEF 内嵌兼容岛无缝体验 |

**非目标（明确不做，详见第 3 节边界）：**
- 不追求 React 插件的 inline 级兼容（slot 级嵌入原生 UI）——已论证不可行
- 不修改 `@deepseek-ai/*` 上游源码（仓库既有规则，本计划全程遵守）
- 不做 macOS/Linux（首期 Windows-only）
- 不做移动端

---

## 2. 总体架构

```
┌─────────────────────────────────────────────────────────────┐
│ dsh-rune（新仓库，Rust workspace）                            │
│                                                             │
│  apps/desktop        Rune 壳：窗口/菜单/托盘/快捷键/生命周期   │
│  crates/dsh-wire     Typert 契约 codegen → 类型化 RPC/WS 客户端│
│  crates/dsh-host     Node sidecar 生命周期：spawn/ready/重启   │
│  crates/dsh-session  会话/事件流/权限/工具 状态机（headless）    │
│  crates/dsh-ui       设计系统与组件（参照 opencode-ui 分层）     │
│  features/*          解耦功能 crate（settings/files/review/...）│
│  plugins/*           Luau 插件（二期起，参照 opencode-plugin-spec）│
│                                                             │
│  【按需】browser-pane + CEF sidecar → React 插件兼容岛（四期）  │
└──────────────┬──────────────────────────────────────────────┘
               │ HTTP unary RPC + /api/remote.mux WebSocket
               │ （/connect?token= API Peer + 签名 Cookie）
┌──────────────▼──────────────────────────────────────────────┐
│ Node.js sidecar：官方 @deepseek-ai/dsh（不修改、不打补丁）      │
│   - Cordis Host：session/agent loop/tools/host 插件            │
│   - $DSH_HOME 数据：会话/凭证/工作区（与 CLI、Tauri 壳共享）    │
└─────────────────────────────────────────────────────────────┘

【共存】DSH-Desktop（本仓库，Tauri + WebView2）=「经典模式」
        同一 Host 多客户端并发，随时回退，零迁移风险
```

关键架构决策：

| 决策 | 选择 | 理由 |
|---|---|---|
| Host 运行方式 | Node sidecar 子进程，不内嵌 | 上游不可改；sidecar 已被本仓库 Tauri 壳验证 |
| wire 协议 | `/api/remote.mux` + Typert 契约 codegen | 唯一覆盖完整 GUI 功能的面；机器可读契约可机械生成 Rust |
| 保底通道 | SDK（stdio JSON-RPC）/ ACP | 契约稳定但功能面窄，用于交叉验证与降级演示 |
| React 兼容 | 共存 → 按需浮窗 → CEF 内嵌岛，三档递进 | 成本与体验权衡，每档独立可交付 |
| UI 验证 | headless 渲染（`--snap/--tree/--script`）+ 对拍 ledger | opencode-rune 已验证的方法论 |
| Rune 依赖 | pin dev rev + vendored patch crates | 官方唯一支持的消费方式 |

---

## 3. 边界（Scope）

### 3.1 范围内（In Scope）

- Windows x64 桌面客户端（arm64 二期评估）
- 会话核心链路：列表/创建/切换/删除、流式对话、markdown/code/diff 渲染
- 权限审批（permission/question）、工具调用展示、subagent 状态
- composer：多行输入、中文 IME、@ 引用、附件上传、斜杠命令
- 设置：模型选择、API key、通用偏好（与 Host 同步的部分）
- 文件树/文件预览、review changes、终端（如评估后纳入）
- 通知、托盘、全局快捷键、窗口状态持久化
- 安装包 + 自动更新 + 签名
- React 插件兼容层（四期，页面型插件为限）

### 3.2 范围外（Out of Scope，显式排除）

| 排除项 | 原因 |
|---|---|
| React 插件 inline 兼容（消息渲染器/composer 装饰等 slot 级贡献） | 矩形 web 表面无法交织进原生 UI 树，已论证不可行 |
| 插件市场 UI 的完整移植 | 依赖插件生态决策，五期再评估 |
| macOS / Linux / 移动端 | 控制首期爆炸半径；架构不预堵（Rune 本身跨平台） |
| 修改上游 dsh 任何源码 | 仓库规则 + 维护性；所有适配在客户端侧 |
| browser-use / computer-use 专用面板的完整复刻 | 待核心链路稳定后按优先级评估 |
| 多窗口/多 Host 并发管理 | MVP 单 Host 单窗口，二期扩展 |
| Web/wasm32 版本 | 与桌面原生目标无关 |

### 3.3 硬边界声明（永不突破）

1. **不 fork 上游 dsh**——所有协议适配在 Rust 客户端侧完成；上游 wire 变更通过契约再生成吸收
2. **不在主路径引入 Chromium**——启动路径零浏览器依赖；兼容层严格按需、进程外
3. **不牺牲中文输入体验**——IME 质量是一票否决项（Phase 0 门槛）

---

## 4. 阶段总览

> **进度快照（2026-11-29）**：
> - **Phase 1 垂直切片完成** ✅ —— dsh-shell 端到端可用（e067eea）
> - **Phase 2 round-2 完成**（2026-11-29）—— wire/host 硬化轨道（typed client、waterfall 词汇表纠正、session/page 语义、codegen 可行性结论、mux/host 强化）+ shell UX 轨道（审批卡全链路、working 指示、去重、稳定行键、分页、22/22 测试）。详见 parity-ledger.md round-2 节
> - **round-3 完成**（2026-11-29 深夜）—— markdown 渲染 + 五工单全实证：smoke 自动退出（验证基建）、writer 线程退出卫生（含读线程僵尸对称修复）、mux 断连重连+会话重同步（snapshot 权威语义）、host 崩溃检测重生（真实 taskkill 实证 + interrupted 终局发现）、user-questions waterfall UI（问答卡全链路 isError:false）。详见 parity-ledger.md round-3 节
> - **round-4 完成**（2026-11-29）—— 七项全实证：模型选择 UI（catalog RPC + 投影优先级）、会话归档（workspace/follow 全集 + 行内二段确认）、中断生成（cancel RPC + aborted 终局 + UTF-8 切片 panic 根因修复）、会话列表实时化（$events emit 帧消费 + running 指示）、工具行展开（args/result 全文负载 + replay 流甄别修复）、会话重命名（行内编辑 + authoritative title 回写）、composer 历史（输入框安全版 shell 语义）。详见 parity-ledger.md round-4 节
> - **round-5 候选**：dsh-session crate 抽取（headless 状态机与 UI 分离——round-3 唯一未做项，规模随功能增长持续上升）、交互式 UI 人工验收、prompt 队列显式化（`session/updateQueue`——host inbox/spliced 已隐式排队，是否需 UI 层可见可控待评估）、Phase 2 收尾对照

> - **Phase 0 全部通过** ✅ —— 0.1 协议（72/72 端点可达、双认证、mux、waterfall 闭环）、0.2 IME（一票否决解除，微信/微软拼音双验证）、0.3 sidecar（Rust 探针实证生命周期）
> - **Phase 1 垂直切片完成** ✅ —— `rune/apps/dsh-shell` 端到端跑通：真实 home、stepfun/step-5-preview、工具调用渲染、9/9 reducer 单测、headless 快照验证
> - 当前处于 **Phase 2 早期**；实证细节全部沉淀在 `docs/upstream-sync/wire-facts.md`


| 阶段 | 目标 | 量级（1-2 名高级工程师 + 重 agentic 工作流） | 出口决策 |
|---|---|---|---|
| **Phase 0** 验证 Spikes | 三个技术死结的实证 | 1–2 周 | **Go/No-Go 总闸** |
| **Phase 1** PoC 垂直切片 | 可演示的端到端会话 | 3–5 周 | 是否投入 MVP |
| **Phase 2** MVP 日常驱动 | 核心链路可日用替代 | 6–10 周 | 是否扩大功能面 |
| **Phase 3** 功能扩展 | 第一方面 80% 覆盖 | 持续，按优先级 | — |
| **Phase 4** 插件兼容层 | 页面型 React 插件按需运行 | 按档递进（A 零成本/B 数周/C 更高） | 依赖市场调研 |
| **Phase 5** 产品化 | 安装/更新/签名/发布 | 3–5 周（可与 Phase 3 并行） | 公开发布决策 |

> 估算是量级判断而非承诺。两个乘数风险：Rune 框架 churn（pin + 月度升级演练缓解）；上游 `/api` 契约漂移（codegen + ledger 缓解）。

---

## 5. Phase 0：验证 Spikes（1–2 周）

**目标：在投入任何实质成本前，用实证杀死三个最大的不确定性。三个 spike 全部通过才进入 Phase 1；任何一个失败则整个项目重估或终止。**

### Spike 0.1 — wire 协议可行性【最关键】

**问题**：`/connect` API Peer + `/api/remote.mux` 能否支撑一个非浏览器客户端完成完整会话链路？API Peer 的权限面是否覆盖 session/workspace/settings 等 controllers？

**实施**：
1. 用最快路径先验证（Python 或 Node 脚本即可，不必先写 Rust）：
   - 启动 `dsh web`（或 `--profile sdk` 作对照），解析端口与 token
   - 请求 `GET /connect?token=...&interactions=answer`，取得签名 API Cookie 与 mux 目的地
   - 建立 `/api/remote.mux` WebSocket，执行 unary RPC：列会话、创建会话、读会话事件
   - 发送 prompt，观察 `$events` 流式事件的完整生命周期（delta/工具调用/权限请求/完成）
   - 测试 `interactions=answer` 下能否**回答权限询问**（这是 GUI 客户端与 automation 客户端的本质区别）
2. 对照组：SDK（stdio JSON-RPC）执行同样链路，记录功能差集
3. 产出 **wire 协议文档**：端点清单、认证流程、事件类型枚举、multipart 附件格式、重连语义

**验收标准**：
- [ ] 脚本端到端跑通「认证 → 建会话 → 发 prompt → 收流式回复 → 答权限 → 会话落盘」全链路
- [ ] 明确记录 API Peer 可访问的 remote 方法清单与拒绝清单（哪些方法只对 browser peer 开放）
- [ ] 明确回答：完整 GUI 功能需要的方法是全覆盖，还是存在必须走 browser-only 通道的缺口
- [ ] 事件类型全集枚举成文档（后续 codegen 的输入）

**失败处理**：若 API Peer 面存在硬缺口 → 评估 SDK/ACP 通道的功能上限 → 若也不足，**项目终止或转为向 deepseek 上游提案稳定客户端 API**。

### Spike 0.2 — Rune 骨架与中文 IME【一票否决项】

**问题**：Rune 在 Windows 上的文本输入、流式渲染、虚拟列表是否达到日用标准？

**实施**：
1. 搭建最小 Rune 应用：pin `dev` rev，同步 vendored patches（winit/wgpu-hal/naga/accesskit/sctk-adwaita/tiny-skia-path），建立 vendor 更新脚本（参照 `scripts/vendor-*.sh` 模式）
2. 实现三个测试场景：
   - **IME**：`TextEdit` 中连续中文输入 30 分钟场景模拟——composition 显示、候选窗跟随、全角标点、reconversion、中英文混输、快速打字不丢字
   - **流式渲染**：模拟 token 流（50–200 tok/s）增量追加 markdown，测量帧耗与滚动流畅度
   - **虚拟列表**：10k 行会话时间线滚动、选择、复制
3. 测量基线：冷启动到首帧、空闲内存、流式峰值 CPU

**验收标准**（量化门槛）：
- [ ] 中文 IME：composition 正确显示与提交，候选窗位置跟随光标，无丢字/错序——**主观 checklist 全过，此为否决项**
- [ ] 流式 markdown 追加时 UI 帧耗中位数 < 8ms（120Hz 预算内）
- [ ] 10k 行虚拟列表滚动无可见掉帧
- [ ] 冷启动首帧 < 500ms（开发构建即可，发布构建再优化）

**失败处理**：IME 不达标 → 查 Rune issue/修复难度 → 评估向 Rune 上游提 PR 的成本；若短期无解，**项目终止**（中文输入是核心场景，无退路）。

### Spike 0.3 — Host sidecar 生命周期

**问题**：Rust 进程能否可靠管理 Node sidecar（spawn/ready 探测/崩溃重启/退出清理）？

**实施**：
1. Rust 侧实现：spawn `node <dsh>/bin.js web`（或等价入口）、stdout 解析 `http://127.0.0.1:<port>/?token=...`、HTTP readiness 轮询、Ctrl+C/退出时 Job Object 级联杀进程树
2. 复用本仓库 `crates/dsh-gui` 已有的对应逻辑作为参照（Tauri 壳已解决同样问题）
3. 故障注入测试：杀 node 进程、端口占用、慢启动、token 解析竞态

**验收标准**：
- [ ] 启动→ready 全链路 < 10s（本机基线）
- [ ] sidecar 崩溃后自动重启且客户端可重连
- [ ] 主程序退出后无孤儿 node 进程（任务管理器验证）
- [ ] 与本仓库现有 Tauri 壳**同时运行**不冲突（共享 $DSH_HOME 的并发行为确认）

**出口决策（Go/No-Go 总闸）**：三 spike 全过 → Phase 1；0.1 或 0.2 失败 → 按各自失败处理条款执行；0.3 失败概率极低（已被 Tauri 壳预验证）。

---

## 6. Phase 1：PoC 垂直切片（3–5 周）

**目标：一个可以演示的端到端最小客户端——证明「Rune + dsh Host」的产品形态成立。**

### 范围

- Rune 壳：单窗口、深色/浅色主题、基础布局（会话侧栏 + 时间线 + composer）
- `dsh-wire` crate：Typert 契约的**手写最小子集**（先不 codegen）：认证、会话 CRUD、prompt 发送、事件流订阅
- `dsh-host` crate：Spike 0.3 成果的产品化
- `dsh-session` crate：会话状态机（Connecting/Ready/Streaming/Permission-Pending/Failed），事件→状态迁移，headless 可驱动
- 时间线：markdown 流式渲染、代码块高亮、基础工具调用卡片（折叠/展开）
- composer：多行输入、IME、发送/中断
- 权限审批弹层：approve/deny
- **经典模式共存**：本仓库 Tauri 壳保持可用，作为功能对照与回退

### 实施步骤

1. 仓库初始化：新建 `dsh-rune` workspace（Cargo workspace + Rune pin + vendor patches + CI 骨架）
2. 分层落地顺序（严格自底向上，每层可独立验证）：
   - `dsh-wire`（无 UI 依赖，命令行可测）→ `dsh-host` → `dsh-session`（headless 状态机 + scripted 验证）→ UI 层
3. UI 验证基建先行：Rune `--snap/--tree/--script` 接入，建立 fixture 会话回放（录制真实 Host 事件流为 fixture，离线驱动 UI）
4. 里程碑式集成：每周一个可演示增量（M1 连接+列表 → M2 流式对话 → M3 权限+工具卡 → M4 打磨）

### 验收标准

- [ ] 演示脚本：启动 → 选会话 → 发 prompt → 流式渲染完成 → 触发权限 → 批准 → 工具结果展示，全程无重启
- [ ] fixture 回放：录制的真实事件流离线驱动 UI，`--snap` 输出与 golden 一致
- [ ] 对拍：同一 prompt 在 PoC 与官方 Electron 版执行，事件序列一致、渲染信息无缺失（允许样式差异）
- [ ] 性能：空闲内存显著低于 Electron 基线（记录对比数字）；流式期间无掉帧
- [ ] headless CI：`--tree` 断言关键元素存在，`--script` 回放输入通过

### 测试方式

- fixture 驱动的 headless golden 测试（snap/tree/script）
- 与真实 Host 的冒烟脚本（CI 中拉起真 sidecar 跑通链路）
- 人工对拍 checklist（参照 opencode-rune 的 ledger 格式，逐条记录 same/differs）

### 出口决策

演示成立 + 团队判断体验方向正确 → Phase 2；若 RPC 面缺失迫使大量 hack → 重新评估契约策略（可能调整为 SDK 通道 + 功能裁剪）。

---

## 7. Phase 2：MVP 日常驱动（6–10 周）

**目标：核心链路达到「日常可替代官方桌面版」——团队成员真实日用一周不死。**

### 范围（在 PoC 之上）

- 会话管理完善：重命名、删除、归档、搜索、分页加载历史
- 工具卡片全集：按使用频率覆盖 top 工具（bash/edit/write/read/browser 等）的专用渲染；通用 fallback
- diff/edit 渲染：内联 diff、review 视图
- 附件：图片/文件上传、预览、multipart 发送
- @ 引用与斜杠命令补全
- composer 增强：历史、草稿持久化、队列（inbox）
- subagent 可视化：嵌套状态、实时步骤
- 设置：模型选择、API key 管理、主题、基础偏好（读写 Host 侧配置）
- 通知：系统通知（权限待答/任务完成）、声音可选
- 窗口状态持久化、快捷键体系
- 错误恢复：断线重连、Host 重启后续传、会话状态重建

### 实施步骤

1. `dsh-wire` 从手写子集升级为 **Typert 契约半自动生成**：解析上游生成的 schema/descriptor 产物，生成 Rust 类型与客户端骨架；建立「上游版本升级 → 契约再生成 → diff 审查」流程
2. 功能按 features/* 解耦 crate 组织（参照 opencode-rune Lane B 模式：`Feature<S>` 注册、对象安全 Host trait、显式状态机）
3. 建立 **parity ledger**：`docs/parity-ledger.md`，逐功能与官方桌面版对拍记录（same / differs / ours-only / not-run）
4. 性能预算制度化：启动时间、空闲内存、流式帧耗、长会话滚动——CI 记录趋势

### 验收标准

- [ ] **Dogfood 验收**：1–2 名成员用 MVP 替代官方桌面版完成一周真实工作，记录 issue 清单；无 P0 残留
- [ ] parity ledger 覆盖核心链路全部功能行，`same` 比例 ≥ 90%（`differs` 须逐条有理由）
- [ ] 断线/重启/崩溃恢复场景清单全部通过（fixture 注入 + 真实故障注入）
- [ ] 性能预算全绿：冷启动 < 1.5s（release）、空闲内存 < 150MB（不含 sidecar）、流式帧耗中位 < 8ms
- [ ] 中文 IME 在长会话/高负载下无退化

### 测试方式

- 自动化：fixture golden、契约 replay 测试、headless 场景脚本
- 半自动：parity ledger 对拍（每条目含官方 commit 引用与运行日期）
- 人工：dogfood 周 + 故障注入演练日

### 出口决策

dogfood 成功 → 进入 Phase 3 持续扩展 + 并行启动 Phase 5 产品化；同时启动 Phase 4 的市场调研前置项。

---

## 8. Phase 3：功能扩展（持续，按优先级）

**目标：第一方功能面 80% 覆盖。按用户价值排序，不设固定终点，每期评估继续/停止。**

优先级队列（可按调研调整）：

| 优先级 | 功能 | 备注 |
|---|---|---|
| P0 | 终端面板 | 评估 Ghostty-VT 路径（opencode-rune 已验证）vs 简化终端 |
| P0 | 文件树 + 文件预览 + review changes | markdown/image/code 预览 |
| P1 | 文档预览（Office/PDF） | office-preview 模式可参考；工作量重，可降级为外部打开 |
| P1 | 会话搜索/全文检索 | 本地索引或 Host 侧查询 |
| P1 | schedule/jobs/workflow 可视化 | 依用户使用率定 |
| P2 | 团队/subagent 高级视图 | — |
| P2 | Luau 插件系统引入 | 参照 opencode-plugin-spec（engine-agnostic，MIT）；先内建插件自举 |
| P2 | 浏览器面板 | **若做，直接采用 browser-pane + CEF sidecar**——这也是 Phase 4C 的技术前置 |

每项功能验收：parity ledger 行更新 + headless 场景覆盖 + dogfood 无回归。

---

## 9. Phase 4：React 插件兼容层（三档递进）

**前置调研（Phase 2 期间并行完成，决定本阶段是否启动）**：

- [ ] **插件市场调研**：现有市场插件清单分类——「页面/面板型」（可进岛）vs「inline 型」（永不兼容）的比例；top-N 插件的实际贡献形态
- [ ] 若页面型占比低或市场插件数量 negligible → **Phase 4 整体取消**，插件策略转向 Luau 新生态

### 4A 共存模式（零成本，Phase 1 起即存在）

- 本仓库 Tauri 壳作为「经典模式」继续分发
- 验收：双客户端同时连接同一 Host，会话状态互见；用户手册写明分工

### 4B 按需兼容浮窗（数周级，核心新工程）

**目标**：用户在原生客户端点击插件页面 → 按需启动 web 兼容进程 → 插件以整页形态运行。

核心工程：**裁剪 boot composition**（spike 性质，先做 1 周验证再排期）：
1. 用 Cordis 组合机制裁出「逻辑层 + 目标插件、无官方 UI 壳」的 boot 图：connection/store/事件同步 + 目标插件及其 `ctx` 依赖闭包
2. 在普通浏览器里先跑通该 composition（不依赖任何桌面壳）
3. 封装为按需服务：Tauri 浮窗（快路径）承载，URL 带 API 凭证
4. shell 桥接面补齐：该环境内实现插件需要的 desktop 注入 API 子集

**验收**：
- [ ] 选定 2–3 个代表性页面型市场插件在浮窗中完整可用
- [ ] 未使用插件时零 web 进程驻留
- [ ] spike 若证明 composition 裁剪不可行（闭包过大/耦合死）→ 降级回 4A 长期共存，文档化结论

### 4C CEF 内嵌岛（高成本，体验最优）

**目标**：兼容岛合成进 Rune 窗口内部，参与原生布局。

- 依赖：browser-pane 集成（Phase 3 浏览器面板若已做则前置完成）
- 工程：4B 的 boot composition 成果 + CEF 帧合成 + 输入/焦点/IME 跨边界桥接
- 验收：插件面板在原生窗口内嵌显示、滚动/裁切正确、IME 可用、焦点切换无死角
- 决策：仅在 4B 验证成功且用户对"浮窗割裂感"反馈强烈时启动

---

## 10. Phase 5：产品化（3–5 周，与 Phase 3 可并行）

| 工作项 | 内容 | 参照 |
|---|---|---|
| 安装器 | Windows per-user 安装、卸载、URL scheme、快捷方式 | opencode-rune `win-install` / `apps/installer` |
| 自动更新 | release feed、签名验证、后台下载、重启切换 | `features/updater`（4.8k 行参考实现） |
| 签名 | Authenticode 签名流程接入 CI | `crates/authenticode` |
| 发布管线 | CI 构建 → 签名 → 上传 → feed 更新 | `docs/releasing.md` 模式 |
| 崩溃与诊断 | 崩溃报告、日志收集、headless 诊断 dump | procwatch 模式 |
| 载荷优化 | Node sidecar 裁剪（沿用本仓库打包经验）、安装包压缩 | 本仓库 `scripts/pack-*` 经验 |

**验收**：
- [ ] 干净 Windows 机器（无开发环境）安装即用
- [ ] 自动更新演练：发布 v0.x+1，旧版本后台升级成功且会话数据无损
- [ ] 签名验证通过（SmartScreen 不报错级别视证书而定）
- [ ] 卸载无残留（$DSH_HOME 数据保留，符合用户预期）

---

## 11. 测试策略（全阶段统一）

### 11.1 四层测试体系

| 层 | 方法 | 覆盖对象 | 自动化程度 |
|---|---|---|---|
| **契约层** | 录制真实 Host 交互为 fixture；schema 校验；契约 diff 审查 | `dsh-wire` 全 surface | 全自动 CI |
| **逻辑层** | 状态机单测 + fixture 驱动回放（headless） | `dsh-session`、features 状态机 | 全自动 CI |
| **UI 层** | Rune `--snap` golden PNG、`--tree` 元素断言、`--script` 输入回放 | 全部界面场景 | 全自动 CI |
| ** parity 层** | 与官方 Electron 版 side-by-side 对拍，ledger 逐行记录 | 功能行为对齐度 | 半自动（人工执行 + 机器辅助） |

> 注：**不复制 opencode-rune 的「零自动化测试」政策**。他们的headless验证很强，但本项目作为第三方客户端、追踪不稳定上游契约，契约层与逻辑层的自动化回归是必需品。UI 层采用与他们相同的 headless 体系。

### 11.2 关键测试资产

- **fixture 库**：录制真实 Host 的事件流（含权限、工具、错误、中断场景），离线驱动全部下游测试
- **parity ledger**：`docs/parity-ledger.md`，格式参照 opencode-rune `ported-runs.md`——每行：功能点 / 上游 commit / 运行日期 / same·differs·ours-only·not-run / 备注
- **故障注入清单**：sidecar 崩溃、网络断开、端口抢占、Host 升级 mid-session、凭证过期
- **性能预算 CI**：启动/内存/帧耗趋势图，回归报警

### 11.3 上游追踪机制

1. **dsh 版本 pin**：客户端绑定特定 dsh 版本发布；升级流程 = 契约再生成 → diff 审查 → 全量 fixture 重录 → ledger 重跑重点行
2. **Rune pin 更新**：月度节奏，先在分支升级 + 全量测试，vendored patch 同步脚本化
3. **变更监测**：订阅上游 deepseek-harness release 与 `packages/api`、`packages/client/connection` 目录变更

---

## 12. 技术栈清单

| 层 | 技术 | 备注 |
|---|---|---|
| UI 框架 | **Rune**（pin `dev` rev + vendored patches） | 月度升级演练 |
| 语言 | Rust（edition 2024，跟随 Rune toolchain） + Luau（插件，二期） | — |
| 网络 | Rust HTTP client（ureq 或 reqwest 评估）+ WebSocket（tungstenite 系）+ SSE | opencode-kit 证明该组合可行 |
| wire 契约 | Typert 生成物 → 自建 Rust codegen | 核心资产 |
| Host sidecar | 官方 `@deepseek-ai/dsh` npm 包 + Node.js runtime | 不修改不补丁 |
| 数据存储 | SQLite（本地状态/草稿/搜索索引） | opencode-storage 模式参考 |
| 浏览器兼容 | browser-pane + CEF sidecar（按需、四期） | MIT 可复用 |
| 插件 runtime | Luau（`mlua`），contract 设计参照 opencode-plugin-spec | 二期起 |
| 安装/更新 | 参照 win-install / features/updater / authenticode | — |
| CI | headless 渲染验证（Windows runner + GPU 或 noop 后端评估） | Rune 支持 headless noop |
| 设计系统 | 自建 `dsh-ui` crate，视觉对齐 dsh 现有 design token | opencode-ui 分层参考 |

---

## 13. 风险登记册

| 风险 | 概率 | 影响 | 缓解 |
|---|---|---|---|
| API Peer 权限面不足，完整功能需 browser-only 通道 | 中 | 致命 | Spike 0.1 前置验证；失败则终止或转上游提案 |
| 上游 `/api` 契约随版本漂移 | 高 | 高 | codegen + pin 版本 + 契约 diff 流程；ledger 重跑 |
| Rune 框架 churn / API 破坏 | 高 | 中 | pin rev、月度升级演练、vendor 脚本化 |
| 中文 IME 不达标 | 低-中 | 致命 | Spike 0.2 一票否决前置 |
| 插件市场调查显示兼容价值低 | 中 | 中 | Phase 4 前置调研，可整体取消降级 Luau 生态 |
| boot composition 裁剪不可行 | 中 | 中 | 4B spike 先验证；失败降级长期 4A 共存 |
| 范围爆炸（对齐 66 个 ui-* 包） | 高 | 高 | 边界第 3 节严格执行；parity 按使用率排序不强求全量 |
| deepseek 上游推出官方稳定客户端 API | 低 | 正面 | 监测；若出现则契约层切换，架构不受影响 |
| 团队 Rune/Rust 学习曲线 | 中 | 中 | opencode-rune 全仓库开源可作范本；agentic 工作流缓解 |

---

## 14. 立即行动清单（下一步）

1. [ ] 评审本计划，确认边界与阶段划分
2. [ ] 创建 `dsh-rune` 仓库骨架（或决定 mono-repo 形式，见下）
3. [ ] 启动 Spike 0.1（协议验证，最快路径脚本）
4. [ ] 启动 Spike 0.2（Rune 骨架 + IME）
5. [ ] Spike 0.3 可与 0.1/0.2 并行

**待决策项**：
- 仓库形态：独立 `dsh-rune` 仓库（推荐，技术栈与发布节奏不同）vs 本仓库 monorepo 化
- Rune pin 的初始 rev 与 vendor 策略
- 是否首日起引入 Luau（建议否，二期再入）
