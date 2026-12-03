//! A second `greenline <file>` hands the file to the window already running
//! and exits, without opening a window of its own. This process stands in for
//! the running window (no display needed); the launch is the real binary, run
//! from another folder with a relative path.

use greenline::instance;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn second_launch_hands_its_file_to_the_running_window() {
    let dir = std::env::temp_dir().join(format!("greenline-single-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/sheet.pdf"), b"%PDF-1.4\n").unwrap();
    // Before anything reads them (this file holds one test, so no other thread does).
    std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
    std::env::set_var("XDG_DATA_HOME", dir.join("data"));
    std::env::set_var("APPDATA", dir.join("data"));
    std::fs::create_dir_all(dir.join("run")).unwrap();

    let instance::Launch::First(server) = instance::launch(&[], false) else { panic!("should be the first instance") };
    let (tx, rx) = std::sync::mpsc::channel();
    server.serve(move |p| tx.send(p).unwrap());

    let mut child = Command::new(env!("CARGO_BIN_EXE_greenline"))
        .arg(PathBuf::from("docs").join("sheet.pdf"))
        .current_dir(&dir)
        .env("XDG_RUNTIME_DIR", dir.join("run"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("APPDATA", dir.join("data"))
        .env_remove("GREENLINE_NEW_WINDOW")
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            panic!("the second launch didn't exit: it opened its own window");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(got, vec![dunce::canonicalize(dir.join("docs/sheet.pdf")).unwrap()]);
    let _ = std::fs::remove_dir_all(&dir);
}
