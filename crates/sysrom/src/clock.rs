// The board's battery clock read once at boot, and calendar arithmetic for F$Time.
use crate::host::Host;
use crate::layout::NVRAM_BASE;

// DS1216 SmartWatch recognition pattern, least significant bit first (Dallas DS1216 datasheet).
const DS1216_PATTERN: u64 = 0x5CA3_3AC5_5CA3_3AC5;

fn bcd(b: u8) -> u32 {
    (b >> 4) as u32 * 10 + (b & 0x0F) as u32
}

// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's public-domain days_from_civil).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// Year, month and day of a day count since 1970-01-01 (civil_from_days, same source).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

// Seconds since 1970 from BCD seconds, minutes, hours, date, month and two-digit year (years below 70 are 20xx).
fn to_secs(s: u8, mi: u8, hr: u8, d: u8, mo: u8, y: u8) -> u64 {
    let yy = bcd(y) as i64;
    let year = if yy < 70 { 2000 + yy } else { 1900 + yy };
    let days = days_from_civil(year, bcd(mo).clamp(1, 12), bcd(d).clamp(1, 31));
    days.max(0) as u64 * 86_400 + bcd(hr & 0x3F) as u64 * 3600 + bcd(mi & 0x7F) as u64 * 60 + bcd(s & 0x7F) as u64
}

// The battery clock in seconds since 1970: MK48T08 registers at the top of the 220's NVRAM, DS1216 under the 490's (MK48T08 and DS1216 datasheets).
pub fn read_rtc(h: &mut dyn Host) -> u64 {
    let at = |o: u32| NVRAM_BASE + 2 * o;
    if !h.mono4() {
        let r: Vec<u8> = (0x1FF9..=0x1FFF).map(|o| h.read_u8(at(o))).collect();
        return to_secs(r[0], r[1], r[2], r[4], r[5], r[6]);
    }
    // a read resets the recognizer, 64 pattern writes on data bit 0 open it, 64 reads give hundredths..year; the RAM byte is put back
    let keep = h.read_u8(at(0));
    for i in 0..64 {
        h.write_u8(at(0), ((DS1216_PATTERN >> i) & 1) as u8);
    }
    let mut v = 0u64;
    for i in 0..64 {
        v |= ((h.read_u8(at(0)) & 1) as u64) << i;
    }
    h.write_u8(at(0), keep);
    let r = v.to_le_bytes();
    to_secs(r[1], r[2], r[3], r[5], r[6], r[7])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_round_trips_and_matches_known_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1995, 1, 1), 9131);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for z in [0i64, 9131, 11_016, 11_017, 20_000, 30_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        assert_eq!(to_secs(0x25, 0x00, 0x12, 0x01, 0x01, 0x95), 9131 * 86_400 + 12 * 3600 + 25);
    }
}
