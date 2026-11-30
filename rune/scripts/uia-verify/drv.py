# -*- coding: utf-8 -*-
"""dsh-shell UIA 驱动库——所有验证脚本共用。"""
import os, time, json, io
from pywinauto import Application, findwindows
from pywinauto.keyboard import send_keys

TMP = os.path.join(os.environ['LOCALAPPDATA'], 'Temp', 'dsh-verify')
os.makedirs(TMP, exist_ok=True)

def connect(pid):
    app = Application(backend='uia').connect(process=pid)
    elems = findwindows.find_elements(process=pid, backend='uia')
    visible = [e for e in elems if e.visible and 'DeepSeek' in (e.name or '')]
    if not visible:
        raise RuntimeError(f'no visible DeepSeek window among {len(elems)} elements')
    return app, app.window(handle=visible[0].handle)

def dump(win, ctrl=None, nonempty=True):
    rows = []
    for d in win.descendants(control_type=ctrl) if ctrl else win.descendants():
        try:
            n = d.element_info.name or ''
            if nonempty and not n:
                continue
            rows.append((d.element_info.control_type, n))
        except Exception:
            pass
    return rows

def find(win, ctrl, name, exact=True):
    for d in win.descendants(control_type=ctrl):
        try:
            n = d.element_info.name or ''
            if (n == name) if exact else (name in n):
                return d
        except Exception:
            pass
    return None

def find_all(win, ctrl, pred):
    rows = []
    for d in win.descendants(control_type=ctrl):
        try:
            if pred(d.element_info.name or ''):
                rows.append(d)
        except Exception:
            pass
    return rows

def save(name, obj):
    io.open(os.path.join(TMP, name), 'w', encoding='utf-8').write(json.dumps(obj, ensure_ascii=False, indent=1))
