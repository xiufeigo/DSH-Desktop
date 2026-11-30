# -*- coding: utf-8 -*-
import sys, time
sys.path.insert(0, r'C:\Users\xiufe\AppData\Local\Temp\dsh-verify')
from drv import connect, find_all, save

result = {}
app, win = connect(11560)

btns = [d.element_info.name for d in find_all(win, 'Button', lambda n: '归档' in n)]
result['archive_buttons'] = btns[:6]
yes = find_all(win, 'Button', lambda n: n == '确认归档')
if yes:
    yes[0].invoke()
    time.sleep(2.5)
    ids = [d.element_info.name for d in win.descendants() if (d.element_info.name or '').startswith('#session-f442')]
    result['f442_after_confirm'] = ids
    result['archived'] = len(ids) == 0
else:
    result['archived'] = False
    result['err'] = 'confirm button not found'
save('e2.json', result)
print('done')
