//! One Greenline window per user: a launch with files (double-click, Open with,
//! Drive's "Open with Greenline") hands them to the window already running,
//! which opens each in a tab and comes to the front, and the launch exits.
//!
//! The first instance holds an exclusive lock on `instance.lock` for as long as
//! it runs (the OS drops it if the process dies, so a crash leaves nothing
//! stale) and listens: on Unix on a domain socket beside the lock, on Windows
//! on a localhost TCP port written with a random token to `instance.port` in
//! the data folder (per-user, so only this user can read the token). A later
//! launch that finds the lock held connects and sends its paths; the listener
//! answers `ok` once they're queued, so a launch that gets no answer (the
//! first instance is still starting, or is closing) keeps trying, and becomes
//! the listener itself if the lock comes free. Nothing is lost when two start
//! at once: one wins the lock, the other waits for it to listen.
//!
//! `--new-window` (or `GREENLINE_NEW_WINDOW=1`) skips all this for one launch.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const HELLO: &str = "greenline-open 1";
/// How long a launch keeps trying to reach a running window before opening its own.
const PATIENCE: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(3);
/// Generous, but bounded: a request is a handful of paths.
const MAX_REQUEST: u64 = 1 << 20;

/// What a launch should do.
pub enum Launch {
    /// The running window took the paths: exit.
    Sent,
    /// No window was running: this one listens for later launches.
    First(Server),
    /// Run on its own (asked to, or the running window couldn't be reached).
    Alone,
}

/// Where requests arrive. Keeping it keeps the lock.
pub struct Server {
    _lock: std::fs::File,
    listener: Listener,
    token: String,
}

enum Listener {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
    #[allow(dead_code)] // On Unix, only the tests use TCP.
    Tcp(std::net::TcpListener),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Transport {
    #[cfg(unix)]
    Unix,
    #[allow(dead_code)]
    Tcp,
}

/// The default for this platform: a domain socket on Unix, localhost TCP on Windows.
fn transport() -> Transport {
    #[cfg(unix)]
    return Transport::Unix;
    #[cfg(not(unix))]
    return Transport::Tcp;
}

/// The folder holding the lock and the socket (or port file).
fn dir() -> PathBuf {
    #[cfg(unix)]
    return match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        Some(d) => d.join("greenline"),
        None => crate::sidecar::dir().join("instance"),
    };
    #[cfg(not(unix))]
    crate::sidecar::dir()
}

