//! The Vietnamese lunar calendar (âm lịch), computed for UTC+7: Hồ Ngọc Đức's algorithm
//! (new moons and the sun's longitude from Jean Meeus' "Astronomical Algorithms"), which
//! Vietnamese calendars use. Exact from 1800 to 2199 at least.
//!
//! - [`LunarDate::from_solar`] / [`LunarDate::to_solar`]: day, month (with the leap month,
//!   tháng nhuận), year;
//! - the sexagenary names (Can Chi) of a year, a month and a day;
//! - the 24 solar terms (tiết khí);
//! - the holidays, solar (Quốc khánh…) and lunar (Tết, Trung Thu…).

use std::f64::consts::PI;
use chrono::{Datelike, NaiveDate};

/// Vietnam's time zone, in hours: the lunar calendar is Hanoi's.
pub const TIME_ZONE: f64 = 7.0;

const CAN: [&str; 10] = ["Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ", "Canh", "Tân", "Nhâm", "Quý"];
const CHI: [&str; 12] = ["Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi", "Thân", "Dậu", "Tuất", "Hợi"];
const MONTHS: [&str; 12] = ["Giêng", "Hai", "Ba", "Tư", "Năm", "Sáu", "Bảy", "Tám", "Chín", "Mười", "Mười Một", "Chạp"];
/// From the March equinox, every 15° of the sun's longitude.
const SOLAR_TERMS: [&str; 24] = [
    "Xuân phân", "Thanh minh", "Cốc vũ", "Lập hạ", "Tiểu mãn", "Mang chủng",
    "Hạ chí", "Tiểu thử", "Đại thử", "Lập thu", "Xử thử", "Bạch lộ",
    "Thu phân", "Hàn lộ", "Sương giáng", "Lập đông", "Tiểu tuyết", "Đại tuyết",
    "Đông chí", "Tiểu hàn", "Đại hàn", "Lập xuân", "Vũ thủy", "Kinh trập",
];

fn int(x: f64) -> i64 {
    x.floor() as i64
}

/// The Julian day number of a day of the Gregorian calendar (Julian before 1582-10-15).
pub fn jd_from_date(d: i64, m: i64, y: i64) -> i64 {
    let a = (14 - m).div_euclid(12);
    let y = y + 4800 - a;
    let m = m + 12 * a - 3;
    let jd = d + (153 * m + 2).div_euclid(5) + 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) - 32045;
    if jd < 2_299_161 {
        d + (153 * m + 2).div_euclid(5) + 365 * y + y.div_euclid(4) - 32083
    } else {
        jd
    }
}

/// The day, month and year of a Julian day number.
pub fn jd_to_date(jd: i64) -> (i64, i64, i64) {
    let (b, c) = if jd > 2_299_160 {
        let a = jd + 32044;
        let b = (4 * a + 3).div_euclid(146_097);
        (b, a - (b * 146_097).div_euclid(4))
    } else {
        (0, jd + 32082)
    };
    let d = (4 * c + 3).div_euclid(1461);
    let e = c - (1461 * d).div_euclid(4);
    let m = (5 * e + 2).div_euclid(153);
    let day = e - (153 * m + 2).div_euclid(5) + 1;
    let month = m + 3 - 12 * m.div_euclid(10);
    let year = b * 100 + d - 4800 + m.div_euclid(10);
    (day, month, year)
}

fn jd_of(date: NaiveDate) -> i64 {
    jd_from_date(date.day() as i64, date.month() as i64, date.year() as i64)
}

fn date_of(jd: i64) -> Option<NaiveDate> {
    let (d, m, y) = jd_to_date(jd);
    NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32)
}

