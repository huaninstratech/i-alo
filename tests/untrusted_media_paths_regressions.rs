//! Regression tests for sender-controlled names and paths that reach the OS.
//!
//! A voice file named by the sender was opened with the OS default handler (`Voice.hta`
//! ran as a script), and a `local://\\host\share` text message made Windows sign in to
//! the sender's SMB server with the user's NTLM hash.

use std::path::PathBuf;

use zalo_rust::chat::{is_remote_photo_url, local_image_path_from_url, read_local_image};
use zalo_rust::storage_manager::voice_cache_file_name;

fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("zl-untrusted-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn voice_file_name_keeps_audio_extension_when_sender_names_an_audio_file() {
    assert_eq!(voice_cache_file_name("123", "ghi_am.AAC"), "voice_123.aac");
    assert_eq!(
        voice_cache_file_name("123", "Voice.hta.m4a"),
        "voice_123.m4a"
    );
}

#[test]
fn voice_file_name_falls_back_to_m4a_when_sender_names_an_executable() {
    for name in [
        "Voice.hta",
        "Voice.m4a.hta",
        "x.exe",
        "a.bat",
        "b.cmd",
        "c.js",
        "d.vbs",
        "e.lnk",
        "f.scr",
        "g.desktop",
        "h.command",
        "i.hta.",
        "noext",
        "",
    ] {
        assert_eq!(
            voice_cache_file_name("123", name),
            "voice_123.m4a",
            "{name}"
        );
    }
}

#[test]
fn voice_file_name_drops_path_and_shell_characters_when_msg_id_is_hostile() {
    assert_eq!(
        voice_cache_file_name(r"..\..\x&calc", "a.mp3"),
        "voice_xcalc.mp3"
    );
    assert_eq!(voice_cache_file_name("", "a.mp3"), "voice_unknown.mp3");
}

#[test]
fn local_image_path_is_refused_when_it_points_at_a_network_or_device_path() {
    for url in [
        r"local://\\evil.example\s\a.png",
        "local:////evil.example/s/a.png",
        r"local://\/evil.example\s\a.png",
        r"local://\\?\UNC\evil.example\s\a.png",
        r"local://\\.\pipe\a.png",
        r"local://\??\UNC\evil.example\s\a.png",
        r"\\evil.example\s\a.png",
    ] {
        assert!(local_image_path_from_url(url).is_none(), "{url}");
    }
}

#[test]
fn local_image_path_is_refused_when_it_is_relative_or_empty() {
    for url in [
        "",
        "local://",
        "local://a.png",
        r"local://..\a.png",
        "a.png",
    ] {
        assert!(local_image_path_from_url(url).is_none(), "{url}");
    }
}

#[cfg(windows)]
#[test]
fn local_image_path_is_accepted_when_it_is_on_a_local_drive() {
    assert_eq!(
        local_image_path_from_url(r"local://C:\Users\me\a.png"),
        Some(PathBuf::from(r"C:\Users\me\a.png"))
    );
    assert_eq!(
        local_image_path_from_url(r"local://\\?\C:\Users\me\a.png"),
        Some(PathBuf::from(r"C:\Users\me\a.png"))
    );
}

#[cfg(not(windows))]
#[test]
fn local_image_path_is_accepted_when_it_is_absolute() {
    assert_eq!(
        local_image_path_from_url("local:///home/me/a.png"),
        Some(PathBuf::from("/home/me/a.png"))
    );
}

#[test]
fn read_local_image_returns_bytes_when_path_is_a_small_regular_file() {
    let dir = temp_dir("regular-file");
    let path = dir.join("a.png");
    std::fs::write(&path, b"png-bytes").unwrap();

    let bytes = read_local_image(&format!("local://{}", path.display()));

    assert_eq!(bytes.as_deref(), Some(&b"png-bytes"[..]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_local_image_returns_none_when_path_is_a_directory() {
    let dir = temp_dir("directory");

    assert!(read_local_image(&format!("local://{}", dir.display())).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_photo_url_is_refused_when_sender_writes_a_local_reference() {
    assert!(!is_remote_photo_url(r"local://\\evil.example\s\a.png"));
    assert!(!is_remote_photo_url("local:///etc/a.png"));
}

#[test]
fn text_photo_url_is_accepted_when_it_is_a_web_image() {
    assert!(is_remote_photo_url("https://photo-stal.zdn.vn/x/a.jpg"));
}
