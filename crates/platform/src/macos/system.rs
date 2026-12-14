//! Local time and the OS version, for the log and the diagnostics, and the user's
//! languages, for the app's language.

use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::common::system::*;

/// The wall-clock time now, to the millisecond, in the system's time zone; UTC if the C library can't say.
pub fn local_time() -> LocalTime {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let millis = since.subsec_millis() as u16;
    let secs = since.as_secs();
    if let Some(t) = local(secs) {
        return LocalTime { millis, ..t };
    }
    let (year, month, day) = civil(secs / 86_400);
    let of_day = secs % 86_400;
    LocalTime {
        year,
        month,
        day,
        hour: (of_day / 3600) as u16,
        minute: (of_day / 60 % 60) as u16,
        second: (of_day % 60) as u16,
        millis,
    }
}

/// The user's languages, most preferred first, as BCP 47 tags (`pt-BR`): the system's list
/// (System Settings > General > Language & Region, the `AppleLanguages` default), else
/// `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` as gettext reads them, for a run from a
/// terminal that sets them.
pub fn languages() -> Vec<String> {
    let from_system = apple_languages();
    if !from_system.is_empty() {
        return from_system;
    }
    languages_from_env(|name| std::env::var(name).ok())
}

/// The `AppleLanguages` default, as `defaults read -g AppleLanguages` prints it (an old-style
/// property list array of quoted or bare tags); empty if it can't be read.
fn apple_languages() -> Vec<String> {
    let Ok(out) = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_apple_languages(&String::from_utf8_lossy(&out.stdout))
}

fn parse_apple_languages(text: &str) -> Vec<String> {
    text.trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .map(|tag| tag.trim().trim_matches('"').trim())
        .filter(|tag| !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_string)
        .collect()
}

/// A string `sysctl` value, such as `machdep.cpu.brand_string`.
fn sysctl_string(name: &str) -> Option<String> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut len: libc::size_t = 0;
    // SAFETY: a valid name, a null buffer to ask for the length, and a valid out pointer.
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len == 0
    {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: a buffer of `len` bytes, the length it holds, and a valid name.
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    buf.truncate(len);
    let text = String::from_utf8_lossy(&buf)
        .trim_end_matches('\0')
        .trim()
        .to_string();
    (!text.is_empty()).then_some(text)
}

/// `secs` since 1970 in the local time zone (`localtime_r`), to the second.
fn local(secs: u64) -> Option<LocalTime> {
    let t = libc::time_t::try_from(secs).ok()?;
    // SAFETY: an all-zero `tm` is a valid value of the plain C struct.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointers to locals; `localtime_r` is the thread-safe form.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    let field = |v: libc::c_int| u16::try_from(v).ok();
    Some(LocalTime {
        year: field(tm.tm_year + 1900)?,
        month: field(tm.tm_mon + 1)?,
        day: field(tm.tm_mday)?,
        hour: field(tm.tm_hour)?,
        minute: field(tm.tm_min)?,
        // A leap second reads as 60.
        second: field(tm.tm_sec.min(59))?,
        millis: 0,
    })
}

/// The year, month and day of a count of days since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`, for dates from 1970 on).
fn civil(days: u64) -> (u16, u16, u16) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year as u16, month as u16, day as u16)
}

/// The processor's name (`machdep.cpu.brand_string`: "Apple M2", "Intel(R) Core(TM) ...").
pub fn processor_name() -> Option<String> {
    sysctl_string("machdep.cpu.brand_string")
}

/// The macOS version (`kern.osproductversion`), as "macOS 15.6", else `macOS`.
pub fn os_version() -> String {
    match sysctl_string("kern.osproductversion") {
        Some(version) => format!("macOS {version}"),
        None => "macOS".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_since_1970_are_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_723), (2024, 1, 1));
        assert_eq!(civil(20_759), (2026, 11, 2));
    }

    #[test]
    fn the_systems_languages_are_read_and_the_machine_is_named() {
        assert_eq!(
            parse_apple_languages("(\n    \"en-GB\",\n    \"pt-BR\",\n    fr\n)\n"),
            ["en-GB", "pt-BR", "fr"]
        );
        assert!(parse_apple_languages("").is_empty());
        assert!(os_version().starts_with("macOS"));
        assert!(processor_name().is_some());
    }

    #[test]
    fn the_local_time_is_a_date() {
        let t = local_time();
        assert!(t.year >= 2026 && (1..=12).contains(&t.month) && (1..=31).contains(&t.day));
        assert!(t.hour < 24 && t.minute < 60 && t.second < 60 && t.millis < 1000);
    }
}