/// The time (Julian day, fractional, UTC) of the k-th new moon after 1900-01-01.
fn new_moon(k: i64) -> f64 {
    let k = k as f64;
    let t = k / 1236.85;
    let t2 = t * t;
    let t3 = t2 * t;
    let dr = PI / 180.0;
    let mut jd1 = 2415020.75933 + 29.53058868 * k + 0.0001178 * t2 - 0.000000155 * t3;
    jd1 += 0.00033 * ((166.56 + 132.87 * t - 0.009173 * t2) * dr).sin();
    let m = 359.2242 + 29.10535608 * k - 0.0000333 * t2 - 0.00000347 * t3;
    let mpr = 306.0253 + 385.81691806 * k + 0.0107306 * t2 + 0.00001236 * t3;
    let f = 21.2964 + 390.67050646 * k - 0.0016528 * t2 - 0.00000239 * t3;
    let mut c1 = (0.1734 - 0.000393 * t) * (m * dr).sin() + 0.0021 * (2.0 * dr * m).sin();
    c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (dr * 2.0 * mpr).sin();
    c1 -= 0.0004 * (dr * 3.0 * mpr).sin();
    c1 = c1 + 0.0104 * (dr * 2.0 * f).sin() - 0.0051 * (dr * (m + mpr)).sin();
    c1 = c1 - 0.0074 * (dr * (m - mpr)).sin() + 0.0004 * (dr * (2.0 * f + m)).sin();
    c1 = c1 - 0.0004 * (dr * (2.0 * f - m)).sin() - 0.0006 * (dr * (2.0 * f + mpr)).sin();
    c1 = c1 + 0.0010 * (dr * (2.0 * f - mpr)).sin() + 0.0005 * (dr * (2.0 * mpr + m)).sin();
    let delta_t = if t < -11.0 {
        0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t3 - 0.000000081 * t * t3
    } else {
        -0.000278 + 0.000265 * t + 0.000262 * t2
    };
    jd1 + c1 - delta_t
}

/// The day (Julian day number, in Vietnam) of the k-th new moon.
fn new_moon_day(k: i64) -> i64 {
    int(new_moon(k) + 0.5 + TIME_ZONE / 24.0)
}

/// The sun's longitude, in radians in [0, 2π), at a Julian day (fractional, UTC).
fn sun_longitude(jdn: f64) -> f64 {
    let t = (jdn - 2451545.0) / 36525.0;
    let t2 = t * t;
    let dr = PI / 180.0;
    let m = 357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t * t2;
    let l0 = 280.46645 + 36000.76983 * t + 0.0003032 * t2;
    let mut dl = (1.914600 - 0.004817 * t - 0.000014 * t2) * (dr * m).sin();
    dl += (0.019993 - 0.000101 * t) * (dr * 2.0 * m).sin() + 0.000290 * (dr * 3.0 * m).sin();
    let l = (l0 + dl) * dr;
    l - PI * 2.0 * (l / (PI * 2.0)).floor()
}

/// Which twelfth of the ecliptic the sun is in at the start of day `jd` in Vietnam (0: from
/// the March equinox).
fn sun_sector(jd: i64) -> i64 {
    int(sun_longitude(jd as f64 - 0.5 - TIME_ZONE / 24.0) / PI * 6.0)
}

/// The first day of the 11th lunar month (the one with the winter solstice) of year `y`.
fn lunar_month_11(y: i64) -> i64 {
    let off = jd_from_date(31, 12, y) - 2415021;
    let k = int(off as f64 / 29.530588853);
    let nm = new_moon_day(k);
    if sun_sector(nm) >= 9 {
        new_moon_day(k - 1)
    } else {
        nm
    }
}

/// In a leap year starting at month 11 `a11`, how many months after it the leap month is.
fn leap_month_offset(a11: i64) -> i64 {
    let k = int((a11 as f64 - 2415021.076998695) / 29.530588853 + 0.5);
    let mut i = 1;
    let mut arc = sun_sector(new_moon_day(k + i));
    loop {
        let last = arc;
        i += 1;
        arc = sun_sector(new_moon_day(k + i));
        if arc == last || i >= 14 {
            break;
        }
    }
    i - 1
}

/// A day of the lunar calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LunarDate {
    pub day: u32,
    pub month: u32,
    pub year: i32,
    /// In the leap month (tháng nhuận), the second month of that number.
    pub leap: bool,
}

