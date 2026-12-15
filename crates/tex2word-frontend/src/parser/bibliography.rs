//! Independent BibTeX units. Scope boundaries come from explicit bibunit
//! environments or a recognized local thuthesis appendix hook, never from
//! the mere presence of an appendix heading.

use std::io;
use std::path::{Path, PathBuf};

use tex2word_bib::{bbl, bibtex, render};
use tex2word_ir::{walk, CSLItem, Cite, ConversionReport, Dict, Document, Inline, Value};

use super::builder::Builder;

/// Apply exactly the BBL cleaner's whitespace/punctuation normalization to
/// text leaves, without flattening the existing Inline formatting tree.
fn normalize_formatted(inlines: &mut Vec<Inline>, bbl: bool) {
    fn whitespace(inlines: &mut [Inline], previous_space: &mut bool) {
        for inline in inlines {
            if let Inline::Text(text) = inline {
                text.value = text
                    .value
                    .chars()
                    .filter_map(|ch| {
                        let space = ch.is_whitespace();
                        let keep = !space || !*previous_space;
                        *previous_space = space;
                        keep.then_some(if space { ' ' } else { ch })
                    })
                    .collect();
            } else if let Some(children) = inline.inlines_mut() {
                whitespace(children, previous_space);
            }
        }
    }
    fn clip(inlines: &mut [Inline], start: usize, end: usize, cursor: &mut usize) {
        for inline in inlines {
            if let Inline::Text(text) = inline {
                let length = text.value.len();
                let first = start.saturating_sub(*cursor).min(length);
                let last = end.saturating_sub(*cursor).min(length).max(first);
                text.value = text.value[first..last].to_string();
                *cursor += length;
            } else if let Some(children) = inline.inlines_mut() {
                clip(children, start, end, cursor);
            }
        }
    }
    whitespace(inlines, &mut false);
    let Some(text) = render::formatted_inlines_text(inlines) else {
        return;
    };
    let trim = |ch| ch == ' ' || (bbl && matches!(ch, '.' | ','));
    let start = text.len() - text.trim_start_matches(trim).len();
    let end = text.trim_end_matches(trim).len().max(start);
    clip(inlines, start, end, &mut 0);
    if bbl && !text.trim().is_empty() {
        inlines.push(Inline::text("."));
    }
}

pub(crate) fn keep_formatted(
    mut inlines: Vec<Inline>,
    item: &CSLItem,
    bbl: bool,
) -> Option<Vec<Inline>> {
    render::formatted_inlines_text(&inlines)?;
    let reference = render::format_reference(item);
    // A terminal REVTeX Stop can leave a question mark or no punctuation.
    // Adding a period in that case would discard an otherwise exact style tree.
    normalize_formatted(&mut inlines, bbl && reference.ends_with('.'));
    (render::formatted_inlines_text(&inlines).as_deref() == Some(reference.as_str()))
        .then_some(inlines)
}

/// Reuse the normal frontend's inline semantics in an isolated builder. An
/// unsafe fragment cannot mutate the document's labels, footnotes or state.
pub(crate) fn hydrate_formatted(items: &mut Dict<CSLItem>, builder: &mut Builder) {
    for item in items.values().cloned().collect::<Vec<_>>() {
        let mut item = item;
        let Some(Value::Str(markup)) = item.csl_fields.remove("_formatted_latex") else {
            continue;
        };
        let mut fragment = Builder::new(ConversionReport::default());
        fragment.ctx = builder.ctx.clone();
        fragment.colors = builder.colors.clone();
        fragment.char_default_fonts = builder.char_default_fonts;
        fragment.units_quantity_syntax = builder.units_quantity_syntax;
        let inlines = fragment.fragment_inlines(&markup);
        let formatted =
            keep_formatted(inlines, &item, true).filter(|_| fragment.report.warnings().is_empty());
        if formatted.is_none() {
            builder.report.warn(r"\bibliography", format!(
                "entry '{}': native inline formatting could not be preserved safely; the authoritative plain reference was retained",
                item.id,
            ));
        }
        item.formatted_inlines = formatted.filter(|inlines| {
            inlines
                .iter()
                .any(|inline| !matches!(inline, Inline::Text(_)))
        });
        items.insert(item.id.clone(), item);
    }
}

