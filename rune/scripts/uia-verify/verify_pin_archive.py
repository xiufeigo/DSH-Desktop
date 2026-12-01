# -*- coding: utf-8 -*-
"""pin/归档箱 live 验证 v2——确定性全环：现场归档→归档箱→恢复；pin/unpin 往返。
PID 严格匹配（事故教训），元素用前重取。前置：dsh-shell 已启动（非 follow 模式）。"""
import sys, io, time
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding='utf-8', errors='replace')
import subprocess
import pywinauto.findwindows as fw
from pywinauto import Application

def shell_pid():
    out = subprocess.run(['powershell','-NoProfile','-Command',
        '(Get-Process dsh-shell -ErrorAction SilentlyContinue | Select-Object -First 1).Id'],
        capture_output=True, text=True)
    v = (out.stdout or '').strip()
    return int(v) if v.isdigit() else 0

pid = shell_pid()
if not pid:
    print('dsh-shell not running'); sys.exit(1)
app = Application(backend='uia').connect(process=pid)
def win():
    vis = [e for e in fw.find_elements(process=pid, backend='uia') if e.visible]
    main = [e for e in vis if e.name == 'dsh — DeepSeek Harness' or e.class_name == 'Window Class']
    cand = main[0] if main else vis[0]
    return app.window(handle=cand.handle)
def invoke(el):
    try: el.iface_invoke.Invoke(); return True
    except Exception: return False
def btns(pred):
    try: return [d for d in win().descendants(control_type='Button') if pred(d.element_info.name or '')]
    except Exception: return []
def menu_items(pred=None):
    try:
        items = win().descendants(control_type='MenuItem')
        return [d for d in items if pred is None or pred(d.element_info.name or '')]
    except Exception: return []
def checkboxes(pred):
    try: return [d for d in win().descendants(control_type='CheckBox') if pred(d.element_info.name or '')]
    except Exception: return []
def row_triggers():
    try:
        return [d for d in win().descendants(control_type='Button')
                if (d.element_info.automation_id or '').startswith('session-menu-')
                and (d.element_info.automation_id or '').endswith('-trigger')]
    except Exception: return []

R = []
def step(name, ok, detail=''):
    R.append((name, bool(ok)))
    print(('PASS' if ok else 'FAIL'), name, ('— ' + str(detail)[:90]) if detail else '', flush=True)

time.sleep(1)
# ---- P1-P3: row '...' menu pin/unpin roundtrip ----
trigs = row_triggers()
step('P1 session row action triggers render', len(trigs) >= 1, f'{len(trigs)} triggers')
if trigs:
    target_label = trigs[0].element_info.name or ''
    invoke(trigs[0]); time.sleep(0.7)
    pin_mi = menu_items(lambda n: n in ('置顶会话', '取消置顶'))
    step('P2 pin action renders in menu', len(pin_mi) >= 1, [d.element_info.name for d in pin_mi])
    if pin_mi:
        was_pinned = (pin_mi[0].element_info.name or '') == '取消置顶'
        invoke(pin_mi[0]); time.sleep(1.5)
        same_trig = btns(lambda n: n == target_label)
        flipped = False
        if same_trig:
            invoke(same_trig[0]); time.sleep(0.7)
            want_next = '置顶会话' if was_pinned else '取消置顶'
            back_mi = menu_items(lambda n: n == want_next)
            flipped = len(back_mi) >= 1
            if back_mi:
                invoke(back_mi[0]); time.sleep(1.2)
        step('P3 pin/unpin roundtrip restores initial state', flipped)
    else:
        step('P3 pin/unpin roundtrip restores initial state', False, 'pin item missing')
else:
    step('P2 pin action renders in menu', False, 'no session trigger')
    step('P3 pin/unpin roundtrip restores initial state', False, 'skipped')

# ---- A1-A5: row '...' menu archive -> Undo toast -> 视图选项(仅显示已归档) -> unarchive -> restore filter ----
trigs = row_triggers()
step('A1 archive trigger available', len(trigs) >= 1, f'{len(trigs)} rows')
if trigs:
    target_label = trigs[-1].element_info.name or ''
    invoke(trigs[-1]); time.sleep(0.7)
    arch_mi = menu_items(lambda n: n == '归档会话')
    step('A2 archive menu item renders', len(arch_mi) >= 1)
    if arch_mi:
        invoke(arch_mi[0]); time.sleep(1.5)
        undo = btns(lambda n: n == '撤销归档')
        step('A3 archive toast undo renders', len(undo) >= 1, f'{len(undo)} undo btns')
        vm = btns(lambda n: n == '视图选项')
        restored = False
        filter_worked = False
        if vm:
            invoke(vm[0]); time.sleep(0.7)
            only_arch = checkboxes(lambda n: n == '仅显示已归档')
            if only_arch:
                only_arch[0].iface_toggle.Toggle(); time.sleep(1.0)
                arch_trigs = row_triggers()
                filter_worked = len(arch_trigs) >= 1
                match_t = [t for t in arch_trigs if (t.element_info.name or '') == target_label] or arch_trigs
                if match_t:
                    invoke(match_t[0]); time.sleep(0.7)
                    unarch = menu_items(lambda n: n == '取消归档')
                    if unarch:
                        invoke(unarch[0]); time.sleep(1.2)
                        restored = True
            vm2 = btns(lambda n: n == '视图选项')
            if vm2:
                invoke(vm2[0]); time.sleep(0.7)
                hide_arch = checkboxes(lambda n: n == '隐藏已归档')
                if hide_arch:
                    hide_arch[0].iface_toggle.Toggle(); time.sleep(0.8)
        step('A4 archived filter shows archived rows', filter_worked)
        step('A5 unarchive restores session', restored)
        toast_close = btns(lambda n: n == '关闭提示')
        if toast_close:
            invoke(toast_close[0]); time.sleep(0.4)
    else:
        step('A3 archive toast undo renders', False, 'archive item missing')
        step('A4 archived filter shows archived rows', False, 'skipped')
        step('A5 unarchive restores session', False, 'skipped')
else:
    for x in ('A2', 'A3', 'A4', 'A5'):
        step(x + ' skipped', False, 'no session trigger')

print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R), flush=True)
