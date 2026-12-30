//! The time on the player's clock: how far local time is from UTC at a
//! given moment, from the operating system.
//!
//! From the 360 code: a save's stamp is UTC (0x8285FA40, seconds since
//! 1970) and the save list writes it as local time (`Save_FormatTime`
//! 0x8239E8D0, through the C library's local time 0x8285F670): the
//! console's time zone (read at 0x8286BEE0), and its daylight time if that
//! was in force at the moment written, not at the moment read.
//!
//! The operating system's own calls, so no crate is needed for it.

/// Seconds local time is ahead of UTC (east positive) at a moment, given
/// as seconds since 1970 (UTC). The tests put a zone of their own here.
pub type Zone = fn(u64) -> i64;

/// The player's own [`Zone`], as the operating system has it now. UTC if
/// it can't say.
pub fn system(secs: u64) -> i64 {
    os::offset(secs).unwrap_or(0)
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    use std::ptr::null;

    /// `SYSTEMTIME`.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct SystemTime {
        pub year: u16,
        pub month: u16,
        pub weekday: u16,
        pub day: u16,
        pub hour: u16,
        pub minute: u16,
        pub second: u16,
        pub millis: u16,
    }

    /// `FILETIME`: 100 ns steps since 1601, in two halves.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(file: *const FileTime, system: *mut SystemTime) -> i32;
        fn SystemTimeToFileTime(system: *const SystemTime, file: *mut FileTime) -> i32;
        fn SystemTimeToTzSpecificLocalTimeEx(
            zone: *const c_void,
            utc: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
    }

    /// `FILETIME` steps in a second, and seconds from 1601 to 1970.
    const STEPS: u64 = 10_000_000;
    const TO_1970: u64 = 11_644_473_600;

    pub fn offset(secs: u64) -> Option<i64> {
        offset_in(null(), secs)
    }

    /// The offset in `zone`, a `DYNAMIC_TIME_ZONE_INFORMATION`, or null
    /// for the system's (its rules for the year of the moment asked about).
    pub fn offset_in(zone: *const c_void, secs: u64) -> Option<i64> {
        let steps = secs.checked_add(TO_1970)?.checked_mul(STEPS)?;
        let file = FileTime {
            low: steps as u32,
            high: (steps >> 32) as u32,
        };
        let (mut utc, mut local) = (SystemTime::default(), SystemTime::default());
        let mut back = FileTime::default();
        // SAFETY: the structures are laid out as the Windows headers have
        // them and live through the calls; `zone` is null or points to a
        // whole DYNAMIC_TIME_ZONE_INFORMATION (the test's).
        let done = unsafe {
            FileTimeToSystemTime(&file, &mut utc) != 0
                && SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) != 0
                && SystemTimeToFileTime(&local, &mut back) != 0
        };
        let local = (u64::from(back.high) << 32 | u64::from(back.low)) / STEPS;
        done.then(|| local as i64 - (secs + TO_1970) as i64)
    }
}

#[cfg(unix)]
mod os {
    use std::ffi::{c_char, c_int, c_long};

    /// `struct tm`, as Linux (glibc, musl, Android) and macOS have it.
    #[repr(C)]
    struct Tm {
        /// Seconds, minutes, hours, day, month, year, weekday, day of the
        /// year, daylight time.
        fields: [c_int; 9],
        /// Seconds east of UTC.
        gmtoff: c_long,
        zone: *const c_char,
    }

    unsafe extern "C" {
        fn tzset();
        // `time_t` is a `long` on these.
        fn localtime_r(time: *const c_long, out: *mut Tm) -> *mut Tm;
    }

    pub fn offset(secs: u64) -> Option<i64> {
        let time = c_long::try_from(secs).ok()?;
        let mut tm = Tm {
            fields: [0; 9],
            gmtoff: 0,
            zone: std::ptr::null(),
        };
        // SAFETY: `time` and `tm` live through the call, and `tm` is as
        // large as the C library's; nothing is kept from it but a number.
        let done = unsafe {
            tzset();
            !localtime_r(&time, &mut tm).is_null()
        };
        #[allow(clippy::useless_conversion, reason = "a long is 32 bits on some")]
        done.then(|| i64::from(tm.gmtoff))
    }
}

#[cfg(not(any(windows, unix)))]
mod os {
    pub fn offset(_: u64) -> Option<i64> {
        None
    }
}

/// US Eastern time in 2026, for the tests: 5 h behind UTC, 4 h from
/// 8 March 07:00 UTC to 1 November 06:00 UTC.
#[cfg(test)]
pub fn eastern_2026(secs: u64) -> i64 {
    if (1_772_953_200..1_793_512_800).contains(&secs) {
        -4 * 3600
    } else {
        -5 * 3600
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moments in 2026 on both sides of each change, and the reported one.
    const MOMENTS: [u64; 6] = [
        1_772_953_199,
        1_772_953_200,
        1_782_876_600,
        1_793_512_799,
        1_793_512_800,
        1_798_599_133,
    ];

    /// The operating system's own call, given US Eastern time whatever the
    /// machine's zone is.
    #[cfg(windows)]
    #[test]
    fn windows_answers_by_the_zones_rules_at_the_moment_asked_about() {
        /// `DYNAMIC_TIME_ZONE_INFORMATION`.
        #[repr(C)]
        struct Information {
            bias: i32,
            standard_name: [u16; 32],
            standard_date: os::SystemTime,
            standard_bias: i32,
            daylight_name: [u16; 32],
            daylight_date: os::SystemTime,
            daylight_bias: i32,
            key: [u16; 128],
            no_daylight: u8,
        }
        // The first Sunday of November and the second of March, 02:00.
        let change = |month, nth| os::SystemTime {
            month,
            day: nth,
            hour: 2,
            ..os::SystemTime::default()
        };
        // Windows wants a zone it knows by name.
        let mut key = [0; 128];
        for (to, from) in key.iter_mut().zip("Eastern Standard Time".encode_utf16()) {
            *to = from;
        }
        let zone = Information {
            bias: 300,
            standard_name: [0; 32],
            standard_date: change(11, 1),
            standard_bias: 0,
            daylight_name: [0; 32],
            daylight_date: change(3, 2),
            daylight_bias: -60,
            key,
            no_daylight: 0,
        };
        for secs in MOMENTS {
            assert_eq!(
                os::offset_in((&raw const zone).cast(), secs),
                Some(eastern_2026(secs)),
                "{secs}"
            );
        }
        // The machine's own zone is answered too.
        assert!(os::offset(MOMENTS[0]).is_some_and(|o| o.abs() <= 14 * 3600));
    }

    /// The same on Linux: this test runs itself again with `TZ` set.
    #[cfg(unix)]
    #[test]
    fn unix_answers_by_the_zones_rules_at_the_moment_asked_about() {
        const CHILD: &str = "M2_LOCAL_TIME_CHILD";
        if std::env::var_os(CHILD).is_some() {
            for secs in MOMENTS {
                assert_eq!(os::offset(secs), Some(eastern_2026(secs)), "{secs}");
            }
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "local_time::tests::unix_answers_by_the_zones_rules_at_the_moment_asked_about",
            ])
            .env(CHILD, "1")
            .env("TZ", "EST5EDT,M3.2.0,M11.1.0")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }
}
