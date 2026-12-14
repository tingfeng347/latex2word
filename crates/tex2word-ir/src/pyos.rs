//! Python `os.path` (POSIX) and text-file reading semantics.
//!
//! Paths flow into the IR and the report (image paths, include resolution),
//! so they are manipulated as strings exactly as `posixpath` does. Text files
//! are read like `open(path, encoding="utf-8")`: universal newlines (`\r\n`
//! and `\r` become `\n`) and a choice of decode-error handling.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `os.path.join(a, *rest)` (posixpath).
pub fn join(a: &str, rest: &[&str]) -> String {
    let mut path = a.to_string();
    for b in rest {
        if b.starts_with('/') {
            path = (*b).to_string();
        } else if path.is_empty() || path.ends_with('/') {
            path.push_str(b);
        } else {
            path.push('/');
            path.push_str(b);
        }
    }
    path
}

/// `os.path.join(a, b)`.
pub fn join2(a: &str, b: &str) -> String {
    join(a, &[b])
}

/// `os.path.dirname(p)`.
pub fn dirname(p: &str) -> String {
    let i = p.rfind('/').map_or(0, |k| k + 1);
    let head = &p[..i];
    if !head.is_empty() && !head.chars().all(|c| c == '/') {
        head.trim_end_matches('/').to_string()
    } else {
        head.to_string()
    }
}

/// `os.path.basename(p)`.
pub fn basename(p: &str) -> &str {
    &p[p.rfind('/').map_or(0, |k| k + 1)..]
}

/// `os.path.splitext(p)` -> `(root, ext)`; leading dots of a name are not an
/// extension (`.bashrc` has none).
pub fn splitext(p: &str) -> (&str, &str) {
    let sep = p.rfind('/').map_or(-1, |k| k as isize);
    let dot = p.rfind('.').map_or(-1, |k| k as isize);
    if dot > sep {
        let mut i = (sep + 1) as usize;
        let dot = dot as usize;
        while i < dot {
            if p.as_bytes()[i] != b'.' {
                return (&p[..dot], &p[dot..]);
            }
            i += 1;
        }
    }
    (p, "")
}

/// `os.path.normpath(p)`.
pub fn normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let initial = if p.starts_with("//") && !p.starts_with("///") {
        2
    } else if p.starts_with('/') {
        1
    } else {
        0
    };
    let mut comps: Vec<&str> = Vec::new();
    for c in p.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (initial == 0 && comps.is_empty()) || comps.last() == Some(&"..") {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let mut out = "/".repeat(initial);
    out.push_str(&comps.join("/"));
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

/// `os.path.abspath(p)`.
pub fn abspath(p: &str) -> String {
    if p.starts_with('/') {
        normpath(p)
    } else {
        let cwd = std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".into());
        normpath(&join2(&cwd, p))
    }
}

/// Locate a file on PATH, checking executable permissions on Unix.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    m.is_file() && m.permissions().mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                {
                    m.is_file()
                }
            })
        })
}

/// `os.path.isfile(p)`.
pub fn isfile(p: &str) -> bool {
    Path::new(p).is_file()
}

/// `os.path.isdir(p)`.
pub fn isdir(p: &str) -> bool {
    Path::new(p).is_dir()
}

/// `os.path.exists(p)`.
pub fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// How undecodable UTF-8 is handled (`errors=` of `open`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Errors {
    /// raise (Python's default)
    Strict,
    /// drop the bad bytes
    Ignore,
    /// substitute U+FFFD
    Replace,
}

/// Universal-newline translation: `\r\n` and lone `\r` become `\n`.
pub fn universal_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// Decode UTF-8 bytes with the given error handling.
pub fn decode_utf8(bytes: &[u8], errors: Errors) -> io::Result<String> {
    match errors {
        Errors::Strict => String::from_utf8(bytes.to_vec())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string())),
        Errors::Replace => Ok(String::from_utf8_lossy(bytes).into_owned()),
        Errors::Ignore => {
            let mut out = String::new();
            let mut rest = bytes;
            loop {
                match std::str::from_utf8(rest) {
                    Ok(s) => {
                        out.push_str(s);
                        return Ok(out);
                    }
                    Err(e) => {
                        let good = e.valid_up_to();
                        out.push_str(std::str::from_utf8(&rest[..good]).expect("valid prefix"));
                        let skip = e.error_len().unwrap_or(rest.len() - good);
                        rest = &rest[good + skip..];
                    }
                }
            }
        }
    }
}

/// `open(path, encoding="utf-8", errors=errors).read()`.
pub fn read_text(path: &str, errors: Errors) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(universal_newlines(&decode_utf8(&bytes, errors)?))
}

/// Supported byte encodings for LaTeX sources without a byte-order mark.
/// Legacy encodings require a declaration, never a byte-distribution guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexEncoding {
    Utf8,
    Latin1,
    Windows1252,
}