pub(crate) fn unit_is_started(nodes: &[tex2word_latexwalker::Node]) -> bool {
    nodes.iter().any(|node| {
        if node.environmentname().is_some_and(|name| {
            matches!(
                name,
                "verbatim" | "Verbatim" | "lstlisting" | "minted" | "comment" | "bibunit"
            )
        }) {
            return false;
        }
        node.macroname().is_some_and(|name| {
            super::helpers::cite_mode(name).is_some()
                || matches!(name, "nocite" | "putbib" | "bibliography")
        }) || node.nodelist().is_some_and(unit_is_started)
            || super::helpers::argnlist(node)
                .iter()
                .flatten()
                .any(|argument| argument.nodelist().is_some_and(unit_is_started))
    })
}

#[derive(Default)]
pub(crate) struct Scope {
    pub id: String,
    pub label_prefix: Option<String>,
    pub files: Vec<String>,
    pub style: String,
    pub nocite_keys: Vec<String>,
    pub inline_items: Dict<CSLItem>,
}

pub(crate) fn appendix_letter(mut number: usize) -> String {
    let mut letters = Vec::new();
    while number > 0 {
        number -= 1;
        letters.push((b'a' + (number % 26) as u8) as char);
        number /= 26;
    }
    letters.into_iter().rev().collect()
}

pub(crate) fn configure(source: &str, base_dir: &str, builder: &mut Builder) {
    if builder.doc_class != "thuthesis"
        || source.contains("{biblatex}")
        || source.contains("{apacite}")
    {
        return;
    }
    let Ok(class) = std::fs::read_to_string(Path::new(base_dir).join("thuthesis.cls")) else {
        return;
    };
    let class = crate::preprocess::strip_comments(&class);
    let compact: String = class.split_whitespace().collect();
    let recognized = [
        r"\g@addto@macro\appendix{",
        r"\renewcommand\@bibunitname{\jobname-appendix-\@alph\c@chapter}",
        r"\bibliographyunit[\chapter]",
        r"\providecommand\printbibliography{\putbib\relax}",
    ]
    .iter()
    .all(|part| compact.contains(part));
    if !recognized {
        return;
    }
    builder.appendix_bibunits = true;
    let degree = tex2word_ir::re::Regex::new(r"\bdegree\s*=\s*(bachelor|master|doctor|postdoc)\b");
    let degree = degree.find_iter(source);
    builder.appendix_bib_prefix = degree
        .last()
        .is_none_or(|choice| matches!(choice.group_str(1), "master" | "doctor"));
}

fn read_bbl(path: &Path) -> io::Result<Dict<CSLItem>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(bbl::parse_bbl_with_formatting(&text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Dict::new()),
        Err(error) => Err(error),
    }
}

fn read_bib_files(
    files: &[String],
    base_dir: &str,
    builder: &mut Builder,
) -> io::Result<Dict<CSLItem>> {
    let mut result = Dict::new();
    for name in files {
        let path = Path::new(base_dir).join(name);
        let path = if path.is_file() {
            path
        } else {
            path.with_extension("bib")
        };
        if !path.is_file() {
            builder.report.warn(
                "\\bibliography",
                format!("bibliography file not found: {name}"),
            );
            continue;
        }
        for (key, item) in bibtex::parse_bibtex(&std::fs::read_to_string(path)?) {
            result.insert(key, item);
        }
    }
    Ok(result)
}

fn main_bbl(base_dir: &str, scopes: &[Scope]) -> io::Result<Option<PathBuf>> {
    let dir = if base_dir.is_empty() {
        Path::new(".")
    } else {
        Path::new(base_dir)
    };
    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with(".bbl") || !path.is_file() {
            continue;
        }
        let local = scopes.iter().any(|scope| {
            if scope.id.starts_with("appendix-") {
                name.ends_with(&format!("-{}.bbl", scope.id))
            } else {
                name == format!("{}.bbl", scope.id)
            }
        });
        if !local {
            candidates.push(path);
        }
    }
    if candidates.len() > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "ambiguous bibliography: multiple unscoped .bbl files beside main: {candidates:?}"
            ),
        ));
    }
    Ok(candidates.pop())
}