impl LunarDate {
    pub fn from_solar(date: NaiveDate) -> LunarDate {
        let day_number = jd_of(date);
        let yy = date.year() as i64;
        let k = int((day_number as f64 - 2415021.076998695) / 29.530588853);
        let mut month_start = new_moon_day(k + 1);
        if month_start > day_number {
            month_start = new_moon_day(k);
        }
        let mut a11 = lunar_month_11(yy);
        let mut b11 = a11;
        let mut year;
        if a11 >= month_start {
            year = yy;
            a11 = lunar_month_11(yy - 1);
        } else {
            year = yy + 1;
            b11 = lunar_month_11(yy + 1);
        }
        let day = day_number - month_start + 1;
        let diff = (month_start - a11).div_euclid(29);
        let mut leap = false;
        let mut month = diff + 11;
        if b11 - a11 > 365 {
            let leap_diff = leap_month_offset(a11);
            if diff >= leap_diff {
                month = diff + 10;
                leap = diff == leap_diff;
            }
        }
        if month > 12 {
            month -= 12;
        }
        if month >= 11 && diff < 4 {
            year -= 1;
        }
        LunarDate { day: day as u32, month: month as u32, year: year as i32, leap }
    }

    /// The solar day, if this lunar day exists (a leap month only in its year, day 30 only
    /// in a long month).
    pub fn to_solar(self) -> Option<NaiveDate> {
        let y = self.year as i64;
        let (a11, b11) = if self.month < 11 {
            (lunar_month_11(y - 1), lunar_month_11(y))
        } else {
            (lunar_month_11(y), lunar_month_11(y + 1))
        };
        let k = int(0.5 + (a11 as f64 - 2415021.076998695) / 29.530588853);
        let mut off = self.month as i64 - 11;
        if off < 0 {
            off += 12;
        }
        if b11 - a11 > 365 {
            let leap_off = leap_month_offset(a11);
            let mut leap_month = leap_off - 2;
            if leap_month < 0 {
                leap_month += 12;
            }
            if self.leap && self.month as i64 != leap_month {
                return None;
            }
            if self.leap || off >= leap_off {
                off += 1;
            }
        } else if self.leap {
            return None;
        }
        let month_start = new_moon_day(k + off);
        let date = date_of(month_start + self.day as i64 - 1)?;
        // Day 30 of a 29-day month is the next month's first.
        (LunarDate::from_solar(date) == self).then_some(date)
    }

    /// How many days its month has: 29 (tháng thiếu) or 30 (tháng đủ).
    pub fn month_length(self) -> u32 {
        let first = LunarDate { day: 30, ..self };
        if first.to_solar().is_some() { 30 } else { 29 }
    }

    /// "Giêng", "Hai"… "Chạp".
    pub fn month_name(self) -> &'static str {
        MONTHS[(self.month as usize + 11) % 12]
    }

    /// "Tháng Mười Một", "Tháng Tư nhuận".
    pub fn month_label(self) -> String {
        format!("Tháng {}{}", self.month_name(), if self.leap { " nhuận" } else { "" })
    }

    /// "3/11", the leap month marked: "3/4n".
    pub fn short(self) -> String {
        format!("{}/{}{}", self.day, self.month, if self.leap { "n" } else { "" })
    }
}

/// The lunar months a solar month spans, and the lunar year at its end: "Tháng Mười – Mười
/// Một · Bính Ngọ" (`first` is any day of the month).
pub fn month_span(first: NaiveDate) -> String {
    let start = first.with_day(1).unwrap_or(first);
    let end = crate::add_months(start, 1).pred_opt().unwrap_or(start);
    let (a, b) = (LunarDate::from_solar(start), LunarDate::from_solar(end));
    if a.month == b.month && a.leap == b.leap {
        format!("{} · {}", a.month_label(), year_name(b.year))
    } else {
        let second = if b.leap { format!("{} nhuận", b.month_name()) } else { b.month_name().to_string() };
        format!("{} – {} · {}", a.month_label(), second, year_name(b.year))
    }
}

/// The Can Chi name of a lunar year: "Bính Ngọ".
pub fn year_name(lunar_year: i32) -> String {
    let y = lunar_year as i64;
    format!("{} {}", CAN[(y + 6).rem_euclid(10) as usize], CHI[(y + 8).rem_euclid(12) as usize])
}

/// The Can Chi name of a lunar month (not given to a leap month, which takes its month's).
pub fn month_cyclic_name(lunar: LunarDate) -> String {
    let y = lunar.year as i64;
    let m = lunar.month as i64;
    format!("{} {}", CAN[(y * 12 + m + 3).rem_euclid(10) as usize], CHI[(m + 1).rem_euclid(12) as usize])
}