impl TexEncoding {
    fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Latin1 => "ISO-8859-1 (Latin-1)",
            Self::Windows1252 => "Windows-1252",
        }
    }
}

fn encoding_name(name: &str) -> io::Result<TexEncoding> {
    let uncommented = name
        .lines()
        .map(|line| line.split('%').next().unwrap_or(""))
        .collect::<String>();
    let normalized: String = uncommented
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ' '))
        .flat_map(char::to_lowercase)
        .collect();
    match normalized.as_str() {
        "utf8" | "utf8x" => Ok(TexEncoding::Utf8),
        "latin1" | "iso88591" => Ok(TexEncoding::Latin1),
        "ansinew" | "cp1252" | "windows1252" => Ok(TexEncoding::Windows1252),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, format!(
            "unsupported LaTeX source encoding {name:?}; supported declarations are UTF-8, latin1 and Windows-1252"
        ))),
    }
}

/// Detect active inputenc/inputencoding declarations, excluding comments and
/// verbatim examples. Main documents are inspected only up to begin{document}.
pub fn tex_source_encoding(source: &str) -> io::Result<Option<TexEncoding>> {
    fn skip_space(bytes: &[u8], pos: &mut usize) {
        while bytes.get(*pos).is_some_and(u8::is_ascii_whitespace) {
            *pos += 1;
        }
    }
    fn group<'a>(source: &'a str, pos: &mut usize, open: u8, close: u8) -> Option<&'a str> {
        let bytes = source.as_bytes();
        skip_space(bytes, pos);
        if bytes.get(*pos) != Some(&open) {
            return None;
        }
        let start = *pos + 1;
        *pos += 1;
        let mut depth = 1;
        while *pos < bytes.len() {
            if bytes[*pos] == b'\\' {
                *pos = (*pos + 2).min(bytes.len());
                continue;
            }
            if bytes[*pos] == open {
                depth += 1;
            } else if bytes[*pos] == close {
                depth -= 1;
                if depth == 0 {
                    let end = *pos;
                    *pos += 1;
                    return Some(&source[start..end]);
                }
            }
            *pos += 1;
        }
        None
    }
    let bytes = source.as_bytes();
    let mut pos = 0;
    let mut encoding = None;
    let mut brace_depth = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'%' {
            pos = source[pos..]
                .find('\n')
                .map_or(bytes.len(), |i| pos + i + 1);
            continue;
        }
        if bytes[pos] != b'\\' {
            if bytes[pos] == b'{' {
                brace_depth += 1;
            } else if bytes[pos] == b'}' {
                brace_depth = brace_depth.saturating_sub(1);
            }
            pos += 1;
            continue;
        }
        pos += 1;
        let start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_alphabetic) {
            pos += 1;
        }
        let command = &source[start..pos];
        if command.is_empty() {
            // Escaped backslashes and percent signs are not commands/comments.
            pos = (pos + 1).min(bytes.len());
            continue;
        }
        // A command appearing inside a macro definition is not an executed
        // encoding declaration. Dynamic encoding expansion is unsupported.
        if brace_depth != 0 {
            continue;
        }
        if matches!(command, "verb" | "lstinline") {
            if bytes.get(pos) == Some(&b'*') {
                pos += 1;
            }
            if command == "lstinline" {
                let _ = group(source, &mut pos, b'[', b']');
            }
            if let Some(&delim) = bytes.get(pos) {
                if !delim.is_ascii_whitespace() {
                    pos += 1;
                    pos = bytes[pos..]
                        .iter()
                        .position(|&b| b == delim || b == b'\n')
                        .map_or(bytes.len(), |i| pos + i + 1);
                }
            }
            continue;
        }
        if command == "begin" {
            if let Some(env) = group(source, &mut pos, b'{', b'}') {
                if env.trim() == "document" {
                    break;
                }
                if matches!(
                    env.trim(),
                    "verbatim" | "verbatim*" | "Verbatim" | "lstlisting" | "minted"
                ) {
                    let end = format!("\\end{{{}}}", env.trim());
                    pos = source[pos..]
                        .find(&end)
                        .map_or(bytes.len(), |i| pos + i + end.len());
                }
            }
            continue;
        }
        let declared = match command {
            "inputencoding" => group(source, &mut pos, b'{', b'}').map(str::trim),
            "usepackage" | "RequirePackage" => {
                let options = group(source, &mut pos, b'[', b']');
                let packages = group(source, &mut pos, b'{', b'}');
                match (options, packages) {
                    (Some(options), Some(packages))
                        if packages
                            .lines()
                            .map(|line| line.split('%').next().unwrap_or(""))
                            .collect::<String>()
                            .split(',')
                            .any(|p| p.trim() == "inputenc") =>
                    {
                        Some(options.trim())
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(name) = declared.filter(|s| !s.is_empty()) {
            let found = encoding_name(name)?;
            if encoding.is_some_and(|previous| previous != found) {
                return Err(io::Error::new(io::ErrorKind::InvalidData,
                    "conflicting LaTeX source encoding declarations; changing byte encoding within one source file is not supported"));
            }
            encoding = Some(found);
        }
    }
    Ok(encoding)
}

const WINDOWS_1252_C1: [u16; 32] = [
    0x20ac, 0, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017d, 0, 0, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x02dc,
    0x2122, 0x0161, 0x203a, 0x0153, 0, 0x017e, 0x0178,
];

fn decode_windows1252(bytes: &[u8], errors: Errors) -> io::Result<String> {
    let mut text = String::with_capacity(bytes.len());
    for (offset, &byte) in bytes.iter().enumerate() {
        if !(0x80..=0x9f).contains(&byte) {
            text.push(char::from(byte));
        } else if let Some(c) =
            char::from_u32(WINDOWS_1252_C1[usize::from(byte - 0x80)] as u32).filter(|&c| c != '\0')
        {
            text.push(c);
        } else {
            match errors {
                Errors::Strict => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("undefined Windows-1252 byte 0x{byte:02x} at byte {offset}"),
                    ))
                }
                Errors::Ignore => {}
                Errors::Replace => text.push(char::REPLACEMENT_CHARACTER),
            }
        }
    }
    Ok(text)
}

