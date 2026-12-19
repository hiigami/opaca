from PIL import ImageGrab
from subprocess import Popen
import time
with Popen(['target/debug/opaca-redact']) as app:
    try:
        for _ in range(100):
            time.sleep(.25)
            if app.poll() is not None or ImageGrab.grab().getpixel((80,85))!=(0,0,0):break
        time.sleep(2)
        assert app.poll() is None
        ImageGrab.grab(xdisplay=None).crop((0,0,1160,810)).save('evidence/early.png')
    finally:
        app.terminate()
