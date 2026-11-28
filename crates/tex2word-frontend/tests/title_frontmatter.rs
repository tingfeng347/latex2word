use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::ir::{Block, Inline};
use tex2word_frontend::parser::parse_document;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Style(PathBuf);

impl Style {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-title-frontmatter-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("titlelayout.sty"), r"
\renewcommand{\maketitle}{\begingroup\renewcommand{\thefootnote}{\fnsymbol{footnote}}\@maketitle\endgroup}
\renewcommand{\@maketitle}{\@title
  \def\And{\end{tabular}\hfil\linebreak[0]\hfil\begin{tabular}[t]{c}}
  \def\AND{\end{tabular}\hfil\linebreak[4]\hfil\begin{tabular}[t]{c}}
  \begin{tabular}[t]{c}\@author\end{tabular}}
\renewenvironment{abstract}{\centerline{\large\bf Abstract}\begin{quote}}{\end{quote}}
").unwrap();
        Self(dir)
    }

    fn parse(&self, author: &str, body: &str) -> tex2word_frontend::ir::Document {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{titlelayout}}\title{{Paper}}\author{{{author}}}\begin{{document}}\maketitle {body}\end{{document}}"
        );
        parse_document(&source, self.0.to_str().unwrap(), None)
            .unwrap()
            .0
    }
}

impl Drop for Style {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn title_marks_and_and_layout_follow_the_local_title_definition() {
    let style = Style::new();
    let doc = style.parse(r"Alice\footnotemark\And Bob\footnotemark\And Carol\footnotemark\AND\\[-20pt]Lab\footnotemark[2] $^{∗,‡}$", "Body.");
    assert_eq!(doc.meta.authors.len(), 2, "{:?}", doc.meta.authors);
    let names = format!("{:?}", doc.meta.authors[0]);
    assert!(names.contains("Alice") && names.contains("Bob") && names.contains("Carol"));
    for symbol in ['∗', '†', '‡'] {
        assert!(names.contains(symbol), "{names}");
    }
    let authors = format!("{:?}", doc.meta.authors);
    assert!(!authors.contains("Footnote"), "{authors}");
    assert!(!authors.contains("Math {"), "{authors}");
    assert!(!matches!(
        doc.meta.authors[1].first(),
        Some(Inline::LineBreak(_))
    ));
}

#[test]
fn real_split_footnotes_still_keep_their_content() {
    let style = Style::new();
    let doc = style.parse(
        r"Alice\footnotemark\footnotetext{Contact note}",
        r"Body\footnotemark.\footnotetext{Body note}",
    );
    assert!(format!("{:?}", doc.meta.authors).contains("Contact note"));
    assert!(format!("{:?}", doc.blocks).contains("Body note"));
}

#[test]
fn explicit_abstract_heading_is_retained_as_an_editable_paragraph() {
    let style = Style::new();
    let doc = style.parse("Alice", r"\begin{abstract}A summary.\end{abstract}Body.");
    let blocks = doc.meta.abstract_.unwrap();
    let Block::Paragraph(heading) = &blocks[0] else {
        panic!("{blocks:?}");
    };
    assert_eq!(heading.align.as_deref(), Some("center"));
    assert!(format!("{:?}", heading.inlines).contains("Abstract"));
    assert!(format!("{:?}", blocks).contains("A summary"));
}

#[test]
fn url_font_is_a_scoped_font_declaration_in_body_notes() {
    let source = r"\documentclass{article}\begin{document}Body\footnote{{\UrlFont https://example.test/{one,two}} after}.\end{document}";
    let doc = parse_document(source, ".", None).unwrap().0;
    let ir = format!("{:?}", doc.blocks);
    assert!(!ir.contains("RawInline"), "{ir}");
    assert!(ir.contains("typewriter"), "{ir}");
    assert!(ir.contains("example.test"), "{ir}");
}
