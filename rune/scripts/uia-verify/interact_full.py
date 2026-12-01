# -*- coding: utf-8 -*-
"""dsh-shell 模型无关交互验证套件——系统性覆盖无需模型 turn 的交互面。

用法：先启动 app（实例唯一），再跑本脚本。全部元素用前重取（UIA 引用
在重渲染后失效是本环境的主要噪声源），全部操作带重试。
"""
import sys, io, time
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding='utf-8', errors='replace')
sys.path.insert(0, 'C:/sensorsdata/main/program/DSH-Desktop/rune/scripts/uia-verify')
import pywinauto.findwindows as fw
from pywinauto import Application

R = []
def step(name, ok, detail=''):
    R.append((name, bool(ok)))
    print(('PASS' if ok else 'FAIL'), name, ('— ' + str(detail)[:100]) if detail else '', flush=True)

def shell_pid():
    """dsh-shell.exe 的精确 PID——绝不回退标题匹配：Devin 桌面端/浏览器预览
    等窗口标题同样含 dsh，误连会把测试按键打进用户正在用的应用（实证事故）。"""
    import subprocess
    out = subprocess.run(
        ['powershell', '-NoProfile', '-Command',
         '(Get-Process dsh-shell -ErrorAction SilentlyContinue | Select-Object -First 1).Id'],
        capture_output=True, text=True)
    pid = (out.stdout or '').strip()
    return int(pid) if pid.isdigit() else 0

def connect():
    pid = shell_pid()
    if not pid:
        raise RuntimeError('dsh-shell.exe 未运行——先启动再跑套件')
    elems = fw.find_elements(process=pid, backend='uia')
    vis = [e for e in elems if e.visible]
    main = [e for e in vis if e.name == 'dsh — DeepSeek Harness' or e.class_name == 'Window Class']
    cand = main[0] if main else (vis[0] if vis else None)
    if cand is None: raise RuntimeError('shell 进程无可见窗口')
    app = Application(backend='uia').connect(process=pid)
    return app, app.window(handle=cand.handle)

app, win = connect()

# 开局态复位：模态遮挡会级联毒化全部断言——上轮残留的设置面板先关掉。
time.sleep(0.5)
for d in win.descendants(control_type='Button'):
    if (d.element_info.name or '') == '关闭设置':
        try: d.iface_invoke.Invoke()
        except Exception: pass
        time.sleep(0.8)
        break

def invoke(el):
    try: el.iface_invoke.Invoke(); return True
    except Exception: return False

def refresh():
    global win
    _, win = connect()

def buttons(pred):
    try: return [d for d in win.descendants(control_type='Button') if pred(d.element_info.name or '')]
    except Exception: return []
def texts(pred):
    try: return [d.element_info.name for d in win.descendants(control_type='Text') if pred(d.element_info.name or '')]
    except Exception: return []
def composer():
    """重取 composer——窗口中最后一个 Edit（搜索/重命名输入框在其前）。"""
    try:
        eds = [d for d in win.descendants(control_type='Edit')]
        return eds[-1] if eds else None
    except Exception: return None

def type_composer(text, settle=1.2):
    """可靠输入：重取 + 重试 3 次。"""
    for _ in range(3):
        c = composer()
        if c is None: time.sleep(0.5); continue
        try:
            c.iface_value.SetValue(text)
            time.sleep(settle)
            return True
        except Exception:
            time.sleep(0.5)
    return False

def composer_value():
    c = composer()
    try: return c.iface_value.CurrentValue if c else None
    except Exception: return None

# ============ A. 会话面 ============
# Wave 1 侧栏可能以工作区或未分组渲染，直接用 automation_id session-<n> 识别会话行。
all_buttons = win.descendants(control_type='Button')
rows = [
    d for d in all_buttons
    if (d.element_info.automation_id or '').startswith('session-')
    and (d.element_info.automation_id or '').removeprefix('session-').isdigit()
]
step('A1 sidebar sessions render', len(rows) >= 1, f'{len(rows)} rows')
if rows:
    try:
        invoke(rows[0]); time.sleep(2.5)
    except Exception as e:
        print('row nav err', e, flush=True)
    step('A2 timeline loads on select', len(texts(lambda n: len(n) > 30)) >= 2)

