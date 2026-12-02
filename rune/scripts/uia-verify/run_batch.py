# -*- coding: utf-8 -*-
"""会后批量验证母脚本：pin/archive + @session 引用 + 全量回归。
用法：python run_batch.py  —— 前置：无（自动构建+启动+逐项跑+汇总）。"""
import subprocess, sys, io, os, time
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding='utf-8', errors='replace')
ROOT = r'C:\sensorsdata\main\program\DSH-Desktop'
RUNE = ROOT + r'\rune'
os.chdir(RUNE)

def run(cmd, timeout=600):
    print(f'== $ {cmd}', flush=True)
    r = subprocess.run(cmd, shell=True, capture_output=True, text=True,
                       encoding='utf-8', errors='replace', timeout=timeout)
    out = (r.stdout or '') + (r.stderr or '')
    return r.returncode, out

R = []
def rec(name, ok, detail=''):
    R.append((name, bool(ok)))
    print(('PASS' if ok else 'FAIL'), name, ('— ' + str(detail)[:100]) if detail else '', flush=True)

# 0. 杀旧实例+构建
subprocess.run('taskkill /F /IM dsh-shell.exe 2>nul', shell=True, capture_output=True)
time.sleep(1)
rc, out = run('"C:/Users/xiufe/.rustup/toolchains/1.97.1-x86_64-pc-windows-msvc/bin/cargo.exe" build -p dsh-shell 2>&1', 900)
rec('build', rc == 0, out[-160:] if rc else '')

if rc == 0:
    # 1. 启动 app（无 follow——主界面验证 pin/archive；按 PID 轮询等待 session-0 UIA 就绪，避免冷启竞态）
    exe = RUNE + r'\target\debug\dsh-shell.exe'
    proc = subprocess.Popen([exe], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        import pywinauto.findwindows as fw
        from pywinauto import Application
        app = Application(backend='uia').connect(process=proc.pid)
        deadline = time.time() + 20.0
        ready = False
        while time.time() < deadline and proc.poll() is None:
            try:
                vis = [e for e in fw.find_elements(process=proc.pid, backend='uia') if e.visible]
                main = [e for e in vis if e.name == 'dsh — DeepSeek Harness' or e.class_name == 'Window Class']
                cand = main[0] if main else (vis[0] if vis else None)
                if cand is not None:
                    win = app.window(handle=cand.handle)
                    if any((d.element_info.automation_id or '') == 'session-0' for d in win.descendants(control_type='Button')):
                        ready = True
                        break
            except Exception:
                pass
            time.sleep(0.5)
        time.sleep(1.5 if ready else 0.5)
    except Exception:
        time.sleep(8)

    # 2. pin/archive 验证（既有脚本）
    rc, out = run('python scripts/uia-verify/verify_pin_archive.py', 240)
    passed = 'SUMMARY' in out and out.split('SUMMARY')[1].strip().startswith(tuple(str(i) for i in range(3, 20)))
    lines = [l for l in out.splitlines() if l.startswith(('PASS', 'FAIL', '=='))]
    print('\n'.join(lines[:14]), flush=True)
    fails = [l for l in lines if l.startswith('FAIL')]
    rec('pin/archive roundtrip', rc == 0 and not fails, '; '.join(fails[:2]))

    # 3. @session 引用验证
    rc, out = run('python scripts/uia-verify/verify_session_ref.py', 120)
    lines = [l for l in out.splitlines() if l.startswith(('PASS', 'FAIL'))]
    if lines:
        print('\n'.join(lines), flush=True)
    elif rc != 0:
        print(out[-400:], flush=True)
    fails = [l for l in lines if l.startswith('FAIL')]
    rec('@session reference', rc == 0 and not fails, '; '.join(fails[:2]) or (out[-200:] if rc != 0 else ''))

    # 4. 全量交互回归
    rc, out = run('python scripts/uia-verify/interact_full.py', 600)
    summ = [l for l in out.splitlines() if 'SUMMARY' in l]
    rec('interact_full regression', rc == 0 and bool(summ), summ[0] if summ else out[-120:])

print()
print('=' * 40)
ok_n = sum(1 for _, ok in R if ok)
for n, ok in R:
    print(('  PASS' if ok else '  FAIL'), n)
print(f'BATCH RESULT: {ok_n}/{len(R)}', flush=True)
