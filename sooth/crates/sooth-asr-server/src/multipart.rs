pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub data: Vec<u8>,
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let last_start = haystack.len() - needle.len();
    let mut i = from;
    while i <= last_start {
        if haystack[i] == first && &haystack[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn header_param(header: &str, key: &str) -> Option<String> {
    header.split(';').map(str::trim).find_map(|piece| {
        let (k, v) = piece.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().trim_matches('"').to_string())
    })
}

pub fn parse(content_type: &str, body: &[u8]) -> Option<Vec<Part>> {
    if !content_type.to_lowercase().starts_with("multipart/form-data") {
        return None;
    }
    let boundary = header_param(content_type, "boundary")?;
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut cursor = find(body, &delimiter, 0)? + delimiter.len();
    loop {
        if body.get(cursor..cursor + 2) == Some(b"--") {
            break;
        }
        if body.get(cursor..cursor + 2) == Some(b"\r\n") {
            cursor += 2;
        }
        let header_end = find(body, b"\r\n\r\n", cursor)?;
        let headers = String::from_utf8_lossy(&body[cursor..header_end]).to_string();
        let data_start = header_end + 4;
        let mut separator = b"\r\n".to_vec();
        separator.extend_from_slice(&delimiter);
        let data_end = find(body, &separator, data_start)?;
        let disposition = headers
            .lines()
            .find(|l| l.to_lowercase().starts_with("content-disposition"))
            .unwrap_or_default()
            .to_string();
        if let Some(name) = header_param(&disposition, "name") {
            parts.push(Part {
                name,
                filename: header_param(&disposition, "filename"),
                data: body[data_start..data_end].to_vec(),
            });
        }
        cursor = data_end + separator.len();
        if cursor >= body.len() {
            break;
        }
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_file_and_fields() {
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\npt\r\n--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.ogg\"\r\nContent-Type: application/octet-stream\r\n\r\n\x00\x01\r\n\x02\r\n--XyZ--\r\n";
        let parts = parse("multipart/form-data; boundary=XyZ", body).expect("parsed");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "language");
        assert_eq!(parts[0].data, b"pt");
        assert_eq!(parts[1].filename.as_deref(), Some("a.ogg"));
        assert_eq!(parts[1].data, b"\x00\x01\r\n\x02");
    }
}
