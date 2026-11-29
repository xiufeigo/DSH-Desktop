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

> **进度快照（2026-11-29，round-5 第二批后）**：
> - **round-4 七项全落地**（模型选择/归档/中断/实时化/工具展开/重命名/composer 历史），全部 live+视觉双实证。
> - **round-5 已落地五项**：dsh-session crate 抽取（`16eae16`）、会话 cwd 指定（`53ea7fd`）、token 用量显示（`d9ac20b`）、上下文占用百分比（`1ee6ebe`+`ba4bb90`）、时间线降噪（`5f76735` 系）、sidebar 活跃排序（`5926048`）、会话全文搜索（`2d94c11`——含 `--patch` overlay 部署层启用机制）。
> - **round-5 剩余候选**：
>   1. **审批/权限模式设置 UI**——capture 实证 `permission/preset`/`approval/policy` 投影存在，但 session RPC 面无显式 setter；设置通道疑在 `session/control`（schema 未深挖，调查已起步——typert 描述符在 `dsh-api-session-controller/lib/typert.host.js`）
>   2. prompt 队列可见性——排队本就工作（`mode:"queue"`），`inbox` 投影（`{next-turn,next-step}`）已在 session/list 实证；纯 UI  surfacing 工单
>   3. 交互式 UI 人工验收（等人工）
>   4. net.rs 入 crate 架构评估
> - **真实 home 搜索限制**：新版 harness 的 `job/registered` 日志触发索引严格性拒绝（`dsh-session-persistence` 无配置容忍开关，故意设计）——随上游同步自然消解；UI 已降级为时间线错误行。
> - 51/51 测试绿，workspace 零警告，`rune-native` 树净。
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
