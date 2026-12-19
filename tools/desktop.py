"""Drive the installed production binary on a private Xvfb server."""
from pathlib import Path
from PIL import Image, ImageGrab
from subprocess import run
import json
import os
import time

home = Path(os.environ['HOME'])
keyboard = os.environ.get('REDACTION_DESKTOP_INPUT') == 'keyboard'
original = home / 'input' / 'invoice.pdf'
project = home / 'work' / 'private.opaca'
original.parent.mkdir()
project.parent.mkdir()
original_bytes = Path('fixtures/invoice.pdf').read_bytes()
original.write_bytes(original_bytes)
copy = home / 'shared.pdf'

def x(*args, text=None):
    p=run(['xdotool',*map(str,args)],input=text,text=True,capture_output=True)
    if args[0] != 'search':
        p.check_returncode()
    return p.stdout.strip()
def find(name):
    for _ in range(40):
        ids=x('search','--onlyvisible','--name',name)
        if ids:
            wid=ids.splitlines()[-1]
            x('windowfocus','--sync',wid)
            time.sleep(.35)
            return wid
        time.sleep(.1)
    raise RuntimeError(f'missing window {name}')
def keys(*keys):
    x('key','--clearmodifiers',*keys)
    time.sleep(.4)
def click(wid,x1,y1):
    assert not keyboard
    x('mousemove','--window',wid,x1,y1,'click',1)
    time.sleep(.5)
def capture(name):
    prefix = 'keyboard-' if keyboard else ''
    ImageGrab.grab().save('evidence/desktop-'+prefix+name+'.png')
def type_text(value):
    x('type','--delay','10','--file','-',text=str(value))
def choose(title,path):
    wid=find(title)
    if title.startswith(('Save','Export')): keys('ctrl+a')
    else: keys('ctrl+l','ctrl+a')
    saving=title.startswith(('Save','Export'))
    type_text(str(path) if saving else str(path.parent)+'/')
    time.sleep(.45)
    keys('Return')
    time.sleep(.6)
    if x('search','--onlyvisible','--name',title):
        if saving: keys('Return')
        elif keyboard: keys('Return')
        else: x('mousemove','--window',wid,245,94,'click','--repeat','2','--delay',100,1)
        time.sleep(.7)
    assert not x('search','--onlyvisible','--name',title),title
    print(title, 'accepted',flush=True)
def launch():
    run(['gtk-launch','io.snapcraft.opaca'],check=True)
    w=find('^Opaca$')
    pid = x('getwindowpid', w)
    assert Path('/proc', pid, 'exe').samefile(Path(os.environ['PREFIX']) / 'bin/opaca-redact')
    run(['gtk-launch','io.snapcraft.opaca'],check=True)
    time.sleep(.5)
    assert x('search','--onlyvisible','--name','^Opaca$') == w
    assert x('getwindowpid', w) == pid
    print('desktop launched, same installed process on second activation',flush=True)
    return w
def wait_until(predicate, description):
    for _ in range(50):
        if predicate():
            return
        time.sleep(.1)
    raise AssertionError(description)
def saved_cursor():
    return json.loads(project.read_bytes())['cursor'] if project.exists() else None
try:
    print('Installed keyboard-only workflow' if keyboard else 'Installed pointer workflow',flush=True)
    w=launch()
    keys('ctrl+o')
    choose('Open Document',original)
    x('windowfocus',w)
    if keyboard:
        keys('ctrl+b')
        # Tab through Apply to focus Left, then enter the four coordinates.
        keys('Tab','Tab')
        for value in (30,130,110,146):
            keys('ctrl+a')
            type_text(value)
            keys('Tab')
        keys('Tab','Tab','space')
        keys('Page_Down','Page_Up')
    else:
        x('mousemove','--window',w,320,268,'mousedown',1,'mousemove','--window',w,422,302,'mouseup',1)
    time.sleep(.4)
    capture('editing')
    keys('ctrl+s')
    choose('Save Private Project',project)
    wait_until(lambda: saved_cursor() == 1, 'blackout project was not saved')
    if keyboard:
        edit, = json.loads(project.read_bytes())['states'][1]
        assert edit['page'] == 0 and edit['style'] is None
        assert edit['area'] == dict(x=30.,y=130.,r=110.,b=146.)
    print('saved project',flush=True)
    x('windowfocus',w)
    keys('ctrl+q')
    assert not x('search','--onlyvisible','--name','^Opaca$')
    w=launch()
    keys('ctrl+p')
    choose('Open Private Project',project)
    choose('Locate Original',original)
    x('windowfocus',w)
    if keyboard:
        for change, cursor in [('ctrl+z', 0), ('ctrl+shift+z', 1)]:
            keys(change,'ctrl+s')
            wait_until(lambda: saved_cursor() == cursor, f'expected saved history cursor {cursor}')
    else:
        keys('ctrl+z','ctrl+shift+z')
    if keyboard:
        keys('F6', 'Right', 'ctrl+s')
        wait_until(lambda: saved_cursor() == 2, 'keyboard selection and adjustment')
        assert json.loads(project.read_bytes())['states'][2][0]['area']['x'] == 31
        keys('ctrl+z', 'ctrl+s')
        wait_until(lambda: saved_cursor() == 1, 'undo keyboard adjustment')
        print('Reopened region selected, nudged and restored by keyboard', flush=True)
    capture('reopened')
    keys('ctrl+shift+e')
    capture('prepare')
    keys('Return')
    choose('Export Redacted Copy',copy)
    review=find('Review verified copy')
    time.sleep(.45)
    capture('review')
    if keyboard:
        keys('shift+Tab','Return')
    else:
        click(review,220,730)
    wait_until(copy.exists, 'approved copy was not published')
    run(['qpdf','--check',copy],check=True)
    assert not run(['pdftotext',copy,'-'],capture_output=True,check=True).stdout.strip()
    assert original.read_bytes() == original_bytes
    if keyboard:
        stem = home / 'keyboard-extracted'
        run(['pdfimages','-f','1','-l','1',copy,stem],check=True)
        with Image.open(f'{stem}-000.ppm') as page:
            assert page.size == (1800,2250)
            # At 300 dpi, the numeric rectangle becomes [125,541,459,609).
            assert page.crop((125,541,459,609)).getextrema() == ((0,0),)*3
            assert page.getpixel((124,550)) == (255,255,255)
        print('Keyboard numeric coordinates, saved undo and redo, and extracted pixels passed',flush=True)
    print('reopened, undo, redo, review, approval and export passed',flush=True)
    # Open published bytes in Ubuntu's desktop viewer as well as independent renderers.
    from subprocess import Popen
    viewer=Popen(['papers',str(copy)],stdout=-3,stderr=-3)
    find('shared.pdf')
    time.sleep(.9)
    capture('recipient')
    keys('ctrl+q')
    viewer.wait(timeout=10)
    print("Papers opened and closed the exported PDF",flush=True)

finally:
    capture('last')
    print('Visible windows',x('search','--onlyvisible','--name','.', 'getwindowname','%@'),flush=True)