/// Encode decoded source for a temporary TeX file consistently with its
/// inputenc declaration. Unrepresentable characters fail, never replace.
pub fn encode_tex_source(source: &str) -> io::Result<Vec<u8>> {
    let encoding = tex_source_encoding(source)?.unwrap_or(TexEncoding::Utf8);
    if source.starts_with('\u{feff}') && encoding != TexEncoding::Utf8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "UTF-8 BOM conflicts with the declared input encoding",
        ));
    }
    if encoding == TexEncoding::Utf8 {
        return Ok(source.as_bytes().to_vec());
    }
    let mut bytes = Vec::with_capacity(source.len());
    for (offset, c) in source.char_indices() {
        let scalar = c as u32;
        let byte = match encoding {
            TexEncoding::Latin1 if scalar <= 0xff => Some(scalar as u8),
            TexEncoding::Windows1252 if scalar <= 0x7f || (0xa0..=0xff).contains(&scalar) => {
                Some(scalar as u8)
            }
            TexEncoding::Windows1252 => WINDOWS_1252_C1
                .iter()
                .position(|&code| code != 0 && u32::from(code) == scalar)
                .map(|i| i as u8 + 0x80),
            _ => None,
        };
        match byte {
            Some(byte) => bytes.push(byte),
            None => return Err(io::Error::new(io::ErrorKind::InvalidData, format!(
                "character U+{scalar:04X} at decoded source byte {offset} cannot be represented in declared {} encoding",
                encoding.name()
            ))),
        }
    }
    Ok(bytes)
}

fn decode_utf16(bytes: &[u8], little_endian: bool, errors: Errors) -> io::Result<String> {
    let mut text = String::new();
    let units = bytes.chunks_exact(2).map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    for c in char::decode_utf16(units) {
        match (c, errors) {
            (Ok(c), _) => text.push(c),
            (Err(e), Errors::Strict) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
            (Err(_), Errors::Ignore) => {}
            (Err(_), Errors::Replace) => text.push(char::REPLACEMENT_CHARACTER),
        }
    }
    if bytes.len() % 2 != 0 {
        match errors {
            Errors::Strict => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "incomplete UTF-16 code unit",
                ))
            }
            Errors::Ignore => {}
            Errors::Replace => text.push(char::REPLACEMENT_CHARACTER),
        }
    }
    Ok(text)
}

/// Read LaTeX source using a BOM or explicit inputenc declaration.
/// Undeclared sources are UTF-8, never guessed as Latin-1.
pub fn read_tex_source(path: &str, errors: Errors) -> io::Result<String> {
    read_tex_source_with_encoding(path, errors, None).map(|(text, _)| text)
}

