"""Configure only the virtual monitor in tools/wayland.sh."""
import os
from gi.repository import Gio, GLib
assert os.environ['WAYLAND_DISPLAY']=='opaca-test'
bus=Gio.bus_get_sync(Gio.BusType.SESSION)
name='org.gnome.Mutter.DisplayConfig'
def call(method, args=None):
    return bus.call_sync(name, '/org/gnome/Mutter/DisplayConfig', name, method,
        args, None, Gio.DBusCallFlags.NONE, 5000, None).unpack()
serial, monitors, logical, properties=call('GetCurrentState')
assert len(monitors)==len(logical)==1
(connector,*_), modes, _ = monitors[0]
mode=next(m for m in modes if m[-1].get('is-current'))
print(connector, mode[:6],logical[0][:5],flush=True)
assert 1.25 in mode[5]
call('ApplyMonitorsConfig',GLib.Variant('(uua(iiduba(ssa{sv}))a{sv})',
    (serial,1,[(0,0,1.25,0,True,[(connector,mode[0],{})])],{})))
assert call('GetCurrentState')[2][0][2]==1.25
print('GNOME Wayland virtual monitor at 125%',flush=True)
