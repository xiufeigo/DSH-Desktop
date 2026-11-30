# DSH-Desktop 工程知识（agent 工作流事实）

## 测试模型偏好

**live 验证/smoke 测试模型回退链**（用户指定）：
1. 首选 `stepfun/step-5-preview`（`DSH_SHELL_SMOKE_MODEL="stepfun/step-5-preview"`）
2. stepfun 不可用时（`no active step plan subscription`）→ `minimax-cn/MiniMax-M2.7`
   （裸 M2.7——desktop profile 原生有；web profile 20261130 已补条目，实证 selectModel 可用）
注意：host 默认模型曾因 stepfun 订阅失效改为 `sensorsdata/glm-5.3-flash`。

## rune-native shell 验证基建（rune/ 子树）

- cargo 常不在 PATH：`C:/Users/xiufe/.rustup/toolchains/1.97.1-x86_64-pc-windows-msvc/bin/cargo.exe`
- 重建前必须 `taskkill //F //IM dsh-shell.exe`（Windows 文件锁 os error 5；孤儿 host 有 Job Object 防护会随死）
- smoke 开关：`DSH_SHELL_SMOKE=1`；跟随既有会话：`DSH_SHELL_FOLLOW=<session-id>`（绕过侧栏虚拟化扫描的首选验证路径）
- capture 帧证据：`C:\Users\xiufe\AppData\Local\Temp\dsh-shell-capture.jsonl`（smoke/follow 模式都写）
- UIA 铁律：元素级 `Invoke`/`SetValue`，禁全局键盘注入；元素易陈旧需每步重取；侧栏虚拟化——缺席扫描结果≠缺席事实
- 测试命令：`cargo test -p dsh-session -p dsh-shell`（48+8 绿为基线）
- 回归套件：`python scripts/uia-verify/interact_full.py`（13/13 全绿基线——stick_bottom 修复后数据依赖已清）
- commit 身份：仓库惯例一次性 `git -c user.name="Devin" -c user.email="158243242+devin-ai-integration[bot]@users.noreply.github.com"`

## wire 事实权威来源

`docs/parity-audit.md`——round 累计实证（envelope 形状、事件类型、domain union 双层等）。
上游 schema 真相：`node_modules/@deepseek-ai/*/lib/typert.host.js`（禁改源码，只读考古）。

## UIA 验证安全（血泪教训，2026-11-30 用户实测事故）

- 窗口匹配**只能用 dsh-shell.exe 进程 PID**——严禁标题模糊匹配：Devin 桌面端、
  浏览器预览窗、官方 GUI 标签的标题都含 dsh/DeepSeek，误连会把测试输入
  打进用户正在用的应用（`/permission` 曾落入用户聊天框）
- 元素操作坚持 Invoke/SetValue，每步重取（COM 引用随重渲染失效）
- 禁全局键盘注入（type_keys/ SendKeys）——按键会落进任意聚焦窗口

## 验证技术

- **运行中 host 直连探针**：app 日志首行的 `http://127.0.0.1:PORT/?token=X` GET 取
  set-cookie，即可 POST `/api/{method}` 直发任意 RPC（payload `{args:{request:{...}}}`）——
  比独立 boot 探针强在直击运行实例。模板：`%TEMP%/ws-rename-probe.mjs`（形状实证）。
- 测试模型：stepfun/step-5-preview 首选；失效回退 minimax-cn/MiniMax-M2.7（非 highspeed）。
