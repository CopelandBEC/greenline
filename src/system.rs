//! The desktop's light or dark setting, for "Follow the system" (`App::raw_input_hook`
//! gives it to egui). winit can't tell on Linux, and on Windows it asks an undocumented
//! call that can answer with the old setting after a change, so it's read here from where
//! the desktop keeps it, on a thread that waits there for changes: the settings portal
//! over D-Bus on Linux, the registry on Windows. Elsewhere winit's answer stands.

use egui::Theme;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy)]
struct Seen {
    theme: Option<Theme>,
    /// The first answer has come, or none will.
    asked: bool,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { theme: None, asked: false });
static ANSWERED: Condvar = Condvar::new();
static WINDOW: OnceLock<egui::Context> = OnceLock::new();

/// Starts watching, ahead of the window so the answer is there when it opens.
pub fn watch() {
    let watching = std::thread::Builder::new().name("system-theme".into()).spawn(|| {
        desktop::watch(&mut tell);
        // Nothing to ask, or no longer.
        tell(None);
    });
    if watching.is_err() {
        tell(None);
    }
}

/// Repaints this window when the setting changes. Waits a moment for the first answer
/// when `follow`, so a dark desktop's window doesn't open light.
pub fn attach(ctx: &egui::Context, follow: bool) {
    let _ = WINDOW.set(ctx.clone());
    if follow {
        let seen = SEEN.lock().unwrap();
        drop(ANSWERED.wait_timeout_while(seen, Duration::from_millis(150), |s| !s.asked));
    }
}

/// The desktop's setting, if it could be read.
pub fn theme() -> Option<Theme> {
    SEEN.lock().unwrap().theme
}

/// None when the desktop was asked and didn't say: what was last heard stands.
fn tell(theme: Option<Theme>) {
    let mut seen = SEEN.lock().unwrap();
    let changed = theme.is_some() && theme != seen.theme;
    *seen = Seen { theme: theme.or(seen.theme), asked: true };
    drop(seen);
    ANSWERED.notify_all();
    if let (true, Some(ctx)) = (changed, WINDOW.get()) {
        ctx.request_repaint();
    }
}

/// The settings portal, which GNOME, KDE and the wlroots desktops' portals answer.
/// libdbus is opened as it runs (as the file dialogs do), so nothing is needed to build.
#[cfg(target_os = "linux")]
mod desktop {
    use egui::Theme;
    use libloading::os::unix::{Library, Symbol};
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
    use std::ptr::{null, null_mut};

    const PORTAL: &CStr = c"org.freedesktop.portal.Desktop";
    const PATH: &CStr = c"/org/freedesktop/portal/desktop";
    const SETTINGS: &CStr = c"org.freedesktop.portal.Settings";
    const CHANGED: &CStr = c"SettingChanged";
    const APPEARANCE: &CStr = c"org.freedesktop.appearance";
    const SCHEME: &CStr = c"color-scheme";
    const MATCH: &CStr = c"type='signal',sender='org.freedesktop.portal.Desktop',path='/org/freedesktop/portal/desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged',arg0='org.freedesktop.appearance'";
    /// The portal may have to be started first.
    const REPLY_MS: c_int = 10_000;

    const STRING: c_int = b's' as c_int;
    const UINT32: c_int = b'u' as c_int;
    const VARIANT: c_int = b'v' as c_int;

    /// A `DBusMessageIter`, which libdbus fills in: room for more than its 72 bytes.
    #[repr(C)]
    struct Iter([u64; 16]);

    impl Iter {
        fn new() -> Self {
            Iter([0; 16])
        }
    }