/// Whether this launch was asked for a window of its own.
pub fn new_window_requested(args: &[std::ffi::OsString]) -> bool {
    args.iter().any(|a| a == "--new-window") || std::env::var_os("GREENLINE_NEW_WINDOW").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Absolute (canonical where the file exists), so the running window, with a
/// different working folder, finds it.
pub fn absolute(p: &Path) -> PathBuf {
    dunce::canonicalize(p).or_else(|_| std::path::absolute(p)).unwrap_or_else(|_| p.to_path_buf())
}

/// Hands `paths` (absolute) to the running window, or claims the listener role.
pub fn launch(paths: &[PathBuf], new_window: bool) -> Launch {
    let dir = dir();
    if new_window {
        // Still take the listener role if it's free, so later launches find this window.
        return match try_first(&dir, transport()) {
            Ok(Some(s)) => Launch::First(s),
            _ => Launch::Alone,
        };
    }
    launch_in(&dir, transport(), paths, PATIENCE)
}

fn launch_in(dir: &Path, t: Transport, paths: &[PathBuf], patience: Duration) -> Launch {
    let Some(request) = encode(paths) else { return Launch::Alone };
    let deadline = Instant::now() + patience;
    loop {
        match try_first(dir, t) {
            Ok(Some(s)) => return Launch::First(s),
            Ok(None) => {
                if send(dir, t, &request).is_ok() {
                    return Launch::Sent;
                }
            }
            // Can't make the folder or the lock: carry on without single-window.
            Err(_) => return Launch::Alone,
        }
        if Instant::now() >= deadline {
            return Launch::Alone;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Takes the lock and starts listening, or `None` if another instance holds it.
fn try_first(dir: &Path, t: Transport) -> std::io::Result<Option<Server>> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Our own folder under the runtime dir (or the data dir): this user only.
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    let (listener, token) = match t {
        #[cfg(unix)]
        Transport::Unix => {
            // Whatever is here is a crashed instance's: we hold the lock.
            let sock = dir.join("instance.sock");
            let _ = std::fs::remove_file(&sock);
            (Listener::Unix(std::os::unix::net::UnixListener::bind(&sock)?), String::new())
        }
        Transport::Tcp => {
            let port_file = dir.join("instance.port");
            // A crashed instance's port could be someone else's by now.
            let _ = std::fs::remove_file(&port_file);
            let l = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
            let token = token();
            let tmp = dir.join(format!("instance.port.{}", std::process::id()));
            std::fs::write(&tmp, format!("{} {token}", l.local_addr()?.port()))?;
            std::fs::rename(&tmp, &port_file)?;
            (Listener::Tcp(l), token)
        }
    };
    Ok(Some(Server { _lock: lock, listener, token }))
}

/// 128 random bits from the standard library's OS-seeded hasher keys.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut s = String::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        s += &format!("{:016x}", h.finish());
    }
    s
}

/// The request: hello line, one path per line, a blank line. `None` if a path
/// can't be written on a line (the launch then opens its own window).
fn encode(paths: &[PathBuf]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for p in paths {
        let b = path_bytes(p)?;
        if b.is_empty() || b.contains(&b'\n') || b.contains(&b'\r') {
            return None;
        }
        out.extend_from_slice(&b);
        out.push(b'\n');
    }
    out.push(b'\n');
    Some(out)
}

#[cfg(unix)]
fn path_bytes(p: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(p.as_os_str().as_bytes().to_vec())
}

#[cfg(not(unix))]
fn path_bytes(p: &Path) -> Option<Vec<u8>> {
    p.to_str().map(|s| s.as_bytes().to_vec())
}

#[cfg(unix)]
fn bytes_path(b: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(b)))
}

#[cfg(not(unix))]
fn bytes_path(b: Vec<u8>) -> Option<PathBuf> {
    String::from_utf8(b).ok().map(PathBuf::from)
}

fn send(dir: &Path, t: Transport, request: &[u8]) -> std::io::Result<()> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    match t {
        #[cfg(unix)]
        Transport::Unix => {
            let s = std::os::unix::net::UnixStream::connect(dir.join("instance.sock"))?;
            s.set_read_timeout(Some(IO_TIMEOUT))?;
            s.set_write_timeout(Some(IO_TIMEOUT))?;
            exchange(s, "", request)
        }
        Transport::Tcp => {
            let f = std::fs::read_to_string(dir.join("instance.port"))?;
            let (port, token) = f.trim().split_once(' ').ok_or_else(|| bad("port file"))?;
            let port: u16 = port.parse().map_err(|_| bad("port file"))?;
            let s = std::net::TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), IO_TIMEOUT)?;
            s.set_read_timeout(Some(IO_TIMEOUT))?;
            s.set_write_timeout(Some(IO_TIMEOUT))?;
            allow_foreground();
            exchange(s, token, request)
        }
    }
}

fn exchange(mut s: impl Read + Write, token: &str, request: &[u8]) -> std::io::Result<()> {
    s.write_all(format!("{HELLO} {token}\n").as_bytes())?;
    s.write_all(request)?;
    s.flush()?;
    let mut answer = String::new();
    BufReader::new(s.take(16)).read_line(&mut answer)?;
    if answer.trim_end() == "ok" {
        Ok(())
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "no answer"))
    }
}

/// Lets the running window take the foreground: Windows only lets the process
/// the user just started (this one) bring a window to the front.
#[cfg(windows)]
fn allow_foreground() {
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }
    const ASFW_ANY: u32 = u32::MAX;
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(not(windows))]
fn allow_foreground() {}

/// Set when the window is closing, so a launch arriving now isn't swallowed:
/// it gets no answer and starts its own window once this process exits.
static CLOSING: AtomicBool = AtomicBool::new(false);