# ============ B. 斜杠命令面（等目录充分到达）============
type_composer('/', settle=3.0)   # 触发懒拉取并等目录
type_composer('/per', settle=1.5)
cmds = buttons(lambda n: (n or '').startswith('补全 /'))
step('B1 slash command candidates', len(cmds) >= 1, [b.element_info.name[:34] for b in cmds[:3]] or 'none')
if cmds:
    target = [b for b in cmds if 'permission' in (b.element_info.name or '')] or cmds
    invoke(target[0]); time.sleep(0.8)
    v = composer_value() or ''
    step('B2 completion refills composer', v.startswith('/') and len(v) > 3, repr(v[:30]))

# skill 候选
type_composer('/gemini', settle=1.5)
sk = buttons(lambda n: 'skill' in (n or ''))
step('B3 skill candidates render', len(sk) >= 1, [b.element_info.name[:40] for b in sk[:2]])
if sk:
    invoke(sk[0]); time.sleep(0.8)
    v = composer_value() or ''
    step('B4 skill completion refill', v.startswith('/') and ' ' in v, repr(v[:40]))

# ============ C. @ 文件提及 ============
type_composer('@car', settle=2.0)
atc = texts(lambda n: 'Cargo.toml' in (n or ''))
step('C1 @mention candidates', len(atc) >= 1, atc[:2])
# 回填闭环
# 前缀锁定补全候选（label 是「引用 <path>」）——宽松子串会误中时间线
# 工具行文件 chip（实证：'Read the file Cargo.toml in' 抢走点击，C2 假败）。
# session 候选也含「引用」前缀（引用会话 …）——排他锁定文件候选
# （引用 <path> 空格分隔），且回填必须是文件 mention 非 @[](dsh-session:)。
atbtn = buttons(lambda n: (n or '').startswith('引用 ') and not (n or '').startswith('引用会话') and 'Cargo' in n)
if atbtn:
    invoke(atbtn[0]); time.sleep(0.8)
    v = composer_value() or ''
    step('C2 @mention refill closed-loop', v.startswith('@') and len(v) > 6 and v.endswith(' ') and 'dsh-session:' not in v, repr(v[:40]))
else:
    step('C2 @mention refill closed-loop', False, 'candidate button not found')

type_composer('', settle=0.5)

# ============ D. 设置面（React 兼容层）============
# 官方左下角双态：未登录是设置行直接开面板；已登录点开上弹 AccountMenu，点「设置」进设置面板。
gear = buttons(lambda n: n.startswith('账号 ') or n in ('⚙', '设置', '⚙ 设置', 'Settings'))
step('D1 account/settings entry present', len(gear) >= 1)
if gear:
    label0 = gear[0].element_info.name or ''
    invoke(gear[0]); time.sleep(0.9)
    if label0.startswith('账号 '):
        refresh()
        mis = [d for d in win.descendants(control_type='MenuItem') if (d.element_info.name or '') == '设置']
        if mis:
            invoke(mis[0]); time.sleep(1.0)
    dlg = texts(lambda n: 'React' in (n or '') or '兼容层' in (n or ''))
    step('D2 settings dialog + compat-layer copy', len(dlg) >= 2, dlg[:2])
    hint = texts(lambda n: '报错' in (n or '') or '未启动' in (n or '') or '按需' in (n or ''))
    step('D3 react-plugin warning hint', len(hint) >= 1, hint[:1])
    # 关闭面板——实名「关闭设置」（绝不碰「关闭」=窗口关闭，round-8 事故）
    x = buttons(lambda n: n == '关闭设置')
    if x:
        invoke(x[0]); time.sleep(0.8)
    else:
        step('D4 settings close button found', False, 'named button missing')

