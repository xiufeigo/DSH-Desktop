# Spike 0.3 — Sidecar 生命周期实证结论

状态：**通过**。本应是 Phase 0 的独立 spike，实际上 Phase 1 垂直切片的开发过程已经把所有关键问题实证了一遍。本文归档结论。

## 验证方式

dsh-shell（Rune 客户端）内嵌 `dsh-host` crate 负责 sidecar 全生命周期。经历了数十次真实启动/关闭/异常杀进程循环。

## 实证结论

### 1. 启动与就绪探测 — 通过

- 启动命令：`node <dsh安装目录>/dist/cli/index.mjs web --profile <name>`，以 piped stdout 子进程拉起。
- host 打印 banner 行含 `port=<n>`；行解析即可，实测稳定（rc.2 与 0.2.3-alpha 均验证）。
- 端口随机分配，无冲突问题。boot 时间典型 1.5–4s（node + plugin 加载），冷机更慢。
- 不要在就绪前发请求——banner 是唯一可靠信号，比轮询端口简单且正确。

### 2. 认证 — 通过

- 根 token 位于 `$DSH_HOME/profiles/<profile>/secrets.json`（或等价位置），文件权限受限但同用户进程可读。
- rc.2：直接 cookie 认证即可用全部 72 个端点；`/connect` 不存在（404）。
- 0.2.3-alpha：`/connect?token=...` API Peer 流可用，返回 `dsh-auth-...` cookie。
- **决策**：dsh-wire 实现双路径——优先 `/connect`，404 时回退根 token cookie。两条均已实证。

### 3. Profile 独占性 — 重要发现

- `desktop` profile 被官方 Electron 应用独占：直接启动报 `profile "desktop" is managed exclusively by the Electron application`。
- `web` profile 无此限制，是开发期正确选择。
- 长期决策待产品化阶段：自建 `rune` profile（`dsh plugin --profile rune add ...`）还是沿用 web。注意 profile 决定插件组合与凭证隔离边界。

### 4. 进程退出行为 — 通过（一个已知边界）

- 正常关窗：`App::on_close` drop `HostProcess` → kill 子进程，实测无残留 node 进程。
- 强制杀 shell（taskkill /F）：sidecar 孤儿化残留。Windows 上正确解法是 Job Object（kill-on-close 语义），已列入 Phase 2 工程项。
- boot 早期（banner 前）关窗也可能孤儿——同一修复覆盖。

### 5. 崩溃恢复 — 未验证，已排期

host 中途死亡后的 mux 断连重连、会话状态恢复属 Phase 2 工程项（reconnect 设计见计划文档）。

### 6. 多实例 — 通过

多个 shell 实例各自拉起独立 host（随机端口）互不干扰；共享 `$DSH_HOME` 的会话数据天然同步（一侧建会话另一侧刷新可见）。这顺带验证了「经典模式 Tauri 壳与 Rune 客户端共存」的运行时基础。

## 对 Phase 2 的输入

1. Job Object 化 sidecar（Windows kill-on-close）——防孤儿。
2. mux 断连检测 + 指数退避重连 + 会话重同步（snapshot 重放）。
3. host 崩溃 UX：状态条显示断开，提供重启按钮。
4. profile 决策（web vs 专用 rune profile）推迟到产品化阶段，但架构上 dsh-host 已参数化。
