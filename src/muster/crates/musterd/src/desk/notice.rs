//! The first-admission notice on the Mac being driven (ADR 0429;
//! menu-bar-ui §4.11 item 2): the first time each source Mac is admitted
//! here on a local calendar day, this Mac says who is using its keyboard
//! and mouse and how to send them back, where the person driving it is
//! looking. Rust decides when it shows; the banner is the existing notice
//! helper (ADR 0087, 0128).

#[cfg(target_os = "macos")]
use std::time::Duration;

use muster_core::DeviceId;

use super::store::DeskStore;
use crate::Daemon;

/// How long the banner stays up.
#[cfg(target_os = "macos")]
const SHOWN_FOR: Duration = Duration::from_secs(10);

/// Whether `source`'s admission now is its first here today, recording it.
/// A record that cannot be read or written shows the notice: telling the
/// person twice is better than not at all.
pub(crate) fn first_today(daemon: &Daemon, source: DeviceId) -> bool {
    let day = local_day(now_secs());
    let edit = daemon.desk.edit();
    DeskStore::new(daemon.store())
        .first_admission(&edit, source, day)
        .unwrap_or_else(|error| {
            log::warn!("desk: the first-admission record was not kept: {error}");
            true
        })
}

/// Shows the banner for `mac`'s admission, off the desk engine's task. Only
/// the daemon with the macOS input adapter shows it.
#[cfg(target_os = "macos")]
pub(crate) fn show(mac: String) {
    use muster_i18n::t;
    use muster_platform::macos::notice::Notice;
    let title = t!(desk::ADMISSION_NOTICE_TITLE, mac = mac);
    let body = t!(desk::ADMISSION_NOTICE_BODY);
    tokio::task::spawn_blocking(move || match Notice::show(&title, &body) {
        Ok(notice) => {
            std::thread::sleep(SHOWN_FOR);
            drop(notice);
        }
        Err(error) => log::warn!("desk: the first-admission notice was not shown: {error}"),
    });
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The number of the local calendar day `unix_secs` falls on.
fn local_day(unix_secs: i64) -> i64 {
    unix_secs
        .saturating_add(utc_offset(unix_secs))
        .div_euclid(86_400)
}

#[cfg(unix)]
fn utc_offset(unix_secs: i64) -> i64 {
    let time = unix_secs as libc::time_t;
    // SAFETY: `tm` is plain C data, for which all-zero bytes are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: the reentrant call reads only `time` and writes only `tm`.
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
        0
    } else {
        tm.tm_gmtoff as i64
    }
}

#[cfg(not(unix))]
fn utc_offset(_: i64) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_days_are_consecutive() {
        let noon_utc = 1_765_000_000 / 86_400 * 86_400 + 12 * 3600;
        let day = local_day(noon_utc);
        assert_eq!(local_day(noon_utc + 86_400), day + 1);
        assert!((local_day(noon_utc) - noon_utc / 86_400).abs() <= 1);
    }
}
