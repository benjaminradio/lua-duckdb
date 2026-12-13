//! Pure conversion helpers (no Lua, no FFI): date/time/decimal/uuid formatting.

/// Days since 1970-01-01 -> (year, month, day) in the proleptic Gregorian calendar.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn fmt_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    if (0..=9999).contains(&y) {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!("{y}-{m:02}-{d:02}")
    }
}

fn frac(sub: i64, per_sec: i64) -> String {
    if sub == 0 {
        return String::new();
    }
    let digits = per_sec.ilog10() as usize;
    format!(".{sub:0digits$}")
}

/// Microseconds since midnight -> `HH:MM:SS[.ffffff]`.
pub fn fmt_time(micros: i64) -> String {
    let secs = micros.div_euclid(1_000_000);
    let sub = micros.rem_euclid(1_000_000);
    format!(
        "{:02}:{:02}:{:02}{}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        frac(sub, 1_000_000)
    )
}

/// `TIMETZ` raw bits: 40 bits of microseconds, 24 bits of (57599 - offset seconds).
pub fn fmt_time_tz(bits: u64) -> String {
    let micros = (bits >> 24) as i64;
    let offset = 57_599 - (bits & 0xFF_FFFF) as i64;
    let sign = if offset < 0 { '-' } else { '+' };
    let o = offset.abs();
    let mut s = format!("{}{}{:02}", fmt_time(micros), sign, o / 3600);
    if o % 3600 != 0 {
        s += &format!(":{:02}", o / 60 % 60);
    }
    s
}

/// A timestamp counted in units of `1/per_sec` seconds since the epoch.
pub fn fmt_timestamp(value: i64, per_sec: i64) -> String {
    let secs = value.div_euclid(per_sec);
    let sub = value.rem_euclid(per_sec);
    let (date, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    format!(
        "{}T{:02}:{:02}:{:02}{}",
        fmt_date(date),
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
        frac(sub, per_sec)
    )
}

pub fn fmt_interval(months: i32, days: i32, micros: i64) -> String {
    let mut parts: Vec<String> = Vec::new();
    let (years, mons) = (months / 12, months % 12);
    let unit =
        |n: i64, name: &str| format!("{} {}{}", n, name, if n.abs() == 1 { "" } else { "s" });
    if years != 0 {
        parts.push(unit(years as i64, "year"));
    }
    if mons != 0 {
        parts.push(unit(mons as i64, "month"));
    }
    if days != 0 {
        parts.push(unit(days as i64, "day"));
    }
    if micros != 0 || parts.is_empty() {
        let sign = if micros < 0 { "-" } else { "" };
        parts.push(format!("{}{}", sign, fmt_time(micros.abs())));
    }
    parts.join(" ")
}

/// Exact decimal text for an unscaled integer and a scale.
pub fn fmt_decimal(unscaled: i128, scale: u32) -> String {
    let neg = unscaled < 0;
    let digits = unscaled.unsigned_abs().to_string();
    let body = if scale == 0 {
        digits
    } else {
        let scale = scale as usize;
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (int, fr) = padded.split_at(padded.len() - scale);
        format!("{int}.{fr}")
    };
    if neg {
        format!("-{body}")
    } else {
        body
    }
}

/// DuckDB stores UUIDs as a HUGEINT with the top bit flipped.
pub fn fmt_uuid(lower: u64, upper: i64) -> String {
    let v: u128 = (((upper as u64) ^ (1 << 63)) as u128) << 64 | lower as u128;
    let h = format!("{v:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

pub fn hugeint(lower: u64, upper: i64) -> i128 {
    ((upper as i128) << 64) | lower as i128
}

pub fn uhugeint(lower: u64, upper: u64) -> u128 {
    ((upper as u128) << 64) | lower as u128
}

/// Quote an SQL identifier.
pub fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(fmt_date(0), "1970-01-01");
        assert_eq!(fmt_date(19_753), "2024-01-31");
        assert_eq!(fmt_date(-56_270), "1815-12-10");
        assert_eq!(fmt_date(-1), "1969-12-31");
        assert_eq!(fmt_date(-719_528), "0000-01-01");
    }

    #[test]
    fn times() {
        assert_eq!(fmt_time(13 * 3_600_000_000 + 30 * 60_000_000), "13:30:00");
        assert_eq!(fmt_time(250_000), "00:00:00.250000");
        assert_eq!(
            fmt_time_tz((3_600_000_000u64 << 24) | (57_599 - 3600)),
            "01:00:00+01"
        );
        assert_eq!(
            fmt_time_tz((0u64 << 24) | (57_599 + 19_800)),
            "00:00:00-05:30"
        );
    }

    #[test]
    fn timestamps() {
        assert_eq!(
            fmt_timestamp(1_706_707_800_000_000, 1_000_000),
            "2024-01-31T13:30:00"
        );
        assert_eq!(
            fmt_timestamp(-500_000, 1_000_000),
            "1969-12-31T23:59:59.500000"
        );
        assert_eq!(fmt_timestamp(1_706_707_800, 1), "2024-01-31T13:30:00");
        assert_eq!(fmt_timestamp(1_500, 1_000), "1970-01-01T00:00:01.500");
        assert_eq!(
            fmt_timestamp(1, 1_000_000_000),
            "1970-01-01T00:00:00.000000001"
        );
    }

    #[test]
    fn intervals() {
        assert_eq!(
            fmt_interval(14, 3, 3_723_000_000),
            "1 year 2 months 3 days 01:02:03"
        );
        assert_eq!(fmt_interval(0, 1, 0), "1 day");
        assert_eq!(fmt_interval(0, 0, 0), "00:00:00");
        assert_eq!(fmt_interval(0, 0, -1_000_000), "-00:00:01");
    }

    #[test]
    fn decimals() {
        assert_eq!(fmt_decimal(12345, 2), "123.45");
        assert_eq!(fmt_decimal(-5, 3), "-0.005");
        assert_eq!(fmt_decimal(7, 0), "7");
    }

    #[test]
    fn uuids_and_ints() {
        let v: u128 = 0x1234_5678_9abc_def0_b0c8_8b4b_a55d_ba5c;
        let (lo, hi) = (v as u64, ((v >> 64) as u64 ^ (1 << 63)) as i64);
        assert_eq!(fmt_uuid(lo, hi), "12345678-9abc-def0-b0c8-8b4ba55dba5c");
        assert_eq!(hugeint(u64::MAX, -1), -1);
        assert_eq!(hugeint(0, 1), 1i128 << 64);
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }
}
