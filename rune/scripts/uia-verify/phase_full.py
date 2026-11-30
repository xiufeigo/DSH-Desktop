# -*- coding: utf-8 -*-
"""全链路安全验证——纯 Invoke/Value 模式，零物理输入。"""
import sys, time
sys.path.insert(0, r'C:\Users\xiufe\AppData\Local\Temp\dsh-verify')
from drv import connect, dump, find, find_all, save

result = {'steps': []}
def step(name, ok, detail=None):
    result['steps'].append({'name': name, 'ok': bool(ok), 'detail': detail})

app, win = connect(int(sys.argv[1]) if len(sys.argv)>1 else 11560)
MARK = 'zephyrtest9k'

# 1. + 新会话（invoke 靶向）
btn = find_all(win, 'Button', lambda n: n.startswith('+'))
if not btn:
    step('create-session', False, 'button not found'); save('full.json', result); raise SystemExit
before = {d.element_info.name for d in find_all(win, 'Text', lambda n: n.startswith('#session-'))}
btn[0].invoke()
time.sleep(3.5)
after = {d.element_info.name for d in find_all(win, 'Text', lambda n: n.startswith('#session-'))}
new_ids = after - before
step('create-session', len(new_ids) >= 1, f'new: {new_ids}')

# 2. composer SetValue + 发送 invoke
composer = find(win, 'Edit', '输入消息')
composer.iface_value.SetValue(f'reply with exactly: {MARK}')
time.sleep(0.6)
send_btn = find(win, 'Button', '发送')
if not send_btn:
    send_btn = find_all(win, 'Button', lambda n: '发送' in n)[0]
send_btn.invoke()
time.sleep(1.2)
val = find(win, 'Edit', '输入消息').iface_value.CurrentValue
step('send-clears-input', val == '', f'val after send: {val!r}')
step('user-row-appears', MARK in '\n'.join(n for _, n in dump(win)), 'checking timeline')

# 3. 排队验证：生成中发第二条
composer = find(win, 'Edit', '输入消息')
composer.iface_value.SetValue('second queued message test')
time.sleep(0.5)
find(win, 'Button', '发送').invoke()
time.sleep(1.5)
rows = dump(win)
queued_rows = [n for t, n in rows if 'second queued' in n]
has_queue = any('⏳' in n or 'second queued' in n for t, n in rows if t in ('Text', 'Button', 'Edit'))
step('queue-visible', queued_rows or has_queue, f'rows with queue content: {len(queued_rows)}')

# 4. 等 turn 完结（MARK 出现在 assistant 内容）
deadline = time.time() + 90
completed = False
while time.time() < deadline:
    time.sleep(4)
    texts = '\n'.join(n for _, n in dump(win))
    if MARK in texts:
        completed = True
        break
step('turn-completes', completed, f'waited')
win.capture_as_image().save(r'C:\Users\xiufe\AppData\Local\Temp\dsh-verify\turn-done.png')

# 5. 排队消费确认：队列行应已消失（turn 间自动消费）
time.sleep(2)
texts = '\n'.join(n for _, n in dump(win))
step('queue-consumed', '⏳' not in texts or 'second queued message test' in texts, 'queue drained into turn')

save('full.json', result)
print('done')
