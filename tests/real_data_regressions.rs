//! Regressions found while testing 0.1.10 on a real account (2026-12-01).

use zalo_rust::feed::{format_vn_timestamp_ms, known_birthday, profile_activity_ms};
use zalo_rust::gui::is_member_admission_notice;

/// 2026-12-01 12:00:00 UTC.
const NOW_MS: i64 = 1_796_126_400_000;

#[test]
fn profile_activity_time_accepts_seconds_and_milliseconds() {
    let seconds = profile_activity_ms(Some(1_726_408_850), NOW_MS);
    assert_eq!(seconds, Some(1_726_408_850_000));
    assert_eq!(
        profile_activity_ms(Some(1_726_408_850_000), NOW_MS),
        seconds
    );
    assert_eq!(profile_activity_ms(None, NOW_MS), None);
}

#[test]
fn profile_activity_time_rejects_dates_that_cannot_be_real() {
    let year_2411 = 13_918_298_754_000;
    assert!(format_vn_timestamp_ms(year_2411 as i64).contains("/2411 "));
    assert_eq!(
        profile_activity_ms(Some(year_2411), NOW_MS),
        None,
        "a value centuries ahead must not be shown or sorted as a date"
    );
    assert_eq!(profile_activity_ms(Some(0), NOW_MS), None);
    assert_eq!(profile_activity_ms(Some(u64::MAX), NOW_MS), None);
    assert_eq!(
        profile_activity_ms(Some(946_684_800), NOW_MS),
        None,
        "year 2000 is before Zalo existed"
    );
    let tomorrow = (NOW_MS + 3_600_000) as u64;
    assert_eq!(
        profile_activity_ms(Some(tomorrow), NOW_MS),
        Some(NOW_MS + 3_600_000),
        "a small clock difference with the server is fine"
    );
}

#[test]
fn epoch_birthday_means_no_birthday() {
    assert_eq!(known_birthday("01/01/1970"), "");
    assert_eq!(known_birthday(" 1/1/1970 "), "");
    assert_eq!(known_birthday(""), "");
    assert_eq!(known_birthday("26/10"), "26/10");
    assert_eq!(known_birthday("08/08/2012"), "08/08/2012");
}

#[test]
fn member_admission_lines_are_group_notices() {
    assert!(is_member_admission_notice(
        "Thái Hoà được Duy Đăng thêm vào nhóm"
    ));
    assert!(is_member_admission_notice(
        "Đỗ Cường được Duy Đăng duyệt vào nhóm."
    ));
    assert!(!is_member_admission_notice(
        "anh thêm em vào nhóm dự án nhé"
    ));
    assert!(!is_member_admission_notice(
        "Thái Hoà được Duy Đăng thêm vào nhóm, mọi người chào bạn ấy nhé"
    ));
    let long_message = format!("{} được anh thêm vào nhóm", "rất dài ".repeat(40));
    assert!(!is_member_admission_notice(&long_message));
}
