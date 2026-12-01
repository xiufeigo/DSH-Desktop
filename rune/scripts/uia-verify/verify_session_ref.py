# -*- coding: utf-8 -*-
"""@session 引用 live 验证——PID 严格匹配。前置：dsh-shell 运行中。"""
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

R = []
def step(name, ok, detail=''):
    R.append((name, bool(ok)))
    print(('PASS' if ok else 'FAIL'), name, ('— ' + str(detail)[:90]) if detail else '', flush=True)

time.sleep(1)
w = win()
eds = [d for d in w.descendants(control_type='Edit')]
comp = eds[-1]
# 裸 @ 触发（空 query 匹配全部会话——零数据依赖；至多 3 个候选）
comp.iface_value.SetValue('@')
time.sleep(2.0)
w = win()
sess_cands = [d for d in w.descendants(control_type='Button') if (d.element_info.name or '').startswith('引用会话')]
step('S1 session candidates render', len(sess_cands) >= 1, [(d.element_info.name or '')[:36] for d in sess_cands[:2]])
if sess_cands:
    invoke(sess_cands[0]); time.sleep(1.0)
    w = win()
    eds = [d for d in w.descendants(control_type='Edit')]
    v = eds[-1].iface_value.CurrentValue or ''
    ok = v.startswith('@[') and '](dsh-session:' in v and v.endswith(' ')
    step('S2 mention insertion format', ok, repr(v[:60]))
    # 清理（不发送——引用 capture 是 host 侧行为，smoke 验证过编码即可）
    try: eds[-1].iface_value.SetValue('')
    except Exception: pass
print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R), flush=True)
