# -*- coding: utf-8 -*-
import json, io, os
from pywinauto import Application

TMP = os.path.join(os.environ['LOCALAPPDATA'], 'Temp', 'dsh-verify')
os.makedirs(TMP, exist_ok=True)
out = io.open(os.path.join(TMP, 'phase-a.json'), 'w', encoding='utf-8')
result = {}
app = Application(backend='uia').connect(process=11560)
win = app.window(title_re='.*DeepSeek.*')

all_els = []
for d in win.descendants():
    try:
        all_els.append({'type': d.element_info.control_type, 'name': d.element_info.name or ''})
    except Exception:
        pass

result['total'] = len(all_els)
result['edits'] = [e['name'] for e in all_els if e['type'] == 'Edit']
result['conn_status'] = [e['name'] for e in all_els if '连接' in (e['name'] or '')][:3]
result['session_rows'] = [e['name'] for e in all_els if e['type'] == 'Button'
    and e['name'] and not e['name'].startswith(('+', '刷新', '重命名', '归档', '最小化', '最大化', '关闭'))][:10]
result['titlebar_texts'] = [e['name'] for e in all_els if e['type'] == 'Text'][:25]

json.dump(result, out, ensure_ascii=False, indent=1)
out.close()
print('done')