/// The Can Chi name of a day: "Giáp Tý".
pub fn day_name(date: NaiveDate) -> String {
    let jd = jd_of(date);
    format!("{} {}", CAN[(jd + 9).rem_euclid(10) as usize], CHI[(jd + 1).rem_euclid(12) as usize])
}

/// The solar term (tiết khí) the day is in.
pub fn solar_term(date: NaiveDate) -> &'static str {
    let jd = jd_of(date) as f64;
    let i = int(sun_longitude(jd + 0.5 - TIME_ZONE / 24.0) / PI * 12.0);
    SOLAR_TERMS[i.rem_euclid(24) as usize]
}

/// Whether the day starts a solar term (the sun crossed a 15° mark during it).
pub fn starts_solar_term(date: NaiveDate) -> bool {
    date.pred_opt().is_some_and(|prev| solar_term(prev) != solar_term(date))
}

/// The holiday or festival of the day, if any: solar first (Quốc khánh), then lunar.
pub fn holiday(date: NaiveDate) -> Option<&'static str> {
    let solar = match (date.day(), date.month()) {
        (1, 1) => Some("Tết Dương lịch"),
        (14, 2) => Some("Lễ Tình nhân"),
        (3, 2) => Some("Thành lập Đảng"),
        (8, 3) => Some("Quốc tế Phụ nữ"),
        (30, 4) => Some("Giải phóng miền Nam"),
        (1, 5) => Some("Quốc tế Lao động"),
        (1, 6) => Some("Quốc tế Thiếu nhi"),
        (2, 9) => Some("Quốc khánh"),
        (20, 10) => Some("Phụ nữ Việt Nam"),
        (20, 11) => Some("Nhà giáo Việt Nam"),
        (22, 12) => Some("Quân đội Nhân dân"),
        (24, 12) => Some("Đêm Giáng sinh"),
        (25, 12) => Some("Giáng sinh"),
        _ => None,
    };
    let lunar = LunarDate::from_solar(date);
    let lunar_holiday = if lunar.leap {
        None
    } else {
        match (lunar.day, lunar.month) {
            (1, 1) => Some("Tết Nguyên Đán"),
            (2, 1) => Some("Mùng 2 Tết"),
            (3, 1) => Some("Mùng 3 Tết"),
            (15, 1) => Some("Tết Nguyên Tiêu"),
            (3, 3) => Some("Tết Hàn thực"),
            (10, 3) => Some("Giỗ Tổ Hùng Vương"),
            (15, 4) => Some("Lễ Phật đản"),
            (5, 5) => Some("Tết Đoan Ngọ"),
            (15, 7) => Some("Lễ Vu Lan"),
            (15, 8) => Some("Tết Trung Thu"),
            (23, 12) => Some("Ông Công Ông Táo"),
            (d, 12) if d == lunar.month_length() => Some("Giao thừa"),
            _ => None,
        }
    };
    // Tết and the national days before Valentine's and the like.
    match (solar, lunar_holiday) {
        (Some("Lễ Tình nhân" | "Đêm Giáng sinh"), Some(l)) => Some(l),
        (Some(s), _) => Some(s),
        (None, l) => l,
    }
}

/// Whether the day is a public holiday in Vietnam (a day off): Tết Dương lịch, Tết (five
/// days around it, as the government usually sets), Giỗ Tổ, 30/4, 1/5, Quốc khánh (2/9 and the
/// day before or after it is set yearly, so 2/9 only).
pub fn is_day_off(date: NaiveDate) -> bool {
    if matches!((date.day(), date.month()), (1, 1) | (30, 4) | (1, 5) | (2, 9)) {
        return true;
    }
    let lunar = LunarDate::from_solar(date);
    if lunar.leap {
        return false;
    }
    match (lunar.day, lunar.month) {
        (1..=3, 1) | (10, 3) => true,
        (d, 12) => d == lunar.month_length(),
        _ => false,
    }
}