    macro_rules! dbus {
        ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
            #[allow(non_snake_case)]
            struct Dbus {
                $($name: Symbol<unsafe extern "C" fn($($arg),*) $(-> $ret)?>,)*
                _lib: Library,
            }
            impl Dbus {
                fn open() -> Option<Self> {
                    // SAFETY: libdbus is an ordinary C library, and these are its documented signatures.
                    unsafe {
                        let lib = Library::new("libdbus-1.so.3").ok()?;
                        Some(Dbus { $($name: lib.get(concat!(stringify!($name), "\0").as_bytes()).ok()?,)* _lib: lib })
                    }
                }
            }
        };
    }

    // Connections, messages and errors are only handed back to libdbus; an error may be null.
    dbus! {
        dbus_bus_get_private: fn(c_int, *mut c_void) -> *mut c_void;
        dbus_bus_add_match: fn(*mut c_void, *const c_char, *mut c_void);
        dbus_connection_set_exit_on_disconnect: fn(*mut c_void, c_uint);
        dbus_connection_send_with_reply_and_block: fn(*mut c_void, *mut c_void, c_int, *mut c_void) -> *mut c_void;
        dbus_connection_read_write: fn(*mut c_void, c_int) -> c_uint;
        dbus_connection_pop_message: fn(*mut c_void) -> *mut c_void;
        dbus_connection_close: fn(*mut c_void);
        dbus_connection_unref: fn(*mut c_void);
        dbus_message_new_method_call: fn(*const c_char, *const c_char, *const c_char, *const c_char) -> *mut c_void;
        dbus_message_is_signal: fn(*mut c_void, *const c_char, *const c_char) -> c_uint;
        dbus_message_unref: fn(*mut c_void);
        dbus_message_iter_init: fn(*mut c_void, *mut Iter) -> c_uint;
        dbus_message_iter_init_append: fn(*mut c_void, *mut Iter);
        dbus_message_iter_append_basic: fn(*mut Iter, c_int, *const c_void) -> c_uint;
        dbus_message_iter_get_arg_type: fn(*mut Iter) -> c_int;
        dbus_message_iter_get_basic: fn(*mut Iter, *mut c_void);
        dbus_message_iter_recurse: fn(*mut Iter, *mut Iter);
        dbus_message_iter_next: fn(*mut Iter) -> c_uint;
    }

    impl Dbus {
        /// The string at `it`, which is stepped past it, is `want`.
        unsafe fn is_string(&self, it: &mut Iter, want: &CStr) -> bool {
            if (self.dbus_message_iter_get_arg_type)(it) != STRING {
                return false;
            }
            let mut s: *const c_char = null();
            (self.dbus_message_iter_get_basic)(it, (&raw mut s).cast());
            let same = !s.is_null() && CStr::from_ptr(s) == want;
            (self.dbus_message_iter_next)(it);
            same
        }

        /// The color scheme at `it`, in however many variants (`Read` answers in two).
        unsafe fn scheme(&self, mut it: Iter) -> Option<Theme> {
            while (self.dbus_message_iter_get_arg_type)(&mut it) == VARIANT {
                let mut inner = Iter::new();
                (self.dbus_message_iter_recurse)(&mut it, &mut inner);
                it = inner;
            }
            if (self.dbus_message_iter_get_arg_type)(&mut it) != UINT32 {
                return None;
            }
            let mut v = 0u32;
            (self.dbus_message_iter_get_basic)(&mut it, (&raw mut v).cast());
            Some(super::from_portal(v))
        }

        unsafe fn read(&self, bus: *mut c_void) -> Option<Theme> {
            let ask = (self.dbus_message_new_method_call)(PORTAL.as_ptr(), PATH.as_ptr(), SETTINGS.as_ptr(), c"Read".as_ptr());
            if ask.is_null() {
                return None;
            }
            let mut args = Iter::new();
            (self.dbus_message_iter_init_append)(ask, &mut args);
            for s in [APPEARANCE, SCHEME] {
                let s = s.as_ptr();
                (self.dbus_message_iter_append_basic)(&mut args, STRING, (&raw const s).cast());
            }
            let reply = (self.dbus_connection_send_with_reply_and_block)(bus, ask, REPLY_MS, null_mut());
            (self.dbus_message_unref)(ask);
            if reply.is_null() {
                return None;
            }
            let mut it = Iter::new();
            let theme = if (self.dbus_message_iter_init)(reply, &mut it) != 0 { self.scheme(it) } else { None };
            (self.dbus_message_unref)(reply);
            theme
        }

        unsafe fn changed(&self, message: *mut c_void) -> Option<Theme> {
            let mut it = Iter::new();
            let ours = (self.dbus_message_is_signal)(message, SETTINGS.as_ptr(), CHANGED.as_ptr()) != 0
                && (self.dbus_message_iter_init)(message, &mut it) != 0
                && self.is_string(&mut it, APPEARANCE)
                && self.is_string(&mut it, SCHEME);
            if ours {
                self.scheme(it)
            } else {
                None
            }
        }
    }

    pub fn watch(tell: &mut dyn FnMut(Option<Theme>)) {
        let Some(d) = Dbus::open() else { return };
        // SAFETY: the connection is this thread's own; each message is let go once read.
        unsafe {
            const SESSION: c_int = 0;
            let bus = (d.dbus_bus_get_private)(SESSION, null_mut());
            if bus.is_null() {
                return;
            }
            // It would otherwise end the app when the session bus goes away.
            (d.dbus_connection_set_exit_on_disconnect)(bus, 0);
            // Listening before asking, so no change falls in between.
            (d.dbus_bus_add_match)(bus, MATCH.as_ptr(), null_mut());
            tell(d.read(bus));
            loop {
                loop {
                    let message = (d.dbus_connection_pop_message)(bus);
                    if message.is_null() {
                        break;
                    }
                    if let Some(t) = d.changed(message) {
                        tell(Some(t));
                    }
                    (d.dbus_message_unref)(message);
                }
                if (d.dbus_connection_read_write)(bus, -1) == 0 {
                    break;
                }
            }
            (d.dbus_connection_close)(bus);
            (d.dbus_connection_unref)(bus);
        }
    }
}

