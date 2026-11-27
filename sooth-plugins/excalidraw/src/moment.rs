use chrono::{DateTime, Datelike, Local, Timelike};

type Render = Box<dyn Fn(&DateTime<Local>) -> String>;

pub fn format(pattern: &str, time: &DateTime<Local>) -> String {
    let tokens: [(&str, Render); 18] = [
        ("YYYY", Box::new(|t| format!("{:04}", t.year()))),
        ("YY", Box::new(|t| format!("{:02}", t.year() % 100))),
        ("MMMM", Box::new(|t| t.format("%B").to_string())),
        ("MMM", Box::new(|t| t.format("%b").to_string())),
        ("MM", Box::new(|t| format!("{:02}", t.month()))),
        ("M", Box::new(|t| t.month().to_string())),
        ("DD", Box::new(|t| format!("{:02}", t.day()))),
        ("D", Box::new(|t| t.day().to_string())),
        ("dddd", Box::new(|t| t.format("%A").to_string())),
        ("ddd", Box::new(|t| t.format("%a").to_string())),
        ("HH", Box::new(|t| format!("{:02}", t.hour()))),
        ("H", Box::new(|t| t.hour().to_string())),
        ("hh", Box::new(|t| format!("{:02}", t.hour12().1))),
        ("h", Box::new(|t| t.hour12().1.to_string())),
        ("mm", Box::new(|t| format!("{:02}", t.minute()))),
        ("ss", Box::new(|t| format!("{:02}", t.second()))),
        ("SSS", Box::new(|t| format!("{:03}", t.timestamp_subsec_millis()))),
        ("A", Box::new(|t| if t.hour12().0 { "PM".into() } else { "AM".into() })),
    ];
    let mut out = String::new();
    let mut rest = pattern;
    'outer: while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix('[')
            && let Some(end) = stripped.find(']')
        {
            out.push_str(&stripped[..end]);
            rest = &stripped[end + 1..];
            continue;
        }
        for (token, render) in &tokens {
            if let Some(stripped) = rest.strip_prefix(token) {
                out.push_str(&render(time));
                rest = stripped;
                continue 'outer;
            }
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            out.push(c);
        }
        rest = chars.as_str();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn excalidraw_default() {
        let time = Local.with_ymd_and_hms(2026, 11, 26, 9, 5, 7).unwrap();
        assert_eq!(format("YYYY-MM-DD HH.mm.ss", &time), "2026-11-26 09.05.07");
        assert_eq!(format("[Desenho] YYYYMMDD", &time), "Desenho 20261126");
    }
}
