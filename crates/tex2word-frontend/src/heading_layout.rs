//! A bounded source-site scanner, before flattening and macro expansion.
//! The collector uses the same lexical contract; the converter recomputes it
//! so sidecar offsets cannot confer ownership on a macro or literal token.

pub const MARKER: &str = "texTwoWordHeadingOwner";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub start: usize,
    pub end: usize,
    pub role: String,
    pub starred: bool,
}

fn command(source: &str, pos: usize) -> (&str, usize) {
    let bytes = source.as_bytes();
    let start = pos + 1;
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_alphabetic() || bytes[end] == b'@') {
        end += 1;
    }
    if end == start && end < bytes.len() {
        end += source[end..].chars().next().unwrap().len_utf8();
    }
    (&source[start..end], end)
}

fn space(source: &str, mut pos: usize) -> usize {
    let bytes = source.as_bytes();
    while pos < bytes.len() {
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if bytes[pos] == b'%' {
            pos = source[pos..]
                .find('\n')
                .map_or(source.len(), |n| pos + n + 1);
        } else {
            break;
        }
    }
    pos
}

fn group(source: &str, mut pos: usize, open: u8, close: u8) -> Result<(&str, usize), String> {
    let bytes = source.as_bytes();
    if bytes.get(pos) != Some(&open) {
        return Err("unbalanced source heading argument".into());
    }
    let start = pos + 1;
    let mut depth = 1;
    pos += 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => {
                pos = command(source, pos).1;
            }
            b'%' => {
                pos = source[pos..]
                    .find('\n')
                    .map_or(source.len(), |n| pos + n + 1);
            }
            value if value == open => {
                depth += 1;
                pos += 1;
            }
            value if value == close => {
                depth -= 1;
                if depth == 0 {
                    return Ok((&source[start..pos], pos + 1));
                }
                pos += 1;
            }
            _ => pos += 1,
        }
    }
    Err("unbalanced source heading argument".into())
}

pub fn source_sites(source: &str) -> Result<Vec<Site>, String> {
    if source.contains(&format!("\\{MARKER}")) {
        return Err("reserved source heading marker already present".into());
    }
    let bytes = source.as_bytes();
    let (mut sites, mut pos, mut body) = (Vec::new(), 0, false);
    while pos < bytes.len() {
        if bytes[pos] == b'%' {
            pos = source[pos..]
                .find('\n')
                .map_or(source.len(), |n| pos + n + 1);
            continue;
        }
        if bytes[pos] != b'\\' {
            pos += 1;
            continue;
        }
        let start = pos;
        let (name, next) = command(source, pos);
        pos = next;
        if matches!(
            name,
            "par"
                | "newpage"
                | "clearpage"
                | "small"
                | "footnotesize"
                | "normalsize"
                | "large"
                | "Large"
                | "LARGE"
                | "huge"
                | "Huge"
                | "bfseries"
                | "mdseries"
                | "itshape"
                | "upshape"
        ) {
            continue;
        }
        if name.starts_with("if")
            || matches!(
                name,
                "else" | "fi" | "catcode" | "csname" | "endcsname" | "MakeShortVerb"
            )
        {
            return Err(
                "conditional or dynamic tokenization prevents direct heading owner proof".into(),
            );
        }
        if name == "verb" {
            if bytes.get(pos) == Some(&b'*') {
                pos += 1;
            }
            if pos < bytes.len() {
                let delimiter = source[pos..].chars().next().unwrap();
                pos = source[pos + delimiter.len_utf8()..]
                    .find(delimiter)
                    .map_or(source.len(), |n| {
                        pos + delimiter.len_utf8() + n + delimiter.len_utf8()
                    });
            }
            continue;
        }
        if matches!(name, "begin" | "end") {
            let (environment, end) = group(source, space(source, pos), b'{', b'}')?;
            pos = end;
            if environment == "document" {
                body = name == "begin";
            } else if name == "begin" {
                let close = format!("\\end{{{environment}}}");
                pos = source[pos..]
                    .find(&close)
                    .map(|n| pos + n + close.len())
                    .ok_or("unclosed environment prevents heading owner proof")?;
            }
            continue;
        }
        if matches!(
            name,
            "def"
                | "gdef"
                | "edef"
                | "xdef"
                | "newcommand"
                | "renewcommand"
                | "providecommand"
                | "DeclareRobustCommand"
                | "newenvironment"
                | "renewenvironment"
        ) {
            pos = space(source, pos);
            if bytes.get(pos) == Some(&b'*') {
                pos = space(source, pos + 1);
            }
            if bytes.get(pos) == Some(&b'\\') {
                pos = command(source, pos).1;
            } else if bytes.get(pos) == Some(&b'{') {
                pos = group(source, pos, b'{', b'}')?.1;
            }
            while pos < bytes.len() && bytes[pos] != b'{' {
                if bytes[pos] == b'[' {
                    pos = group(source, pos, b'[', b']')?.1;
                } else {
                    pos += 1;
                }
            }
            if pos < bytes.len() {
                pos = group(source, pos, b'{', b'}')?.1;
            }
            if matches!(name, "newenvironment" | "renewenvironment") {
                pos = group(source, space(source, pos), b'{', b'}')?.1;
            }
            continue;
        }
        if body && matches!(name, "section" | "subsection" | "subsubsection") {
            pos = space(source, pos);
            let starred = bytes.get(pos) == Some(&b'*');
            if starred {
                pos = space(source, pos + 1);
            }
            if bytes.get(pos) == Some(&b'[') {
                pos = space(source, group(source, pos, b'[', b']')?.1);
            }
            pos = group(source, pos, b'{', b'}')?.1;
            sites.push(Site {
                start,
                end: pos,
                role: name.into(),
                starred,
            });
            continue;
        }
        let mut arg = space(source, pos);
        if bytes.get(arg) == Some(&b'*') {
            arg = space(source, arg + 1);
        }
        while let Some(&open @ (b'[' | b'{')) = bytes.get(arg) {
            pos = group(source, arg, open, if open == b'[' { b']' } else { b'}' })?.1;
            arg = space(source, pos);
        }
    }
    Ok(sites)
}

