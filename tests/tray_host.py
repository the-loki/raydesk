"""A stand-in for the tray of a desktop, which shows the icons that programs register."""
from contextlib import contextmanager
import threading

from gi.repository import Gio, GLib

WATCHER = "org.kde.StatusNotifierWatcher"
ITEM = "org.kde.StatusNotifierItem"
MENU = "com.canonical.dbusmenu"
INTERFACE = f"""<node><interface name="{WATCHER}">
<method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
<property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
</interface></node>"""


class TrayHost:
    def __init__(self, bus):
        self.bus = bus
        self.items = []

    def _called(self, _bus, sender, _path, _interface, _method, _args, invocation):
        self.items.append(sender)
        invocation.return_value(None)

    def _call(self, path, interface, method, args, reply=None):
        return self.bus.call_sync(
            self.items[-1], path, interface, method, args,
            GLib.VariantType(reply) if reply else None, Gio.DBusCallFlags.NONE, 3000, None,
        ).unpack()

    def property(self, name):
        """A property of the icon that was registered last."""
        return self._call("/StatusNotifierItem", "org.freedesktop.DBus.Properties", "Get",
                          GLib.Variant("(ss)", (ITEM, name)), "(v)")[0]

    def save_icon(self, path):
        from PIL import Image

        width, height, argb = self.property("IconPixmap")[0]
        Image.frombytes("RGBA", (width, height), bytes(argb[i + j] for i in range(0, len(argb), 4) for j in (1, 2, 3, 0))).save(path)

    def activate(self):
        self._call("/StatusNotifierItem", ITEM, "Activate", GLib.Variant("(ii)", (0, 0)))

    def menu(self):
        """The entries of the menu by their label, separators left out."""
        layout = self._call(self.property("Menu"), MENU, "GetLayout",
                            GLib.Variant("(iias)", (0, -1, [])), "(u(ia{sv}av))")
        entries = [(number, shown) for number, shown, _ in layout[1][2]]
        return {shown["label"]: {"id": number, **shown} for number, shown in entries if "label" in shown}

    def choose(self, label):
        entry = self.menu()[label]
        assert entry.get("enabled", True), f"{label} is not available"
        # A desktop does not wait for an answer, which a program that quits may not send any more.
        self.bus.call(
            self.items[-1], self.property("Menu"), MENU, "Event",
            GLib.Variant("(isvu)", (entry["id"], "clicked", GLib.Variant("i", 0), 0)),
            None, Gio.DBusCallFlags.NONE, 3000, None, None,
        )


@contextmanager
def tray_host():
    context = GLib.MainContext()
    loop = GLib.MainLoop(context)
    ready = threading.Event()
    host = None

    def serve():
        nonlocal host
        context.push_thread_default()
        address = Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION, None)
        bus = Gio.DBusConnection.new_for_address_sync(
            address,
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
            None, None,
        )
        host = TrayHost(bus)
        bus.register_object("/StatusNotifierWatcher", Gio.DBusNodeInfo.new_for_xml(INTERFACE).interfaces[0],
                            host._called, lambda *_: GLib.Variant("b", True), None)
        Gio.bus_own_name_on_connection(bus, WATCHER, Gio.BusNameOwnerFlags.NONE, lambda *_: ready.set(), None)
        loop.run()
        bus.close_sync(None)

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    assert ready.wait(5), "No session bus for the tray"
    try:
        yield host
    finally:
        loop.quit()
        thread.join(5)
