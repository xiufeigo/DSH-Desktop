# Spike 0.2 验证结论：Rune 骨架（编译/中文渲染/流式/列表/IME）

> 日期：2026-11-29
> 状态：**编译与渲染链路通过；IME 待人工实测（唯一剩余一票否决项）**
> 资产：`rune/` workspace（`apps/spike-shell`）、`rune/spike-snap.png`

## 已实证

### 1. Windows 工具链与编译（通过）

- Rust 1.97.1 + VS2022 linker 工作正常；Rune pin rev `15041b21` + 8 个 vendored patch（与 opencode-rune 完全相同的消费模式）**一次编译成功**，spike 应用代码仅一处未使用 import 警告
- 全量依赖 441 crates，冷编译 2m56s（`opt-level=1` 依赖 + `opt-level=3` 热路径 crate 的配置尚未抄过来，可再优化）
- **网络是最大环境风险，已解决并固化**：cargo 内建 git transport 拉 192MB rune 仓库会假死 → `net.git-fetch-with-cli = true`；crates.io 直连与 rsproxy（CDN 域名 DNS 被污染）均不可用 → **USTC sparse 镜像端到端可用**。配置在 `rune/.cargo/config.toml`（项目级，不污染全局）

### 2. 中文渲染管线（通过）

headless `--snap` 验证：中英文混排、全角标点、深色主题、布局结构全部正确渲染（见 `spike-snap.png`）。帧统计与导出管线工作。

### 3. ICU4X 警告的真相（非问题，设计如此）

`No segmentation model for complex script: Chinese/Japanese` 是**良性噪音**：Windows 上 Rune 用系统 `icu.dll` 做词分割（首帧后后台线程预热 ~12ms），预热前的规则回退路径打出的日志。**中文断行不需要词典**（UAX #14 中文可在任意字符间断行，标点悬挂规则由 parley_engine 的 UAX #9/L1 patch 保证），双击选词在 icu.dll 就绪后自动升级。结论：中文排版开箱即正确，无需额外配置。

### 4. 已确认的扩展性红线

朴素 col 渲染 10000 行 = 10011 个 layout nodes 全量构建——**生产必须用 `virtual_rows`**（ launcher/settings 示例已示范按需构建挂载行）。这验证了计划中「会话时间线必须增量/虚拟化」的设计前提。

## 待人工实测（窗口已启动，或 `cd rune && cargo run -p spike-shell`）

### IME 一票否决清单（约 30 分钟）

在顶部输入框用中文输入法实测：

- [ ] 拼音 composition 串**在输入框内联显示**（而非全凭候选窗）
- [ ] 候选窗位置跟随光标，不错位/不闪烁
- [ ] 全角标点（，。；！？）正常上屏
- [ ] 中英文混输、退格删除 composition、Esc 取消 composition 行为正确
- [ ] 快速连续打字无丢字/乱序

### 流式渲染观察（同窗口自动进行）

- [ ] 中部区域自动模拟 token 流（~180 pieces/s，远超真实场景）；观察滚动是否吸底、动画是否掉帧、CPU 占用
- [ ] 关闭窗口后终端打印的帧统计：`frame cpu mean/p50/p95/p99` 与 `over budget` 计数——**p95 < 8ms 为通过**（120Hz 一半预算）

### 长列表

- [ ] 底部列表滚动是否流畅（注意：当前是全量渲染的**最坏情况**，生产会换 virtual_rows；若此处已流畅则上限更高）

## 决策规则（对照计划 Phase 0 出口）

- IME 清单全过 → Spike 0.2 通过，进 Spike 0.3（sidecar，风险最低）然后 Phase 1
- 任何 IME 项失败 → 先查 rune-edit 的 composition 状态机是否为配置问题；确认是框架缺陷则**停止 Rune 路线**（一票否决），或评估向 anomalyco/rune 上游报修/提 PR 的成本

## 环境备忘

- 编译必须用 cargo（`git-fetch-with-cli`），不要把 `rune/.cargo/config.toml` 的 USTC 镜像删掉；境外网络环境可移除镜像段
- headless 验证：`spike-shell.exe --snap out.png [--scene filled]`；`--tree`、`--script` 可用（见 Rune README）
