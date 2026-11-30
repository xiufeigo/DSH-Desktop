# UIA 交互验证（dsh-shell）

Windows UI Automation 驱动的真实窗口交互验证——rune 经 AccessKit 暴露完整
可访问性树，pywinauto 可读取全部元素并以 InvokePattern/ValuePattern 靶向驱动。

## 铁律（2026-11-30 微信事故教训）

**禁止全局输入注入**（pywinauto `send_keys`、SendInput、keybd_event 等）——
它们进入前台窗口，而前台窗口可能是用户正在用的任何应用。本仓库实证事故：
验证脚本的测试文本被注入微信输入框并随 Enter 误发到工作群。

**只允许元素靶向模式**：

| 交互 | 安全 API | 说明 |
|---|---|---|
| 点击按钮 | `el.invoke()` | InvokePattern 直达元素，不需前台 |
| 文本输入 | `el.iface_value.SetValue(text)` | ValuePattern 直达元素，触发 on_input_change |
| 读状态 | `win.descendants()` | UIA 树读取，任意时刻安全 |
| 截图 | `win.capture_as_image()` | PrintWindow 后台可用（被遮挡时拍到遮挡物——先查判） |

键绑定交互（Enter 提交、↑ 历史召回）无法用后台 UIA 验证——由发送按钮等价路径
+ reducer 单测覆盖。

## 用法

```bash
# 1. 启动真实窗口的 dsh-shell（非 smoke）
./target/debug/dsh-shell.exe &

# 2. 改脚本里的 pid 或用 connect(pid) — 然后跑验证
python rune/scripts/uia-verify/phase_full.py
```

`drv.py` 是驱动库：`connect/dump/find/find_all/save`。所有脚本结果写
`%LOCALAPPDATA%/Temp/dsh-verify/*.json`（UTF-8）。

## 已验证面（2026-11-30，真实 host 实证）

- 窗口/连接状态/侧栏会话列表/三输入框存在性
- 斜杠补全：`/` 出全 6 项、`/p` 过滤为 permission/plan 两项
- 新建会话 → composer 发送 → 输入框清空 → 用户行落时间线
- 生成中第二条 prompt 排队可见 → turn 完结 → 队列自动消费
- 归档二段确认：armed（确认归档/取消归档按钮出现）→ 确认 → 行消失
- turn 生命周期完整：思考行/注入行/turn 结束·completed 标记全部正确