pub(crate) fn numeric_metadata(items: &mut Dict<CSLItem>, prefix: Option<&str>) {
    for item in items.values().cloned().collect::<Vec<_>>() {
        let mut item = item;
        // natbib author(year) labels remain available for citeauthor/year,
        // but a numeric bibliography must print its numeric marker.
        if item.csl_fields.contains_key("_author_label") {
            item.csl_fields.remove("_label");
        }
        if let Some(prefix) = prefix {
            if let Some(order) = item.csl_fields.get("_order") {
                item.csl_fields
                    .insert("_label", Value::Str(format!("{prefix}{}", order.py_str())));
            }
        }
        items.insert(item.id.clone(), item);
    }
}

/// acmart's default `acmnumeric` selects natbib `sort&compress`. Work on
/// resolved BBL numbers only: even a missing key can look like a number.
fn acm_numeric_marker(cite: &Cite, biblio: &render::Biblio) -> Option<String> {
    if cite.keys.len() < 2 || !matches!(cite.mode.as_str(), "paren" | "bare" | "num") {
        return None;
    }
    let mut numbers = cite
        .keys
        .iter()
        .map(|key| biblio.numbers.get(key).copied())
        .collect::<Option<Vec<_>>>()?;
    numbers.sort_unstable();
    let mut parts = Vec::new();
    for run in numbers.chunk_by(|a, b| a + 1 == *b) {
        match run {
            [first, _, .., last] => parts.push(format!("{first}–{last}")),
            _ => parts.extend(run.iter().map(i64::to_string)),
        }
    }
    let mut marker = parts.join(", ");
    if cite.mode == "num" {
        return Some(marker);
    }
    if let Some(pre) = &cite.prefix {
        marker = format!("{pre} {marker}");
    }
    if let Some(post) = &cite.suffix {
        marker = format!("{marker}, {post}");
    }
    if cite.mode == "paren" {
        marker = format!("[{marker}]");
    }
    Some(marker)
}

/// Keep all original keys in source order for citation fields and LaTeX readback.
pub(super) fn format_acm_citations(doc: &mut Document, biblio: &render::Biblio) {
    let format = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            if let Inline::Cite(cite) = inline {
                if let Some(marker) = acm_numeric_marker(cite, biblio) {
                    cite.rendered = Some(marker);
                }
            }
        }
    };
    walk::meta_inline_lists_mut(&mut doc.meta, format);
    walk::inline_lists_mut(&mut doc.blocks, format);
}

pub(crate) fn selected_style(
    items: &Dict<CSLItem>,
    style: &str,
    explicit: bool,
    from_bbl: bool,
) -> String {
    // The formatted BBL remains authoritative for ordinary .bst names. A
    // declaration such as `plain` must not discard its author-year labels.
    // Only a semantic citation-mode override (including thuthesis's numeric
    // mode, whose BBL also stores natbib author metadata) supersedes them.
    let citation_mode = matches!(
        style,
        "numeric" | "author-year" | "thuthesis-numeric" | "thuthesis-author-year"
    );
    if items.is_empty() || (explicit && (!from_bbl || citation_mode)) {
        render::style_family(style)
    } else {
        bbl::bbl_style(items)
    }
}

