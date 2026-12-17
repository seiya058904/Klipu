#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Code,
    Json,
    Link,
    Email,
    Phone,
    Color,
    Ip,
    Uuid,
    Image,
    File,
    Folder,
    Audio,
    Video,
    Token,
}

impl Kind {
    pub const ALL: [Kind; 15] = [
        Kind::Text,
        Kind::Code,
        Kind::Json,
        Kind::Link,
        Kind::Email,
        Kind::Phone,
        Kind::Color,
        Kind::Ip,
        Kind::Uuid,
        Kind::Image,
        Kind::File,
        Kind::Folder,
        Kind::Audio,
        Kind::Video,
        Kind::Token,
    ];

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.as_str() == name)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Code => "code",
            Kind::Json => "json",
            Kind::Link => "link",
            Kind::Email => "email",
            Kind::Phone => "phone",
            Kind::Color => "color",
            Kind::Ip => "ip",
            Kind::Uuid => "uuid",
            Kind::Image => "image",
            Kind::File => "file",
            Kind::Folder => "folder",
            Kind::Audio => "audio",
            Kind::Video => "video",
            Kind::Token => "token",
        }
    }
}

pub fn classify_text(content: &str) -> Kind {
    let text = content.trim();
    if text.is_empty() {
        return Kind::Text;
    }

    if !text.contains('\n') {
        if crate::token::looks_like(text) {
            return Kind::Token;
        }
        if is_email(text) {
            return Kind::Email;
        }
        if is_url(text) {
            return Kind::Link;
        }
        if is_color(text) {
            return Kind::Color;
        }
        if is_ip(text) {
            return Kind::Ip;
        }
        if is_uuid(text) {
            return Kind::Uuid;
        }
        if is_phone(text) {
            return Kind::Phone;
        }
    }

    if is_json(text) {
        return Kind::Json;
    }
    if looks_like_code(text) {
        return Kind::Code;
    }
    Kind::Text
}

pub fn classify_file(name: &str, is_directory: bool) -> Kind {
    if is_directory {
        return Kind::Folder;
    }
    let Some((_, extension)) = name.rsplit_once('.') else {
        return Kind::File;
    };
    const AUDIO: &[&str] = &[
        "mp3", "m4a", "aac", "wav", "aiff", "aif", "flac", "ogg", "opus", "wma",
    ];
    const VIDEO: &[&str] = &[
        "mp4", "mov", "m4v", "avi", "mkv", "webm", "wmv", "mpg", "mpeg", "flv",
    ];
    const IMAGE: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "tiff", "tif", "bmp", "svg", "avif",
        "ico",
    ];
    if AUDIO.iter().any(|one| one.eq_ignore_ascii_case(extension)) {
        return Kind::Audio;
    }
    if VIDEO.iter().any(|one| one.eq_ignore_ascii_case(extension)) {
        return Kind::Video;
    }
    if IMAGE.iter().any(|one| one.eq_ignore_ascii_case(extension)) {
        return Kind::Image;
    }
    Kind::File
}

fn is_email(text: &str) -> bool {
    let Some((user, host)) = text.split_once('@') else {
        return false;
    };
    if user.is_empty() {
        return false;
    }
    let Some((label, tld)) = host.rsplit_once('.') else {
        return false;
    };
    let user_ok = user
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c));
    let host_ok = !label.is_empty()
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    let tld_ok = tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
    user_ok && host_ok && tld_ok
}

fn is_url(text: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "http://", "https://", "ftp://", "ftps://", "file://", "ssh://", "mailto:",
    ];
    if text.contains(char::is_whitespace) {
        return false;
    }
    SCHEMES.iter().any(|scheme| {
        text.len() > scheme.len()
            && text
                .get(..scheme.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

fn is_color(text: &str) -> bool {
    if let Some(hex) = text.strip_prefix('#') {
        return matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit());
    }
    let Some(without_end) = text.strip_suffix(')') else {
        return false;
    };
    if !matches!(
        without_end.as_bytes().first(),
        Some(b'r' | b'R' | b'h' | b'H')
    ) {
        return false;
    }
    for (prefix, expected) in [("rgba(", 4usize), ("rgb(", 3), ("hsla(", 4), ("hsl(", 3)] {
        if let Some(head) = without_end.get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            let inner = &without_end[prefix.len()..];
            let mut count = 0usize;
            for part in inner.split(',') {
                count += 1;
                if count > expected {
                    return false;
                }
                let value = part.trim().trim_end_matches('%');
                if value.is_empty() || value.parse::<f64>().is_err() {
                    return false;
                }
            }
            return count == expected;
        }
    }
    false
}

fn is_ip(text: &str) -> bool {
    if !(7..=15).contains(&text.len()) {
        return false;
    }
    let mut count = 0usize;
    for part in text.split('.') {
        count += 1;
        if count > 4
            || part.is_empty()
            || part.len() > 3
            || !part.bytes().all(|b| b.is_ascii_digit())
            || !part.parse::<u16>().is_ok_and(|value| value <= 255)
        {
            return false;
        }
    }
    count == 4
}

fn is_uuid(text: &str) -> bool {
    if text.len() != 36 {
        return false;
    }
    let bytes = text.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_phone(text: &str) -> bool {
    if text.len() < 7 {
        return false;
    }
    let mut digits = 0usize;
    for b in text.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
            if digits > 15 {
                return false;
            }
        } else if !matches!(b, b' ' | b'(' | b')' | b'+' | b'-' | b'.') {
            return false;
        }
    }
    digits >= 7 && (text.starts_with('+') || text.starts_with('(') || digits >= 9)
}

fn is_json(text: &str) -> bool {
    let bytes = text.as_bytes();
    let (Some(first), Some(last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    if !matches!((first, last), (b'{', b'}') | (b'[', b']')) {
        return false;
    }
    balanced(text)
}

fn balanced(text: &str) -> bool {
    let mut stack = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for b in text.bytes() {
        if in_string {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => stack.push(b),
            b'}' if stack.pop() != Some(b'{') => return false,
            b']' if stack.pop() != Some(b'[') => return false,
            _ => {}
        }
    }
    stack.is_empty() && !in_string
}

fn looks_like_code(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "fn ",
        "def ",
        "class ",
        "function ",
        "const ",
        "let ",
        "var ",
        "import ",
        "#include",
        "public ",
        "private ",
        "SELECT ",
        "INSERT ",
        "UPDATE ",
        "=> ",
        "->",
        "();",
        "{}",
        "</",
        "impl ",
        "struct ",
        "return ",
        "if (",
        "for (",
        "while (",
        "#!/",
    ];
    let mut hits = 0usize;
    for marker in MARKERS {
        if text.contains(marker) {
            hits += 1;
            if hits >= 2 {
                return true;
            }
        }
    }
    hits >= 1
        && text.contains('\n')
        && text
            .lines()
            .any(|line| line.starts_with("  ") || line.starts_with('\t'))
}

#[cfg(test)]
#[path = "kind_test.rs"]
mod tests;

#[cfg(test)]
#[path = "kind_borders_test.rs"]
mod borders;

#[cfg(test)]
#[path = "kind_redundancy_test.rs"]
mod redundancy;

#[cfg(test)]
#[path = "kind_inherited_from_2x_test.rs"]
mod inherited_from_2x;
