use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

struct LocalStyle(PathBuf);

impl LocalStyle {
    fn new(body: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "tex2word-author-macros-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("authors.sty"), body).unwrap();
        Self(dir)
    }

    fn parse_authors(&self, author: &str) -> String {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{authors}}\author{{{author}}}\begin{{document}}\maketitle Body.\end{{document}}"
        );
        let (document, _) = parse_document(&source, self.0.to_str().unwrap(), None).unwrap();
        format!("{:?}", document.meta.authors)
    }
}

impl Drop for LocalStyle {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn local_author_mark_macro_evaluates_symbol_counters() {
    let style =
        LocalStyle::new(r"\newcommand{\marks}[3][]{\rlap{#1}$^{\@fnsymbol#2,\@fnsymbol#3}$}");
    let authors = style.parse_authors(r"Research Group\marks[,]{1}{3}");
    assert!(!authors.contains("RawInline"), "{authors}");
    assert!(authors.contains('∗') && authors.contains('‡'), "{authors}");
    assert!(authors.contains("Research Group"), "{authors}");
}

#[test]
fn local_email_list_macro_keeps_each_address_and_link() {
    let style = LocalStyle::new(
        r"
\newcommand{\contacts}[2]{%
  \def\@acc{\@gobble}%
  \@for\person@email:=#1\do{%
    \edef\@link{\noexpand\href{mailto:\person@email @#2}{\normalcolor\person@email}}%
    \edef\@acc{\unexpanded\expandafter{\@acc}{,}\unexpanded\expandafter{\@link}}}%
  \UrlFont{\{\@acc\}@#2}%
}",
    );
    let authors = style.parse_authors(r"\contacts{alice,bob}{example.test}");
    assert!(!authors.contains("RawInline"), "{authors}");
    assert!(authors.contains("mailto:alice@example.test"), "{authors}");
    assert!(authors.contains("mailto:bob@example.test"), "{authors}");
    assert!(
        authors.contains("alice") && authors.contains("bob"),
        "{authors}"
    );
    assert!(authors.contains("example.test"), "{authors}");
}

#[test]
fn local_program_assignments_do_not_leak_into_other_calls_or_groups() {
    let style = LocalStyle::new(
        r"\newcommand{\scoped}[1]{\def\leakprobe{LOCAL}\@for\person:=#1\do{\leakprobe}}
\newcommand{\grouped}[1]{{\def\groupvalue{INNER}}\@for\person:=#1\do{\groupvalue}}",
    );
    let authors = style.parse_authors(r"\scoped{x}\leakprobe");
    assert_eq!(authors.matches("LOCAL").count(), 1, "{authors}");
    assert!(
        authors.contains("RawInline") && authors.contains("leakprobe"),
        "{authors}"
    );
    let authors = style.parse_authors(r"\grouped{x}");
    assert!(!authors.contains("INNER"), "{authors}");
    assert!(authors.contains("RawInline"), "{authors}");
}

#[test]
fn oversized_or_unknown_programs_keep_the_original_macro_fallback() {
    let style = LocalStyle::new(
        r"\newcommand{\bounded}[1]{\@for\person:=#1\do{\person,}}
\newcommand{\unknown}[1]{\@for\person:=#1\do{\ifnum1=1 HIDDEN\else OTHER\fi}}",
    );
    let list = vec!["name"; 257].join(",");
    let authors = style.parse_authors(&format!(r"\bounded{{{list}}}"));
    assert!(
        authors.contains("RawInline") && authors.contains("bounded"),
        "{authors}"
    );
    let authors = style.parse_authors(r"\unknown{alice,bob}");
    assert!(
        authors.contains("RawInline") && authors.contains("unknown"),
        "{authors}"
    );
    assert!(
        !authors.contains("HIDDEN") && !authors.contains("OTHER"),
        "{authors}"
    );
}
