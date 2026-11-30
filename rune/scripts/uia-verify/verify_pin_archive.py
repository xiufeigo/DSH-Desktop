# -*- coding: utf-8 -*-
"""pin/归档箱 live 验证——PID 严格匹配（事故教训），元素用前重取。
前置：dsh-shell 已启动（非 follow 模式，侧栏完整）。"""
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
# ---- P1: pin 钮存在 ----
pins = btns(lambda n: n in ('置顶会话', '取消置顶会话'))
step('P1 pin buttons render', len(pins) >= 1, f'{len(pins)} pin btns')
if not pins:
    for n, ok in R: pass
    print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R)); sys.exit(1)

# 记录目标行标题（第一个 pin 钮所在行）——点第一个未 pin 的
target = None
for d in btns(lambda n: n == '置顶会话'):
    target = d; break
if target is None:
    step('P2 pin click', False, 'no unpinned session available')
else:
    invoke(target); time.sleep(1.5)
    # pin 后应出现「取消置顶会话」
    unpins = btns(lambda n: n == '取消置顶会话')
    step('P2 pin state flip', len(unpins) >= 1, f'{len(unpins)} unpin btns')
    # 再点回滚（不留测试残留）
    if unpins:
        invoke(unpins[0]); time.sleep(1.2)
        back = btns(lambda n: n == '取消置顶会话')
        step('P3 unpin roundtrip', len(back) == 0 or len(back) < len(unpins), 'restored')

# ---- A1: 归档箱节 ----
# 先归档一个测试会话：找归档确认流行内「归档」——需要会话行 ✕。
# 直接利用既有归档（若用户已归档过）或现场归档一个 smoke 会话。
binhdr = btns(lambda n: n.startswith('已归档') or '已归档（' in n)
if not binhdr:
    # 现场归档：找任意 ✕（archive arm 触发——label 查「归档」二段）
    arms = btns(lambda n: n == '归档会话' or '归档' == n)
    # 行 ✕ 的 label 未考——尝试找 confirm 流
    step('A1 archive bin header', False, 'no archived sessions and live-archive path not scripted')
else:
    step('A1 archive bin header', True, 'bin exists')
    invoke(binhdr[0]); time.sleep(1.0)
    restores = btns(lambda n: n == '恢复归档会话')
    step('A2 restore buttons render', len(restores) >= 1, f'{len(restores)} restores')
    if restores:
        invoke(restores[0]); time.sleep(1.5)
        after = btns(lambda n: n == '恢复归档会话')
        step('A3 restore roundtrip', len(after) < len(restores), f'{len(restores)}→{len(after)}')

print('== SUMMARY:', sum(1 for _, ok in R if ok), '/', len(R), flush=True)