/// The window is closing: no more launches are taken, and files handed over
/// that it hasn't opened yet go to a launch of their own (which opens its
/// window once this one has gone).
pub fn closing() {
    let left: Vec<PathBuf> = {
        let mut q = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        CLOSING.store(true, Ordering::SeqCst);
        q.drain(..).flatten().collect()
    };
    if !left.is_empty() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).args(&left).spawn();
        }
    }
}

/// Reads one request; `None` if it isn't one (wrong token, cut short, too long).
fn read_request(s: impl Read, token: &str) -> Option<Vec<PathBuf>> {
    let mut r = BufReader::new(s.take(MAX_REQUEST));
    let mut line = Vec::new();
    r.read_until(b'\n', &mut line).ok()?;
    let hello = std::str::from_utf8(&line).ok()?.trim_end_matches('\n');
    let (h, t) = hello.rsplit_once(' ')?;
    if h != HELLO || t != token {
        return None;
    }
    let mut paths = Vec::new();
    loop {
        line.clear();
        r.read_until(b'\n', &mut line).ok()?;
        if line.pop() != Some(b'\n') {
            return None; // Cut short.
        }
        if line.is_empty() {
            return Some(paths);
        }
        paths.push(bytes_path(std::mem::take(&mut line))?);
    }
}

impl Server {
    /// Listens on a thread; `deliver` gets each request's paths (empty: just
    /// come to the front).
    /// `deliver` answers false if it can't take them (closing): the launch gets no answer.
    pub fn serve(self, deliver: impl Fn(Vec<PathBuf>) -> bool + Send + 'static) {
        std::thread::Builder::new()
            .name("instance".into())
            .spawn(move || {
                let Server { _lock, listener, token } = self;
                let handle = |s: &mut dyn ReadWrite| {
                    let Some(paths) = read_request(&mut *s, &token) else { return };
                    if CLOSING.load(Ordering::SeqCst) || !deliver(paths) {
                        return;
                    }
                    let _ = s.write_all(b"ok\n");
                };
                match &listener {
                    #[cfg(unix)]
                    Listener::Unix(l) => {
                        for mut s in l.incoming().flatten() {
                            let _ = s.set_read_timeout(Some(IO_TIMEOUT));
                            let _ = s.set_write_timeout(Some(IO_TIMEOUT));
                            handle(&mut s);
                        }
                    }
                    Listener::Tcp(l) => {
                        for mut s in l.incoming().flatten() {
                            let _ = s.set_read_timeout(Some(IO_TIMEOUT));
                            let _ = s.set_write_timeout(Some(IO_TIMEOUT));
                            handle(&mut s);
                        }
                    }
                }
            })
            .expect("spawn instance listener");
    }

