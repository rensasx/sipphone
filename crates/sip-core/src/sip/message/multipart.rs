//! Bodies of several parts (RFC 2046 section 5.1).

pub(in crate::sip) struct Part {
    pub content_type: String,
    pub id: Option<String>,
    pub body: String,
}

/// Whether the media type is `wanted`, whatever its parameters.
pub(in crate::sip) fn is_type(content_type: &str, wanted: &str) -> bool {
    let given = content_type.split(';').next().unwrap_or_default();
    given.trim().eq_ignore_ascii_case(wanted)
}

/// A parameter of a `Content-Type` value, without its quotes; an empty one counts as missing.
pub(in crate::sip) fn parameter(content_type: &str, name: &str) -> Option<String> {
    let mut quoted = false;
    let parameters = content_type.split(|c| {
        quoted ^= c == '"';
        c == ';' && !quoted
    });
    let (_, value) = parameters
        .skip(1)
        .filter_map(|parameter| parameter.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))?;
    let value = value.trim().trim_matches('"').trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// A `Content-ID` without its angle brackets.
pub(in crate::sip) fn bare_id(id: &str) -> String {
    let id = id.trim();
    id.strip_prefix('<')
        .and_then(|id| id.strip_suffix('>'))
        .unwrap_or(id)
        .to_owned()
}

/// The parts of a body of this type; `None` when the type names no boundary.
pub(in crate::sip) fn parts_of(content_type: &str, body: &str) -> Option<Vec<Part>> {
    Some(split_parts(body, &parameter(content_type, "boundary")?))
}

/// Cuts a multipart body at its boundary lines (RFC 2046 section 5.1.1).
fn split_parts(body: &str, boundary: &str) -> Vec<Part> {
    let delimiter = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut current: Option<String> = None;
    for line in body.split_inclusive('\n') {
        let Some(after) = line.trim_end().strip_prefix(&delimiter) else {
            if let Some(part) = &mut current {
                part.push_str(line);
            }
            continue;
        };
        if !matches!(after, "" | "--") {
            // Another boundary that begins alike, as a list inside the list may have.
            if let Some(part) = &mut current {
                part.push_str(line);
            }
            continue;
        }
        parts.extend(current.take().as_deref().and_then(read_part));
        if after == "--" {
            return parts;
        }
        current = Some(String::new());
    }
    // Without the closing line the last part may be cut short: it does not count.
    parts
}

fn read_part(part: &str) -> Option<Part> {
    let (headers, body) = part
        .split_once("\r\n\r\n")
        .or_else(|| part.split_once("\n\n"))?;
    let header = |wanted: &str| {
        // A header may go on in the next line, which then starts with a space.
        let unfolded = headers.replace("\r\n", "\n").replace("\n ", " ");
        let unfolded = unfolded.replace("\n\t", " ");
        unfolded.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case(wanted)
                .then(|| value.trim().to_owned())
        })
    };
    Some(Part {
        content_type: header("Content-Type")?,
        id: header("Content-ID").map(|id| bare_id(&id)),
        body: body.trim_end_matches(['\r', '\n']).to_owned(),
    })
}
