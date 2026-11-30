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