# ============ E. 搜索面 ============
# 官方默认只露 magnifier；点击后才展开搜索输入框。
search_btn = buttons(lambda n: n == '搜索会话')
if search_btn:
    invoke(search_btn[0]); time.sleep(0.8)
eds = []
try: eds = [d for d in win.descendants(control_type='Edit')]
except Exception: pass
step('E1 search expands edit controls', len(eds) >= 2, f'{len(eds)} edits')
clr = buttons(lambda n: n == '清除搜索')
if clr:
    invoke(clr[0]); time.sleep(0.6)


# ============ G. 视图选项（官方 grouping/order/archive 菜单）============
# checked 菜单项在 UIA 暴露为 CheckBox/Toggle（非 Invoke）；每次操作后菜单关闭，
# 下一轮重新 Invoke trigger。最后恢复 workspace 分组，避免污染后续交互/用户现场。
def view_item(name):
    try:
        return [d for d in win.descendants(control_type='CheckBox') if (d.element_info.name or '') == name]
    except Exception:
        return []

def group_headers():
    try:
        return [d for d in win.descendants(control_type='Button') if (d.element_info.automation_id or '').startswith('group-')]
    except Exception:
        return []

def open_view_menu():
    global win
    refresh()
    tr = buttons(lambda n: n == '视图选项')
    if not tr:
        return False
    ok = invoke(tr[0])
    time.sleep(0.7)
    refresh()
    return ok

g0 = buttons(lambda n: n == '视图选项')
step('G1 view-options trigger renders', len(g0) >= 1)
if open_view_menu():
    labels = texts(lambda n: n in ('分组方式', '排序方式', '筛选会话'))
    items = []
    try:
        items = [d.element_info.name or '' for d in win.descendants(control_type='CheckBox')]
    except Exception:
        pass
    want = {'按工作区', '按工作区树', '单列表', '手动排序', '最近更新', '隐藏已归档', '全部对话（显示已归档）', '仅显示已归档'}
    step('G2 view-options official entries', len(labels) == 3 and want.issubset(set(items)), f'{len(labels)} labels {len(items)} items')
    flat = view_item('单列表')
    if flat:
        try:
            flat[0].iface_toggle.Toggle()
            time.sleep(1.0)
            refresh()
            step('G3 flat grouping hides group headers', len(group_headers()) == 0, f'{len(group_headers())} headers')
        except Exception as e:
            step('G3 flat grouping hides group headers', False, e)
    else:
        step('G3 flat grouping hides group headers', False, '单列表 item missing')
    if open_view_menu():
        grouped = view_item('按工作区')
        if grouped:
            try:
                grouped[0].iface_toggle.Toggle()
                time.sleep(1.0)
                refresh()
                step('G4 workspace grouping restores group headers', len(group_headers()) >= 1, f'{len(group_headers())} headers')
            except Exception as e:
                step('G4 workspace grouping restores group headers', False, e)
        else:
            step('G4 workspace grouping restores group headers', False, '按工作区 item missing')
    else:
        step('G4 workspace grouping restores group headers', False, 'menu reopen failed')
else:
    step('G2 view-options official entries', False, 'menu open failed')
    step('G3 flat grouping hides group headers', False, 'menu open failed')
    step('G4 workspace grouping restores group headers', False, 'menu open failed')

# ============ F. 子会话分组徽标 ============
# 数据依赖探针：host 当前没有 subagent 时不构成回归，跳过而不记失败。
sub = texts(lambda n: '↳' in (n or ''))
subb = buttons(lambda n: '↳' in (n or ''))
if len(sub) + len(subb) >= 1:
    step('F1 subagent badge renders', True, f'{len(sub)+len(subb)} badges')
else:
    print('SKIP F1 subagent badge renders — no subagent session in current host data', flush=True)

print()
print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R), 'passed')
sys.exit(0 if all(ok for _, ok in R) else 1)
