const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn digit_index(byte: u8) -> Option<usize> {
    DIGITS.iter().position(|&d| d == byte)
}

fn integer_length(head: u8) -> Option<usize> {
    match head {
        b'a'..=b'z' => Some((head - b'a') as usize + 2),
        b'A'..=b'Z' => Some((b'Z' - head) as usize + 2),
        _ => None,
    }
}

pub fn is_valid(key: &str) -> bool {
    let bytes = key.as_bytes();
    let Some(&head) = bytes.first() else {
        return false;
    };
    let Some(length) = integer_length(head) else {
        return false;
    };
    if bytes.len() < length || bytes[1..].iter().any(|&b| digit_index(b).is_none()) {
        return false;
    }
    if key == format!("A{}", "0".repeat(26)) {
        return false;
    }
    let fraction = &bytes[length..];
    fraction.last() != Some(&b'0')
}

fn integer_part(key: &str) -> &str {
    let length = integer_length(key.as_bytes()[0]).unwrap_or(1).min(key.len());
    &key[..length]
}

fn midpoint(a: &str, b: Option<&str>) -> String {
    if let Some(b) = b {
        let (ab, bb) = (a.as_bytes(), b.as_bytes());
        let mut n = 0;
        while n < bb.len() && ab.get(n).copied().unwrap_or(b'0') == bb[n] {
            n += 1;
        }
        if n > 0 {
            let rest_a = if n <= a.len() { &a[n..] } else { "" };
            return format!("{}{}", &b[..n], midpoint(rest_a, Some(&b[n..])));
        }
    }
    let digit_a = a.as_bytes().first().and_then(|&c| digit_index(c)).unwrap_or(0);
    let digit_b = b
        .and_then(|b| b.as_bytes().first().and_then(|&c| digit_index(c)))
        .unwrap_or(DIGITS.len());
    if digit_b - digit_a > 1 {
        let mid = ((digit_a + digit_b) as f64 * 0.5).round() as usize;
        (DIGITS[mid] as char).to_string()
    } else if let Some(b) = b.filter(|b| b.len() > 1) {
        b[..1].to_string()
    } else {
        let rest = if a.is_empty() { "" } else { &a[1..] };
        format!("{}{}", DIGITS[digit_a] as char, midpoint(rest, None))
    }
}

fn increment_integer(x: &str) -> Option<String> {
    let bytes = x.as_bytes();
    let head = bytes[0];
    let mut digits: Vec<u8> = bytes[1..].to_vec();
    let mut carry = true;
    for i in (0..digits.len()).rev() {
        if !carry {
            break;
        }
        let d = digit_index(digits[i]).unwrap_or(0) + 1;
        if d == DIGITS.len() {
            digits[i] = DIGITS[0];
        } else {
            digits[i] = DIGITS[d];
            carry = false;
        }
    }
    if carry {
        if head == b'Z' {
            return Some("a0".to_string());
        }
        if head == b'z' {
            return None;
        }
        let next = head + 1;
        if next > b'a' {
            digits.push(DIGITS[0]);
        } else {
            digits.pop();
        }
        let mut out = vec![next];
        out.extend(digits);
        return String::from_utf8(out).ok();
    }
    let mut out = vec![head];
    out.extend(digits);
    String::from_utf8(out).ok()
}

fn decrement_integer(x: &str) -> Option<String> {
    let bytes = x.as_bytes();
    let head = bytes[0];
    let mut digits: Vec<u8> = bytes[1..].to_vec();
    let last = DIGITS[DIGITS.len() - 1];
    let mut borrow = true;
    for i in (0..digits.len()).rev() {
        if !borrow {
            break;
        }
        match digit_index(digits[i]).unwrap_or(0) {
            0 => digits[i] = last,
            d => {
                digits[i] = DIGITS[d - 1];
                borrow = false;
            }
        }
    }
    if borrow {
        if head == b'a' {
            return Some(format!("Z{}", last as char));
        }
        if head == b'A' {
            return None;
        }
        let previous = head - 1;
        if previous < b'Z' {
            digits.push(last);
        } else {
            digits.pop();
        }
        let mut out = vec![previous];
        out.extend(digits);
        return String::from_utf8(out).ok();
    }
    let mut out = vec![head];
    out.extend(digits);
    String::from_utf8(out).ok()
}

pub fn key_between(a: Option<&str>, b: Option<&str>) -> String {
    let a = a.filter(|k| is_valid(k));
    let b = b.filter(|k| is_valid(k)).filter(|b| a.is_none_or(|a| a < *b));
    match (a, b) {
        (None, None) => "a0".to_string(),
        (None, Some(b)) => {
            let ib = integer_part(b);
            let fb = &b[ib.len()..];
            if ib == format!("A{}", "0".repeat(26)) {
                return format!("{ib}{}", midpoint("", Some(fb)));
            }
            if ib < b {
                return ib.to_string();
            }
            decrement_integer(ib).unwrap_or_else(|| format!("{ib}{}", midpoint("", Some(fb))))
        }
        (Some(a), None) => {
            let ia = integer_part(a);
            let fa = &a[ia.len()..];
            increment_integer(ia).unwrap_or_else(|| format!("{ia}{}", midpoint(fa, None)))
        }
        (Some(a), Some(b)) => {
            let ia = integer_part(a);
            let fa = &a[ia.len()..];
            let ib = integer_part(b);
            let fb = &b[ib.len()..];
            if ia == ib {
                return format!("{ia}{}", midpoint(fa, Some(fb)));
            }
            match increment_integer(ia) {
                Some(next) if next.as_str() < b => next,
                _ => format!("{ia}{}", midpoint(fa, None)),
            }
        }
    }
}

pub fn repair(indices: &mut [Option<String>]) {
    let mut previous: Option<String> = None;
    for i in 0..indices.len() {
        let current_ok = indices[i]
            .as_deref()
            .is_some_and(|k| is_valid(k) && previous.as_deref().is_none_or(|p| p < k));
        if !current_ok {
            let upper = indices[i + 1..]
                .iter()
                .flatten()
                .find(|k| is_valid(k) && previous.as_deref().is_none_or(|p| p < k.as_str()))
                .cloned();
            indices[i] = Some(key_between(previous.as_deref(), upper.as_deref()));
        }
        previous = indices[i].clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence() {
        assert_eq!(key_between(None, None), "a0");
        assert_eq!(key_between(Some("a0"), None), "a1");
        assert_eq!(key_between(Some("az"), None), "b00");
        assert_eq!(key_between(None, Some("a0")), "Zz");
        assert_eq!(key_between(Some("a0"), Some("a1")), "a0V");
        assert_eq!(key_between(Some("a1"), Some("a2")), "a1V");
    }

    #[test]
    fn repair_keeps_valid_and_fills_gaps() {
        let mut keys = vec![
            Some("a0".to_string()),
            None,
            Some("a1".to_string()),
            Some("a0".to_string()),
            None,
        ];
        repair(&mut keys);
        assert_eq!(keys[0].as_deref(), Some("a0"));
        assert_eq!(keys[2].as_deref(), Some("a1"));
        for pair in keys.windows(2) {
            assert!(pair[0].as_deref().unwrap() < pair[1].as_deref().unwrap());
        }
    }
}