    /// Listens, queueing requests for the window (see `received`).
    pub fn serve_window(self, ctx: egui::Context) {
        self.serve(move |paths| {
            eprintln!("greenline: another launch handed over {} file(s)", paths.len());
            let taken = hand_to_window(paths);
            ctx.request_repaint();
            taken
        });
    }
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

static INBOX: Mutex<Vec<Vec<PathBuf>>> = Mutex::new(Vec::new());

/// Queues paths for the window to open as if another launch had sent them;
/// false if the window is closing (checked under the same lock `closing` takes,
/// so nothing queued is left behind).
pub fn hand_to_window(paths: Vec<PathBuf>) -> bool {
    let mut q = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    if CLOSING.load(Ordering::SeqCst) {
        return false;
    }
    q.push(paths);
    true
}

/// Paths handed over by other launches since the last call, or `None` if
/// none came. `Some` with no paths still means "come to the front".
pub fn received() -> Option<Vec<PathBuf>> {
    let mut q = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    if q.is_empty() {
        return None;
    }
    Some(q.drain(..).flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("greenline-instance-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn transports() -> Vec<Transport> {
        #[cfg(unix)]
        return vec![Transport::Unix, Transport::Tcp];
        #[cfg(not(unix))]
        return vec![Transport::Tcp];
    }

    #[test]
    fn request_round_trips() {
        let paths = vec![PathBuf::from("/a/b c.pdf"), PathBuf::from("/d/é.pdf")];
        let mut msg = format!("{HELLO} tok\n").into_bytes();
        msg.extend(encode(&paths).unwrap());
        assert_eq!(read_request(&msg[..], "tok"), Some(paths));
        assert_eq!(read_request(&msg[..], "other"), None, "wrong token");
        assert_eq!(read_request(&msg[..msg.len() - 1], "tok"), None, "cut short");
        let mut empty = format!("{HELLO} \n").into_bytes();
        empty.extend(encode(&[]).unwrap());
        assert_eq!(read_request(&empty[..], ""), Some(vec![]));
        assert!(encode(&[PathBuf::from("/a\nb.pdf")]).is_none());
    }

    #[test]
    fn second_launch_hands_over_and_first_takes_over_when_free() {
        for t in transports() {
            let dir = scratch(&format!("{t:?}"));
            let Launch::First(server) = launch_in(&dir, t, &[], Duration::ZERO) else { panic!("{t:?}: first launch should listen") };
            let (tx, rx) = mpsc::channel();
            server.serve(move |p| tx.send(p).is_ok());
            let want = vec![PathBuf::from("/x/one.pdf"), PathBuf::from("/x/two.pdf")];
            assert!(matches!(launch_in(&dir, t, &want, Duration::from_secs(2)), Launch::Sent), "{t:?}");
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), want);
            assert!(matches!(launch_in(&dir, t, &[], Duration::from_secs(2)), Launch::Sent), "{t:?}");
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), Vec::<PathBuf>::new());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn stale_socket_from_a_crash_is_replaced() {
        for t in transports() {
            let dir = scratch(&format!("stale-{t:?}"));
            std::fs::create_dir_all(&dir).unwrap();
            // A crashed instance leaves its socket / port file, but no lock is held.
            #[cfg(unix)]
            drop(std::os::unix::net::UnixListener::bind(dir.join("instance.sock")).unwrap());
            std::fs::write(dir.join("instance.port"), "1 dead").unwrap();
            let Launch::First(server) = launch_in(&dir, t, &[PathBuf::from("/x.pdf")], Duration::ZERO) else { panic!("{t:?}") };
            let (tx, rx) = mpsc::channel();
            server.serve(move |p| tx.send(p).is_ok());
            assert!(matches!(launch_in(&dir, t, &[PathBuf::from("/y.pdf")], Duration::from_secs(2)), Launch::Sent));
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), vec![PathBuf::from("/y.pdf")]);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn lock_held_but_not_listening_yet_waits_then_gives_up() {
        for t in transports() {
            let dir = scratch(&format!("starting-{t:?}"));
            std::fs::create_dir_all(&dir).unwrap();
            let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("instance.lock")).unwrap();
            lock.lock().unwrap();
            // Nothing listens: the launch tries for its patience, then runs alone.
            let start = Instant::now();
            assert!(matches!(launch_in(&dir, t, &[], Duration::from_millis(300)), Launch::Alone));
            assert!(start.elapsed() >= Duration::from_millis(300));
            // The holder goes away mid-wait: the launch becomes the listener.
            let h = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(lock);
            });
            assert!(matches!(launch_in(&dir, t, &[], Duration::from_secs(3)), Launch::First(_)));
            h.join().unwrap();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn simultaneous_launches_lose_nothing() {
        let dir = scratch("race");
        let t = transport();
        let (tx, rx) = mpsc::channel();
        let handles: Vec<_> = (0..6)
            .map(|i| {
                let (dir, tx) = (dir.clone(), tx.clone());
                std::thread::spawn(move || {
                    let mine = PathBuf::from(format!("/r/{i}.pdf"));
                    match launch_in(&dir, t, std::slice::from_ref(&mine), Duration::from_secs(3)) {
                        Launch::First(s) => {
                            tx.send(vec![mine]).unwrap();
                            s.serve(move |p| tx.send(p).is_ok());
                            true
                        }
                        Launch::Sent => false,
                        Launch::Alone => panic!("launch {i} ran alone"),
                    }
                })
            })
            .collect();
        let firsts = handles.into_iter().map(|h| h.join().unwrap()).filter(|f| *f).count();
        assert_eq!(firsts, 1);
        let mut got: Vec<PathBuf> = (0..6).flat_map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        got.sort();
        assert_eq!(got, (0..6).map(|i| PathBuf::from(format!("/r/{i}.pdf"))).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
