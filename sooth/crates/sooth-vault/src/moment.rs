use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

fn ordinal(day: u32) -> String {
    let suffix = match (day % 10, day % 100) {
        (1, n) if n != 11 => "st",
        (2, n) if n != 12 => "nd",
        (3, n) if n != 13 => "rd",
        _ => "th",
    };
    format!("{day}{suffix}")
}

const TOKENS: [&str; 30] = [
    "YYYY", "YY", "MMMM", "MMM", "MM", "Mo", "M", "DDDD", "DDD", "Do", "DD", "D", "dddd", "ddd", "dd", "d", "HH", "H",
    "hh", "h", "mm", "m", "ss", "s", "A", "a", "ww", "w", "X", "x",
];

pub fn format(datetime: NaiveDateTime, pattern: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close) = chars[i + 1..].iter().position(|c| *c == ']')
        {
            out.extend(&chars[i + 1..i + 1 + close]);
            i += close + 2;
            continue;
        }
        let rest: String = chars[i..].iter().collect();
        let token = TOKENS.iter().find(|t| rest.starts_with(**t));
        let Some(token) = token else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let date = datetime.date();
        let hour12 = match datetime.hour() % 12 {
            0 => 12,
            h => h,
        };
        let value = match *token {
            "YYYY" => format!("{:04}", date.year()),
            "YY" => format!("{:02}", date.year() % 100),
            "MMMM" => MONTHS[date.month0() as usize].to_string(),
            "MMM" => MONTHS[date.month0() as usize][..3].to_string(),
            "MM" => format!("{:02}", date.month()),
            "Mo" => ordinal(date.month()),
            "M" => date.month().to_string(),
            "DDDD" => format!("{:03}", date.ordinal()),
            "DDD" => date.ordinal().to_string(),
            "Do" => ordinal(date.day()),
            "DD" => format!("{:02}", date.day()),
            "D" => date.day().to_string(),
            "dddd" => WEEKDAYS[date.weekday().num_days_from_monday() as usize].to_string(),
            "ddd" => WEEKDAYS[date.weekday().num_days_from_monday() as usize][..3].to_string(),
            "dd" => WEEKDAYS[date.weekday().num_days_from_monday() as usize][..2].to_string(),
            "d" => date.weekday().num_days_from_sunday().to_string(),
            "HH" => format!("{:02}", datetime.hour()),
            "H" => datetime.hour().to_string(),
            "hh" => format!("{hour12:02}"),
            "h" => hour12.to_string(),
            "mm" => format!("{:02}", datetime.minute()),
            "m" => datetime.minute().to_string(),
            "ss" => format!("{:02}", datetime.second()),
            "s" => datetime.second().to_string(),
            "A" => if datetime.hour() < 12 { "AM" } else { "PM" }.to_string(),
            "a" => if datetime.hour() < 12 { "am" } else { "pm" }.to_string(),
            "ww" => format!("{:02}", date.iso_week().week()),
            "w" => date.iso_week().week().to_string(),
            "X" => datetime.and_utc().timestamp().to_string(),
            "x" => datetime.and_utc().timestamp_millis().to_string(),
            _ => String::new(),
        };
        out.push_str(&value);
        i += token.chars().count();
    }
    out
}

pub fn format_date(date: NaiveDate, pattern: &str) -> String {
    format(date.and_hms_opt(0, 0, 0).expect("midnight"), pattern)
}

pub fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

pub fn parse_date(text: &str, pattern: &str) -> Option<NaiveDate> {
    let date_only: String = pattern.rsplit('/').next().unwrap_or(pattern).to_string();
    let name = text.rsplit('/').next().unwrap_or(text);
    let mut year = None;
    let mut month = None;
    let mut day = None;
    let pattern_chars: Vec<char> = date_only.chars().collect();
    let text_chars: Vec<char> = name.chars().collect();
    let (mut p, mut t) = (0, 0);
    while p < pattern_chars.len() {
        let rest: String = pattern_chars[p..].iter().collect();
        let take_digits = |t: &mut usize, count: usize| -> Option<u32> {
            if *t + count > text_chars.len() {
                return None;
            }
            let slice: String = text_chars[*t..*t + count].iter().collect();
            *t += count;
            slice.parse().ok()
        };
        if rest.starts_with("YYYY") {
            year = take_digits(&mut t, 4);
            p += 4;
        } else if rest.starts_with("MM") {
            month = take_digits(&mut t, 2);
            p += 2;
        } else if rest.starts_with("DD") {
            day = take_digits(&mut t, 2);
            p += 2;
        } else if rest.starts_with("ddd") || rest.starts_with("MMM") {
            return None;
        } else {
            if t >= text_chars.len() || text_chars[t] != pattern_chars[p] {
                return None;
            }
            p += 1;
            t += 1;
        }
    }
    NaiveDate::from_ymd_opt(year? as i32, month?, day?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_common_patterns() {
        let dt = NaiveDate::from_ymd_opt(2026, 11, 3)
            .unwrap()
            .and_hms_opt(14, 5, 9)
            .unwrap();
        assert_eq!(format(dt, "YYYY-MM-DD HH.mm.ss"), "2026-11-03 14.05.09");
        assert_eq!(format(dt, "YYYYMMDDHHmmss"), "20261103140509");
        assert_eq!(format(dt, "dddd, MMMM Do [de] YYYY"), "Tuesday, November 3rd de 2026");
        assert_eq!(format(dt, "h:mm A"), "2:05 PM");
    }

    #[test]
    fn parses_daily_note_names() {
        assert_eq!(
            parse_date("2026-11-03", "YYYY-MM-DD"),
            NaiveDate::from_ymd_opt(2026, 11, 3)
        );
        assert_eq!(parse_date("notes", "YYYY-MM-DD"), None);
    }
}
