//! The fixed-name subset of LaTeX package options used by local styles.

use crate::macros::read_balanced;
use tex2word_ir::re::Regex;

fn group(source: &str, position: usize) -> Option<(&str, usize)> {
    let tail = &source[position..];
    let start = position + tail.len() - tail.trim_start().len();
    if source.as_bytes().get(start) != Some(&b'{') {
        return None;
    }
    let (body, end) = read_balanced(source, start);
    (source.as_bytes().get(end.checked_sub(1)?) == Some(&b'}')).then_some((body, end))
}

/// Remove declarations and place the chosen bodies at ProcessOptions.
/// Wildcard handlers, dynamic option names and unknown supplied options
/// cannot establish a reliable switch context and return None.
pub(crate) fn apply(source: &str, supplied: &str) -> Option<String> {
    let tokens = Regex::new(r"\\(DeclareOption|ExecuteOptions|ProcessOptions)(?![A-Za-z@])\*?");
    let options: Vec<_> = supplied
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut declarations: Vec<(&str, &str)> = Vec::new();
    let mut out = String::new();
    let mut cursor = 0;
    while let Some(token) = tokens.search_from(source, cursor) {
        out.push_str(&source[cursor..token.start()]);
        cursor = token.end();
        match token.group_str(1) {
            "DeclareOption" => {
                if token.as_str().ends_with('*') {
                    return None;
                }
                let (name, end) = group(source, cursor)?;
                let (body, end) = group(source, end)?;
                if name.contains(['\\', '#']) || name.len() > 128 {
                    return None;
                }
                declarations.push((name.trim(), body));
                if declarations.len() > 256 {
                    return None;
                }
                cursor = end;
            }
            "ExecuteOptions" => {
                let (defaults, end) = group(source, cursor)?;
                for name in defaults.split(',').map(str::trim) {
                    let (_, body) = declarations
                        .iter()
                        .find(|(declared, _)| *declared == name)?;
                    out.push_str(body);
                    out.push(' ');
                }
                cursor = end;
            }
            "ProcessOptions" => {
                if options
                    .iter()
                    .any(|name| !declarations.iter().any(|(declared, _)| name == declared))
                {
                    return None;
                }
                if token.as_str().ends_with('*') {
                    for name in &options {
                        out.push_str(
                            declarations
                                .iter()
                                .find(|(declared, _)| name == declared)?
                                .1,
                        );
                        out.push(' ');
                    }
                } else {
                    for (name, body) in &declarations {
                        if options.contains(name) {
                            out.push_str(body);
                            out.push(' ');
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    out.push_str(&source[cursor..]);
    Some(out)
}
