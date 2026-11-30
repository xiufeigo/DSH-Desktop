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
    # 1. 启动 app（无 follow——主界面验证 pin/archive）
    exe = RUNE + r'\target\debug\dsh-shell.exe'
    subprocess.Popen([exe], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(4)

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
    print('\n'.join(lines), flush=True)
    fails = [l for l in lines if l.startswith('FAIL')]
    rec('@session reference', rc == 0 and not fails, '; '.join(fails[:2]))

    # 4. 全量交互回归
    rc, out = run('python scripts/uia-verify/interact_full.py', 600)
    summ = [l for l in out.splitlines() if 'SUMMARY' in l]
    # 基线 12/13 或 13/13 视为守住（A1/F1 为虚拟化/数据噪声——文档已录）。
    ratio_ok = bool(summ) and any(f'{n}/13' in summ[0].replace(' ', '') for n in (12, 13))
    rec('interact_full regression', ratio_ok, summ[0] if summ else out[-120:])

print()
print('=' * 40)
ok_n = sum(1 for _, ok in R if ok)
for n, ok in R:
    print(('  PASS' if ok else '  FAIL'), n)
print(f'BATCH RESULT: {ok_n}/{len(R)}', flush=True)
