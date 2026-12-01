//! Windows single-instance lock: a second acquire on the same data folder is refused while the
//! first is held, and the lock never outlives its holder.
#![cfg(windows)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use zalo_rust::single_instance::{
    acquire, notify_running, show_window, take_show_request, Acquired, LOCK_FILE,
};

/// Fresh empty folder under the system temp dir, unique per test.
fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ctdz-si-it-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn second_acquire_is_refused_when_first_is_held() {
    let dir = temp_dir("held");
    let first = acquire(&dir).unwrap();
    assert!(matches!(first, Acquired::Primary(_)));
    // The first guard keeps the lock file open without sharing, so a second open conflicts.
    assert!(matches!(acquire(&dir).unwrap(), Acquired::AlreadyRunning));
    drop(first);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn acquire_succeeds_when_previous_holder_released() {
    let dir = temp_dir("released");
    let first = acquire(&dir).unwrap();
    drop(first); // Dropping the guard closes the file, as a dead process would.
    assert!(matches!(acquire(&dir).unwrap(), Acquired::Primary(_)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn show_request_reaches_running_instance() {
    let dir = temp_dir("show");
    let Acquired::Primary(mut guard) = acquire(&dir).unwrap() else {
        panic!("first acquire must be primary");
    };
    let (tx, rx) = mpsc::channel();
    guard.spawn_show_listener(move || {
        let _ = tx.send(());
    });
    notify_running(&dir).unwrap();
    rx.recv_timeout(Duration::from_secs(5))
        .expect("running instance must receive the show request");
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn notify_fails_when_no_instance_is_running() {
    let dir = temp_dir("silent");
    assert!(notify_running(&dir).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn acquire_succeeds_when_lock_file_is_stale() {
    let dir = temp_dir("stale");
    // Leftover lock file from a crashed instance: it exists, but nobody holds it open.
    std::fs::write(dir.join(LOCK_FILE), b"").unwrap();
    assert!(matches!(acquire(&dir).unwrap(), Acquired::Primary(_)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn show_window_records_consumable_tray_wake_request_once() {
    let _ = take_show_request();
    assert!(!take_show_request());
    let ctx = eframe::egui::Context::default();
    show_window(&ctx);
    assert!(take_show_request());
    assert!(!take_show_request());
}

/// Open the lock file the way an antivirus scan or installer might: exclusively, without
/// publishing a show event.
fn hold_lock_file(dir: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join(LOCK_FILE))
        .unwrap()
}

fn lock_file_is_held(dir: &std::path::Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join(LOCK_FILE))
        .is_err()
}

#[test]
fn a_briefly_held_lock_file_is_waited_for() {
    let dir = temp_dir("brief");
    let holder = hold_lock_file(&dir);
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        drop(holder);
    });
    let Acquired::Primary(guard) = acquire(&dir).unwrap() else {
        panic!("a launch must not defer to a lock holder without a show event");
    };
    release.join().unwrap();
    assert!(
        lock_file_is_held(&dir),
        "the launch must take the lock once the scan lets go"
    );
    assert!(matches!(acquire(&dir).unwrap(), Acquired::AlreadyRunning));
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_instance_started_without_the_lock_is_still_found() {
    let dir = temp_dir("lockless");
    let holder = hold_lock_file(&dir);
    let started = std::time::Instant::now();
    let Acquired::Primary(mut guard) = acquire(&dir).unwrap() else {
        panic!("a lock held by a non-GUI process must fail open");
    };
    assert!(started.elapsed() >= zalo_rust::single_instance::LOCK_WAIT);
    let (tx, rx) = mpsc::channel();
    guard.spawn_show_listener(move || {
        let _ = tx.send(());
    });
    // The holder lets go: the lock file is free, yet the GUI above is still running.
    drop(holder);
    assert!(
        matches!(acquire(&dir).unwrap(), Acquired::AlreadyRunning),
        "a second GUI must not start on the same data folder"
    );
    notify_running(&dir).unwrap();
    rx.recv_timeout(Duration::from_secs(5))
        .expect("the lockless instance must still receive show requests");
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}