pub(crate) fn resolve_scopes(
    doc: &mut Document,
    builder: &mut Builder,
    base_dir: &str,
    csl_path: Option<&str>,
) -> io::Result<()> {
    let main_path = main_bbl(base_dir, &builder.bib_scopes)?;
    let mut items = main_path
        .as_deref()
        .map(read_bbl)
        .transpose()?
        .unwrap_or_default();
    let from_bbl = !items.is_empty();
    hydrate_formatted(&mut items, builder);
    if !from_bbl {
        items = read_bib_files(&builder.bib_files.clone(), base_dir, builder)?;
    }
    for (key, item) in builder.thebib_items.iter() {
        items.insert(key.clone(), item.clone());
    }
    let explicit_style =
        builder.bibstyle_set || matches!(builder.bib_style.as_str(), "numeric" | "author-year");
    let style = selected_style(&items, &builder.bib_style, explicit_style, from_bbl);
    if style == "numeric" {
        numeric_metadata(&mut items, None);
    }
    let mut nocite = builder.nocite_keys.clone();
    if from_bbl {
        nocite.push("*".into());
    }
    render::resolve_citations_in_scope(
        doc,
        &items,
        &style,
        &mut builder.report,
        csl_path,
        &nocite,
        Some(""),
    );
    if from_bbl {
        builder
            .report
            .info("\\bibliography", "used the .bbl (formatted .bst output)");
    }

    for index in 0..builder.bib_scopes.len() {
        let scope = &builder.bib_scopes[index];
        let id = scope.id.clone();
        let path = if id.starts_with("appendix-") {
            main_path
                .as_ref()
                .and_then(|path| path.file_stem())
                .map(|stem| {
                    Path::new(base_dir).join(format!("{}-{id}.bbl", stem.to_string_lossy()))
                })
        } else {
            Some(Path::new(base_dir).join(format!("{id}.bbl")))
        };
        let mut items = path
            .as_deref()
            .map(read_bbl)
            .transpose()?
            .unwrap_or_default();
        let from_bbl = !items.is_empty();
        let files = if scope.files.is_empty() {
            builder.bib_files.clone()
        } else {
            scope.files.clone()
        };
        let mut nocite = scope.nocite_keys.clone();
        let inline_items = scope.inline_items.clone();
        let prefix = scope.label_prefix.clone();
        let (style, explicit) = if scope.style.is_empty() {
            (builder.bib_style.clone(), explicit_style)
        } else {
            (scope.style.clone(), true)
        };
        hydrate_formatted(&mut items, builder);
        if !from_bbl {
            items = read_bib_files(&files, base_dir, builder)?;
        }
        for (key, item) in inline_items {
            items.insert(key, item);
        }
        let style = selected_style(&items, &style, explicit, from_bbl);
        if style == "numeric" {
            numeric_metadata(&mut items, prefix.as_deref());
        }
        let items: Dict<_> = items
            .into_iter()
            .map(|(key, mut item)| {
                let scoped = render::scoped_key(&id, &key);
                item.csl_fields.insert("_source_id", Value::Str(key));
                item.id = scoped.clone();
                (scoped, item)
            })
            .collect();
        if from_bbl {
            nocite.push("*".into());
        }
        let nocite: Vec<_> = nocite
            .into_iter()
            .map(|key| {
                if key == "*" {
                    key
                } else {
                    render::scoped_key(&id, &key)
                }
            })
            .collect();
        render::resolve_citations_in_scope(
            doc,
            &items,
            &style,
            &mut builder.report,
            csl_path,
            &nocite,
            Some(&id),
        );
        if from_bbl {
            builder.report.info(
                "\\bibliography",
                format!("used independent .bbl for scope {id}"),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revtex_stop_keeps_emphasis_and_unsafe_markup_reports_its_key() {
        let mut items = bbl::parse_bbl_with_formatting(
            r"\bibitem{title}\BibitemOpen\href@noop{}{\emph{Why?}}\BibitemShut{Stop}%
\bibitem{math}Cost $n$\BibitemShut{NoStop}%",
        );
        let mut builder = Builder::new(ConversionReport::default());
        hydrate_formatted(&mut items, &mut builder);
        let title = items.get("title").unwrap();
        let runs = title.formatted_inlines.as_deref().unwrap();
        assert!(runs.iter().any(|run| matches!(run, Inline::Emphasis(_))));
        assert_eq!(
            render::formatted_inlines_text(runs).as_deref(),
            Some("Why?")
        );
        assert!(!title.csl_fields.contains_key("_formatted_latex"));
        let math = items.get("math").unwrap();
        assert_eq!(render::format_reference(math), "Cost n.");
        assert!(math.formatted_inlines.is_none());
        let warnings = builder.report.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("entry 'math'"));
    }
}
