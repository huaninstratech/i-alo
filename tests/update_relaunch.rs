//! The process the in-place updater starts must take over from the build that is closing,
//! not defer to it like a second launch (found on 2026-12-02: 0.1.10 updated itself to
//! 0.1.11 and the app did not come back).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use zalo_rust::single_instance::{
    acquire, acquire_after_exit, take_relaunch_flag, Acquired, RELAUNCH_ENV,
};

/// Fresh empty folder under the system temp dir; short enough for a Unix socket path.
fn temp_dir(tag: &str) -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ialo-up-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn is_primary(acquired: &Acquired) -> bool {
    matches!(acquired, Acquired::Primary(_))
}

#[test]
fn a_relaunch_takes_over_once_the_updating_build_exits() {
    let dir = temp_dir("takeover");
    let Acquired::Primary(old_build) = acquire(&dir).unwrap() else {
        panic!("the first launch must be primary");
    };
    assert!(
        !is_primary(&acquire(&dir).unwrap()),
        "an ordinary second launch defers to the running one"
    );

    let exits_after = Duration::from_millis(400);
    let closing = std::thread::spawn(move || {
        std::thread::sleep(exits_after);
        drop(old_build);
    });
    let started = Instant::now();
    let relaunch = acquire_after_exit(&dir, Duration::from_secs(20), || true).unwrap();
    assert!(is_primary(&relaunch), "the relaunch owns the folder");
    assert!(
        started.elapsed() >= exits_after - Duration::from_millis(100),
        "it waited for the updating build, took {:?}",
        started.elapsed()
    );
    closing.join().unwrap();

    assert!(
        !is_primary(&acquire(&dir).unwrap()),
        "later launches defer to the relaunched build"
    );
    drop(relaunch);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_relaunch_gives_up_when_the_updating_build_never_exits() {
    let dir = temp_dir("stuck");
    let Acquired::Primary(stuck_build) = acquire(&dir).unwrap() else {
        panic!("the first launch must be primary");
    };
    let wait = Duration::from_millis(400);
    let started = Instant::now();
    let relaunch = acquire_after_exit(&dir, wait, || true).unwrap();
    assert!(!is_primary(&relaunch));
    assert!(
        started.elapsed() >= wait,
        "it used the whole wait, took {:?}",
        started.elapsed()
    );
    drop(stuck_build);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_launch_does_not_wait_for_an_instance_that_is_not_the_updating_build() {
    let dir = temp_dir("other");
    let Acquired::Primary(other_instance) = acquire(&dir).unwrap() else {
        panic!("the first launch must be primary");
    };
    let started = Instant::now();
    let second = acquire_after_exit(&dir, Duration::from_secs(20), || false).unwrap();
    assert!(!is_primary(&second));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "it must return at once, took {:?}",
        started.elapsed()
    );
    drop(other_instance);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_free_folder_is_taken_at_once() {
    let dir = temp_dir("free");
    let started = Instant::now();
    let relaunch = acquire_after_exit(&dir, Duration::from_secs(20), || true).unwrap();
    assert!(is_primary(&relaunch));
    assert!(started.elapsed() < Duration::from_secs(10));
    drop(relaunch);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_relaunch_flag_is_read_once_and_not_passed_on() {
    std::env::remove_var(RELAUNCH_ENV);
    assert!(!take_relaunch_flag());
    std::env::set_var(RELAUNCH_ENV, "");
    assert!(!take_relaunch_flag(), "an empty value is not a request");
    std::env::set_var(RELAUNCH_ENV, "1");
    assert!(take_relaunch_flag());
    assert!(
        std::env::var_os(RELAUNCH_ENV).is_none(),
        "child processes must not inherit the flag"
    );
    assert!(!take_relaunch_flag());
}

#[cfg(windows)]
#[test]
fn a_running_old_build_is_told_apart_from_a_leftover_file() {
    use std::os::windows::fs::OpenOptionsExt;
    use zalo_rust::single_instance::old_build_still_running;

    let dir = temp_dir("image");
    let exe = dir.join("i-alo.exe");
    let old = dir.join("i-alo.exe.old");
    assert!(!old_build_still_running(&exe), "no old file, no old build");

    std::fs::write(&old, b"old build").unwrap();
    // A handle without delete sharing blocks the delete, like a running executable does.
    let running = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&old)
        .unwrap();
    assert!(old_build_still_running(&exe));
    assert!(old.exists(), "a file in use is left alone");

    drop(running);
    assert!(
        !old_build_still_running(&exe),
        "nobody runs the file any more"
    );
    assert!(!old.exists(), "the leftover is cleaned up");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn only_windows_can_spot_an_old_build_by_its_file() {
    let dir = temp_dir("image");
    std::fs::write(dir.join("i-alo.exe.old"), b"old build").unwrap();
    assert!(!zalo_rust::single_instance::old_build_still_running(
        &dir.join("i-alo.exe")
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