pub fn annotate(source: &str, owners: &[(Site, String)]) -> String {
    let mut result = source.to_string();
    for (site, id) in owners.iter().rev() {
        result.insert_str(site.start, &format!("\\{MARKER}{{{id}}}"));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_titles_and_transparent_size_groups_keep_distinct_byte_sites() {
        let source = r"\documentclass{article}\begin{document}中文 Lead.\section{Same}Normal.\par{\small\section{Same}Small.\par}\section*{Same}End.\end{document}";
        let sites = source_sites(source).unwrap();
        assert_eq!(sites.len(), 3);
        assert!(sites.windows(2).all(|sites| sites[0].end < sites[1].start));
        assert_eq!(&source[sites[0].start..sites[0].end], r"\section{Same}");
        assert!(sites[2].starred);
        let owners: Vec<_> = sites
            .into_iter()
            .enumerate()
            .map(|(i, site)| (site, format!("owner{i}")))
            .collect();
        let marked = annotate(source, &owners);
        assert_eq!(marked.matches(MARKER).count(), 3);
        for i in 0..3 {
            assert!(marked.contains(&format!("\\{MARKER}{{owner{i}}}\\section")));
        }
    }

    #[test]
    fn definitions_arguments_comments_and_examples_cannot_claim_direct_ownership() {
        let source = concat!(
            r"\documentclass{article}\newcommand\indirect{\section{Macro}}",
            r"\begin{document}\newenvironment{example}{}{\section{End code}}",
            r"\textbf{\section{Argument}}\verb|\section{Literal}|",
            "\n% \\section{Comment}\n",
            r"\begin{verbatim}\section{Example}\end{verbatim}",
            r"\section{Direct}Body.\end{document}"
        );
        let sites = source_sites(source).unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(&source[sites[0].start..sites[0].end], r"\section{Direct}");
    }

    #[test]
    fn unknown_conditionals_and_reserved_markers_are_rejected() {
        assert!(
            source_sites(r"\begin{document}\ifdefined\Switch\section{One}\fi\end{document}")
                .is_err()
        );
        assert!(source_sites(r"\texTwoWordHeadingOwner{forged}\section{One}").is_err());
    }
}