/// Included sources inherit the including source's declared encoding unless
/// their own declaration or BOM overrides it. Returns the decoded text and
/// the encoding to inherit for further inputs. [read_text] stays UTF-8-only.
pub fn read_tex_source_with_encoding(
    path: &str,
    errors: Errors,
    inherited: Option<TexEncoding>,
) -> io::Result<(String, TexEncoding)> {
    let bytes = fs::read(path)?;
    let decode = || -> io::Result<(String, TexEncoding)> {
        if bytes.starts_with(&[0xff, 0xfe, 0, 0]) || bytes.starts_with(&[0, 0, 0xfe, 0xff]) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "UTF-32 source encoding is not supported",
            ));
        }
        if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
            let decoded = decode_utf16(&bytes[2..], bytes[0] == 0xff, errors)?;
            if tex_source_encoding(&decoded)?.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "UTF-16 BOM conflicts with the declared input encoding",
                ));
            }
            // UTF-16 is recognized only by a per-file BOM, not inherited by
            // unmarked child files. Such children retain the UTF-8 default.
            return Ok((decoded, TexEncoding::Utf8));
        }
        let bom = bytes.starts_with(&[0xef, 0xbb, 0xbf]);
        let payload = if bom { &bytes[3..] } else { &bytes[..] };
        // This lossy view inspects ASCII declarations only; it is never
        // returned as decoded source or sent to the converter.
        let declared = tex_source_encoding(&String::from_utf8_lossy(payload))?;
        if bom && declared.is_some_and(|e| e != TexEncoding::Utf8) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "UTF-8 BOM conflicts with the declared input encoding",
            ));
        }
        let encoding = if bom {
            TexEncoding::Utf8
        } else {
            declared.or(inherited).unwrap_or(TexEncoding::Utf8)
        };
        let text = match encoding {
            TexEncoding::Utf8 => decode_utf8(payload, errors),
            TexEncoding::Latin1 => Ok(payload.iter().copied().map(char::from).collect()),
            TexEncoding::Windows1252 => decode_windows1252(payload, errors),
        };
        text.map(|text| (text, encoding))
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", encoding.name())))
    };
    decode()
        .map(|(s, encoding)| (universal_newlines(&s), encoding))
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot decode LaTeX source {path:?} (encoding): {e}"),
            )
        })
}

/// `\today` -> the current date in LaTeX's default English format
/// (`Month D, YYYY`). Honours `SOURCE_DATE_EPOCH` (reproducible builds);
/// otherwise uses the current UTC date.
pub fn today_text() -> String {
    let secs = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        });
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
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
    format!("{} {}, {}", MONTHS[(m - 1) as usize], d, y)
}

/// `datetime.fromtimestamp(secs, UTC).isoformat()` for whole seconds:
/// `YYYY-MM-DDTHH:MM:SS+00:00`.
pub fn utc_isoformat(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    let t = secs.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// The current Unix time in whole seconds.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Python's `str(OSError)` for an I/O error on `path`:
/// `[Errno 2] No such file or directory: 'path'`.
pub fn os_error_str(e: &std::io::Error, path: &str) -> String {
    let repr = crate::json::py_str_repr(path);
    match e.raw_os_error() {
        Some(n) => {
            let msg = match n {
                1 => "Operation not permitted",
                2 => "No such file or directory",
                5 => "Input/output error",
                13 => "Permission denied",
                17 => "File exists",
                20 => "Not a directory",
                21 => "Is a directory",
                24 => "Too many open files",
                28 => "No space left on device",
                30 => "Read-only file system",
                36 => "File name too long",
                _ => return format!("[Errno {n}] {e}: {repr}"),
            };
            format!("[Errno {n}] {msg}: {repr}")
        }
        None => e.to_string(),
    }
}

/// Days since 1970-01-01 -> (year, month, day) in the proleptic Gregorian
/// calendar (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(20455), (2026, 1, 2));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(utc_isoformat(1767312000), "2026-01-02T00:00:00+00:00");
        assert_eq!(
            utc_isoformat(1767312000 + 3723),
            "2026-01-02T01:02:03+00:00"
        );
    }

    #[test]
    fn posixpath_semantics() {
        assert_eq!(join("a", &["b", "c"]), "a/b/c");
        assert_eq!(join("a/", &["b"]), "a/b");
        assert_eq!(join("a", &["/abs", "x"]), "/abs/x");
        assert_eq!(join("", &["b"]), "b");
        assert_eq!(dirname("a/b/c.tex"), "a/b");
        assert_eq!(dirname("c.tex"), "");
        assert_eq!(dirname("/c.tex"), "/");
        assert_eq!(dirname("a//b"), "a");
        assert_eq!(basename("a/b/c.tex"), "c.tex");
        assert_eq!(splitext("a/b.tar.gz"), ("a/b.tar", ".gz"));
        assert_eq!(splitext(".bashrc"), (".bashrc", ""));
        assert_eq!(splitext("a.d/b"), ("a.d/b", ""));
        assert_eq!(normpath("a/./b/../c"), "a/c");
        assert_eq!(normpath("../x"), "../x");
        assert_eq!(normpath("/../x"), "/x");
    }

    #[test]
    fn text_reading_semantics() {
        assert_eq!(universal_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
        assert_eq!(decode_utf8(b"a\xffb", Errors::Ignore).unwrap(), "ab");
        assert!(decode_utf8(b"a\xffb", Errors::Strict).is_err());
    }
}