/// The portal's `color-scheme`: 1 prefers dark, 2 light, and 0 (no preference) is what
/// GNOME says when set to light.
#[cfg(any(target_os = "linux", test))]
fn from_portal(scheme: u32) -> Theme {
    if scheme == 1 {
        Theme::Dark
    } else {
        Theme::Light
    }
}

/// Settings ▸ Personalization ▸ Colors ▸ "Choose your default app mode".
#[cfg(windows)]
mod desktop {
    use egui::Theme;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

    pub fn watch(tell: &mut dyn FnMut(Option<Theme>)) {
        watch_key(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", &mut |t| {
            tell(t);
            true
        });
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn read(key: HKEY) -> Option<Theme> {
        let (mut kind, mut light, mut size) = (0, 0u32, 4u32);
        // SAFETY: `size` says how much room `light` has.
        let r = unsafe { RegQueryValueExW(key, wide("AppsUseLightTheme").as_ptr(), null(), &mut kind, (&raw mut light).cast(), &mut size) };
        (r == ERROR_SUCCESS && kind == REG_DWORD).then_some(if light == 0 { Theme::Dark } else { Theme::Light })
    }

    /// Tells the theme (none if it isn't set) now and after each change under `path`, until told to stop.
    pub fn watch_key(path: &str, tell: &mut dyn FnMut(Option<Theme>) -> bool) {
        // SAFETY: the key and event are this function's own, closed as it ends.
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, KEY_NOTIFY | KEY_QUERY_VALUE, &mut key) != ERROR_SUCCESS {
                return;
            }
            let event = CreateEventW(null(), 0, 0, null());
            if !event.is_null() {
                loop {
                    // Listening before reading, so no change falls in between.
                    let listening = RegNotifyChangeKeyValue(key, 0, REG_NOTIFY_CHANGE_LAST_SET, event, 1) == ERROR_SUCCESS;
                    let more = tell(read(key));
                    if !listening || !more || WaitForSingleObject(event, INFINITE) != WAIT_OBJECT_0 {
                        break;
                    }
                }
                CloseHandle(event);
            }
            RegCloseKey(key);
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod desktop {
    pub fn watch(_tell: &mut dyn FnMut(Option<egui::Theme>)) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portals_answer_is_read() {
        assert_eq!([0, 1, 2, 7].map(from_portal), [Theme::Light, Theme::Dark, Theme::Light, Theme::Light]);
    }

    /// A key of its own stands in for the real setting.
    #[cfg(windows)]
    #[test]
    fn a_change_in_the_registry_is_told() {
        let path = format!(r"Software\GreenlineTest-{}", std::process::id());
        let reg = |args: &[&str]| assert!(std::process::Command::new("reg").args(args).output().unwrap().status.success());
        let key = format!(r"HKCU\{path}");
        let set = |light: &str| reg(&["add", &key, "/v", "AppsUseLightTheme", "/t", "REG_DWORD", "/d", light, "/f"]);
        set("1");
        let (tx, rx) = std::sync::mpsc::channel();
        let watching = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut told = 0;
                desktop::watch_key(&path, &mut |t| {
                    told += 1;
                    tx.send(t).unwrap();
                    told < 3
                })
            }
        });
        let next = || rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(next(), Some(Theme::Light));
        set("0");
        assert_eq!(next(), Some(Theme::Dark));
        set("1");
        assert_eq!(next(), Some(Theme::Light));
        watching.join().unwrap();
        reg(&["delete", &key, "/f"]);
    }
}