/// Whether the day is the 1st (mùng một) or the 15th (rằm) of a lunar month.
pub fn is_new_or_full_moon_day(lunar: LunarDate) -> bool {
    lunar.day == 1 || lunar.day == 15
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn l(day: u32, month: u32, year: i32, leap: bool) -> LunarDate {
        LunarDate { day, month, year, leap }
    }

    #[test]
    fn julian_days() {
        assert_eq!(jd_from_date(1, 1, 2000), 2451545);
        assert_eq!(jd_to_date(2451545), (1, 1, 2000));
        for jd in [2299160, 2299161, 2415021, 2460000] {
            let (d, m, y) = jd_to_date(jd);
            assert_eq!(jd_from_date(d, m, y), jd);
        }
    }

    #[test]
    fn tet() {
        // Tết Nguyên Đán, the first day of the lunar year.
        for (date, year) in [(d(2023, 1, 22), 2023), (d(2024, 2, 10), 2024), (d(2025, 1, 29), 2025),
                             (d(2026, 2, 17), 2026), (d(2027, 2, 6), 2027),
                             // Vietnam's Tết 1985 was a month before China's (UTC+7).
                             (d(1985, 1, 21), 1985)] {
            assert_eq!(LunarDate::from_solar(date), l(1, 1, year, false), "{}", date);
            assert_eq!(l(1, 1, year, false).to_solar(), Some(date));
            assert_eq!(holiday(date), Some("Tết Nguyên Đán"));
        }
        // The day before: the last day of the 12th month of the year before.
        let eve = LunarDate::from_solar(d(2026, 2, 16));
        assert_eq!((eve.month, eve.year), (12, 2025));
        assert_eq!(holiday(d(2026, 2, 16)), Some("Giao thừa"));
    }

    #[test]
    fn leap_months() {
        // 2023: a leap 2nd month (from 2023-03-22); 2025: a leap 6th month (from 2025-07-25).
        assert_eq!(LunarDate::from_solar(d(2023, 3, 22)), l(1, 2, 2023, true));
        assert_eq!(LunarDate::from_solar(d(2023, 2, 20)), l(1, 2, 2023, false));
        assert_eq!(LunarDate::from_solar(d(2025, 7, 25)), l(1, 6, 2025, true));
        assert_eq!(l(1, 6, 2025, true).to_solar(), Some(d(2025, 7, 25)));
        assert_eq!(l(1, 5, 2025, true).to_solar(), None);
        assert_eq!(l(1, 6, 2026, true).to_solar(), None);
    }

    #[test]
    fn mid_autumn_and_round_trip() {
        assert_eq!(LunarDate::from_solar(d(2025, 10, 6)), l(15, 8, 2025, false));
        assert_eq!(holiday(d(2025, 10, 6)), Some("Tết Trung Thu"));
        // Every day of 1990–2040 goes there and back.
        let mut date = d(1990, 1, 1);
        while date < d(2040, 12, 31) {
            let lunar = LunarDate::from_solar(date);
            assert!((1..=30).contains(&lunar.day) && (1..=12).contains(&lunar.month));
            assert_eq!(lunar.to_solar(), Some(date), "{} {:?}", date, lunar);
            date = date.succ_opt().unwrap();
        }
    }

    #[test]
    fn names() {
        assert_eq!(year_name(2026), "Bính Ngọ");
        assert_eq!(year_name(2025), "Ất Tỵ");
        assert_eq!(year_name(2024), "Giáp Thìn");
        // 2000-01-01 was a Mậu Ngọ day.
        assert_eq!(day_name(d(2000, 1, 1)), "Mậu Ngọ");
        assert_eq!(l(1, 1, 2026, false).month_label(), "Tháng Giêng");
        assert_eq!(l(1, 11, 2026, false).month_label(), "Tháng Mười Một");
        assert_eq!(month_cyclic_name(l(1, 1, 2026, false)), "Canh Dần");
        assert_eq!(month_span(d(2026, 12, 12)), "Tháng Mười – Mười Một · Bính Ngọ");
    }

    #[test]
    fn solar_terms() {
        assert_eq!(solar_term(d(2026, 6, 22)), "Hạ chí");
        assert_eq!(solar_term(d(2026, 12, 25)), "Đông chí");
        assert_eq!(solar_term(d(2026, 2, 10)), "Lập xuân");
        assert!(starts_solar_term(d(2026, 12, 22)) || starts_solar_term(d(2026, 12, 21)));
    }

    #[test]
    fn days_off() {
        assert!(is_day_off(d(2026, 9, 2)));
        assert!(is_day_off(d(2026, 2, 17)));
        assert!(is_day_off(d(2026, 2, 16)));
        assert!(!is_day_off(d(2026, 12, 12)));
    }
}
