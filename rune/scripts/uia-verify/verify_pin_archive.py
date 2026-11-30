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
    return app.window(handle=vis[0].handle)
def invoke(el):
    try: el.iface_invoke.Invoke(); return True
    except Exception: return False
def btns(pred):
    try: return [d for d in win().descendants(control_type='Button') if pred(d.element_info.name or '')]
    except Exception: return []

R = []
def step(name, ok, detail=''):
    R.append((name, bool(ok)))
    print(('PASS' if ok else 'FAIL'), name, ('— ' + str(detail)[:90]) if detail else '', flush=True)

time.sleep(1)
# ---- P1-P3: pin/unpin 往返 ----
pins = btns(lambda n: n in ('置顶会话', '取消置顶会话'))
step('P1 pin buttons render', len(pins) >= 1, f'{len(pins)} pin btns')
cands = btns(lambda n: n == '置顶会话')
if cands:
    invoke(cands[0]); time.sleep(1.5)
    unpins = btns(lambda n: n == '取消置顶会话')
    step('P2 pin state flip', len(unpins) >= 1, f'{len(unpins)} unpin btns')
    if unpins:
        invoke(unpins[0]); time.sleep(1.2)
        back = btns(lambda n: n == '取消置顶会话')
        step('P3 unpin roundtrip', len(back) < len(unpins), f'{len(unpins)}→{len(back)}')
else:
    step('P2 pin click', False, 'no unpinned session')
    step('P3 unpin roundtrip', False, 'skipped')

# ---- A1-A4: 归档确定性全环（现场归档→箱显现→展开→恢复→箱空/行回）----
arm = btns(lambda n: n == '归档会话')
step('A1 archive arm buttons render', len(arm) >= 1, f'{len(arm)} rows')
if arm:
    # 点最后一个（列表尾部=最旧会话，影响最小；恢复回路兜底）
    invoke(arm[-1]); time.sleep(0.8)
    conf = btns(lambda n: n == '确认归档')
    step('A2 arm state renders confirm', len(conf) >= 1, f'{len(conf)} confirm btns')
    if conf:
        invoke(conf[0]); time.sleep(1.5)
        # 归档后归档箱头应出现（或计数+1）
        binhdr = btns(lambda n: n.startswith('已归档'))
        step('A3 archive bin appears', len(binhdr) >= 1, f'{len(binhdr)} bin headers')
        if binhdr:
            invoke(binhdr[0]); time.sleep(1.0)
            restores = btns(lambda n: n == '恢复归档会话')
            step('A4 restore buttons render', len(restores) >= 1, f'{len(restores)} restores')
            if restores:
                # 恢复最后一个（=刚归档进去的那个——LIFO 顺序未必，但恢复任一即证链）
                invoke(restores[-1]); time.sleep(1.5)
                after = btns(lambda n: n == '恢复归档会话')
                step('A5 restore roundtrip', len(after) < len(restores), f'{len(restores)}→{len(after)}')
else:
    for x in ('A2','A3','A4','A5'):
        step(x + ' skipped', False, 'no archive arm')

print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R), flush=True)
