import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const busName = 'app.spotilyrics.Backdrop';
const xml = `<node>
  <interface name="app.spotilyrics.Backdrop">
    <method name="SetRadius">
      <arg type="u" direction="in" name="radius"/>
      <arg type="b" direction="out" name="found"/>
    </method>
  </interface>
</node>`;

function isOverlay(actor) {
    const win = actor?.get_meta_window?.();
    return win?.get_wm_class() === 'spotilyrics-overlay' &&
        win.get_title() === 'SpotiLyrics · 桌面歌词';
}

export default class SpotiLyrics extends Extension {
    enable() {
        this._windows = new Map();
        this._cancellable = new Gio.Cancellable();
        this._map = global.window_manager.connect('map', (_wm, actor) => {
            if (isOverlay(actor))
                this._attach(actor);
        });
        for (const actor of global.get_window_actors().filter(isOverlay))
            this._attach(actor);
        this._object = Gio.DBusExportedObject.wrapJSObject(xml, this);
        this._object.export(Gio.DBus.session, '/app/spotilyrics/Backdrop');
        this._owner = Gio.bus_own_name_on_connection(Gio.DBus.session, busName,
            Gio.BusNameOwnerFlags.NONE, null, null);
    }

    _attach(actor) {
        const old = this._windows.get(actor);
        if (old)
            return old;
        // A D-Bus call can arrive between xdg_toplevel creation and map.
        // make_above() requires a window that Mutter has put on its stack.
        if (!actor.mapped || actor.width < 1 || actor.height < 1)
            return null;
        const win = actor.get_meta_window();
        const raised = !win.is_above();
        if (raised)
            win.make_above();
        const entry = {raised, layer: null, effect: null, destroy: 0};
        entry.destroy = actor.connect('destroy', () => this._windows.delete(actor));
        this._windows.set(actor, entry);
        return entry;
    }

    _radius(actor, radius) {
        const entry = this._attach(actor);
        if (!entry)
            return false;
        if (!radius) {
            entry.layer?.destroy();
            entry.layer = null;
            entry.effect = null;
            return true;
        }
        if (!actor.mapped || actor.width < 1 || actor.height < 1)
            return false;
        const scale = St.ThemeContext.get_for_stage(global.stage).scale_factor;
        const pixels = Math.max(1, Math.round(radius * scale));
        if (!entry.layer) {
            // Behind the surface, inside the actor. Clutter handles the window's
            // movement, scale, overview animation and clipping without polling.
            entry.layer = new St.Widget({reactive: false, can_focus: false,
                width: actor.width, height: actor.height,
                clip_to_allocation: true, name: 'spotilyrics-backdrop'});
            entry.layer.add_constraint(new Clutter.BindConstraint({
                source: actor, coordinate: Clutter.BindCoordinate.SIZE,
            }));
            entry.effect = new Shell.BlurEffect({
                mode: Shell.BlurMode.BACKGROUND, brightness: 1.0, radius: pixels,
                enabled: false,
            });
            // A just-mapped Wayland surface can have no allocation until
            // the next frame. Blur requires a non-empty render target.
            const effect = entry.effect;
            entry.layer.connect('notify::allocation', layer => {
                const box = layer.get_allocation_box();
                effect.enabled = box.get_width() >= 1 && box.get_height() >= 1;
            });
            entry.layer.add_effect_with_name('spotilyrics-blur', entry.effect);
            actor.insert_child_at_index(entry.layer, 0);
        }
        entry.effect.radius = pixels;
        return true;
    }

    // Only the owning process can adjust its own overlay. Don't trust a PID
    // in the message. Get the unique sender's credentials from the session bus.
    SetRadiusAsync([radius], invocation) {
        const token = this._cancellable;
        Gio.DBus.session.call('org.freedesktop.DBus', '/org/freedesktop/DBus',
            'org.freedesktop.DBus', 'GetConnectionUnixProcessID',
            new GLib.Variant('(s)', [invocation.get_sender()]), new GLib.VariantType('(u)'),
            Gio.DBusCallFlags.NONE, 1000, token, (bus, result) => {
                let found = false;
                try {
                    const [pid] = bus.call_finish(result).deepUnpack();
                    if (!token.is_cancelled()) {
                        for (const actor of global.get_window_actors().filter(isOverlay)) {
                            if (actor.get_meta_window().get_pid() === pid) {
                                found = this._radius(actor, Math.min(radius, 40)) || found;
                            }
                        }
                    }
                } catch (error) {
                    if (!token.is_cancelled() && !error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                        console.warn('SpotiLyrics backdrop request failed', error.message);
                }
                invocation.return_value(new GLib.Variant('(b)', [found]));
            });
    }

    disable() {
        this._cancellable.cancel();
        Gio.bus_unown_name(this._owner);
        this._object.unexport();
        global.window_manager.disconnect(this._map);
        for (const [actor, entry] of this._windows) {
            actor.disconnect(entry.destroy);
            entry.layer?.destroy();
            if (entry.raised)
                actor.get_meta_window()?.unmake_above();
        }
        this._windows.clear();
        this._object = null;
    }
}
