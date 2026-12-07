use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;
use tex2word_ir::walk::{self, NodeRef};
use tex2word_ir::{Block, Document, Inline};

static IDS: AtomicUsize = AtomicUsize::new(0);

struct Project(std::path::PathBuf);
impl Project {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "t2w-bib-scopes-{}-{}",
            std::process::id(),
            IDS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }
    fn parse(&self, source: &str) -> Document {
        parse_document(source, self.0.to_str().unwrap(), None)
            .unwrap()
            .0
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cites(doc: &Document) -> Vec<String> {
    let mut result = Vec::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let NodeRef::Inline(Inline::Cite(cite)) = node {
            result.push(cite.rendered.clone().unwrap_or_default());
        }
    });
    result
}

fn bibliographies(doc: &Document) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let NodeRef::Block(Block::Bibliography(bib)) = node {
            result.push(
                bib.entries
                    .iter()
                    .map(tex2word_bib::render::format_reference)
                    .collect(),
            );
        }
    });
    result
}

const THUTHESIS_BIBUNITS: &str = r"
\RequirePackage{bibunits}
\providecommand\printbibliography{\putbib\relax}
\g@addto@macro\appendix{
  \renewcommand\@bibunitname{\jobname-appendix-\@alph\c@chapter}
  \bibliographyunit[\chapter]
  \ifthu@degree@graduate
    \renewcommand\citenumfont{\@Alph\c@chapter.}
  \fi
}";

#[test]
fn thuthesis_appendix_bibunits_keep_local_order_labels_and_insertion_points() {
    let p = Project::new();
    p.write("thuthesis.cls", THUTHESIS_BIBUNITS);
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{2}
\bibitem{same}Main version.
\bibitem{main}Main only.
\end{thebibliography}",
    );
    p.write(
        "main-appendix-a.bbl",
        r"\begin{thebibliography}{2}
\bibitem{appendix}Appendix only.
\bibitem{same}Appendix version.
\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass[degree=master]{thuthesis}\begin{document}
\chapter{Body}Main \cite{same,main}.\bibliography{refs}
\appendix\chapter{Appendix}Local \cite{same,appendix}.\printbibliography
\end{document}",
    );
    assert_eq!(cites(&doc), ["[1, 2]", "[A.2, A.1]"]);
    assert_eq!(
        bibliographies(&doc),
        [
            vec!["Main version.", "Main only."],
            vec!["Appendix only.", "Appendix version."],
        ]
    );
}

#[test]
fn explicit_bibunits_have_independent_citation_numbers() {
    let p = Project::new();
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{1}\bibitem{same}Main version.\end{thebibliography}",
    );
    p.write(
        "bu1.bbl",
        r"\begin{thebibliography}{2}
\bibitem{first}First local.\bibitem{same}Local version.\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass{article}\usepackage{bibunits}\begin{document}
Main \cite{same}.\bibliography{refs}
\begin{bibunit}[plain]Local \cite{same,first}.\putbib[refs]\end{bibunit}
Again \cite{same}.\end{document}",
    );
    assert_eq!(cites(&doc), ["[1]", "[2, 1]", "[1]"]);
    assert_eq!(
        bibliographies(&doc),
        [
            vec!["Main version."],
            vec!["First local.", "Local version."],
        ]
    );
}

#[test]
fn ordinary_appendix_keeps_the_global_bibliography() {
    let p = Project::new();
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{2}\bibitem{body}Body.\bibitem{app}Appendix.\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass{book}\begin{document}\chapter{Body}\cite{body}
\appendix\chapter{Appendix}\cite{app}\bibliography{refs}\end{document}",
    );
    assert_eq!(cites(&doc), ["[1]", "[2]"]);
    assert_eq!(bibliographies(&doc), [vec!["Body.", "Appendix."]]);
}

#[test]
fn preamble_numeric_style_overrides_natbib_author_metadata() {
    let p = Project::new();
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{1}
\bibitem[Dupont(1974)]{same}Main numeric reference.\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass{article}\bibliographystyle{thuthesis-numeric}
\begin{document}\cite{same}\bibliography{refs}\end{document}",
    );
    assert_eq!(cites(&doc), ["[1]"]);
}

#[test]
fn authoritative_bbl_author_year_labels_survive_plain_style_declaration() {
    let p = Project::new();
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{Einstein(1905)}
\bibitem[Einstein(1905)]{einstein1905}Einstein. 1905.
\end{thebibliography}",
    );
    let doc = p.parse(
        r"\begin{document}See \cite{einstein1905}.
\bibliographystyle{plain}\bibliography{refs}\end{document}",
    );
    assert_eq!(cites(&doc), ["(Einstein, 1905)"]);
}

#[test]
fn independent_bbl_author_year_labels_survive_plain_style_declaration() {
    let p = Project::new();
    p.write(
        "bu1.bbl",
        r"\begin{thebibliography}{Einstein(1905)}
\bibitem[Einstein(1905)]{einstein1905}Einstein. 1905.
\end{thebibliography}",
    );
    let doc = p.parse(
        r"\begin{document}\begin{bibunit}[plain]See \cite{einstein1905}.
\putbib[refs]\end{bibunit}\end{document}",
    );
    assert_eq!(cites(&doc), ["(Einstein, 1905)"]);
}

#[test]
fn natbib_numbers_explicitly_override_bbl_author_year_metadata() {
    let p = Project::new();
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{Einstein(1905)}
\bibitem[Einstein(1905)]{einstein1905}Einstein. 1905.
\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass{article}\usepackage[numbers]{natbib}
\begin{document}See \cite{einstein1905}.
\bibliographystyle{plainnat}\bibliography{refs}\end{document}",
    );
    assert_eq!(cites(&doc), ["[1]"]);
}

#[test]
fn unused_bibunit_does_not_consume_a_bibtex_job_number() {
    let p = Project::new();
    p.write(
        "bu1.bbl",
        r"\begin{thebibliography}{1}\bibitem{local}The local reference.\end{thebibliography}",
    );
    let doc = p.parse(
        r"\documentclass{article}\usepackage{bibunits}\begin{document}
\begin{bibunit}No citations here.\end{bibunit}
\begin{bibunit}\cite{local}\putbib\end{bibunit}\end{document}",
    );
    assert_eq!(cites(&doc), ["[1]"]);
    assert_eq!(bibliographies(&doc), [vec!["The local reference."]]);
}

#[test]
fn citenum_keeps_the_thuthesis_appendix_prefix() {
    let p = Project::new();
    p.write("thuthesis.cls", THUTHESIS_BIBUNITS);
    p.write(
        "main.bbl",
        r"\begin{thebibliography}{1}\bibitem{same}Main.\end{thebibliography}",
    );
    p.write(
        "main-appendix-a.bbl",
        r"\begin{thebibliography}{1}\bibitem{same}Local.\end{thebibliography}",
    );
    let doc = p.parse(r"\documentclass[degree=master]{thuthesis}\begin{document}
\cite{same}\bibliography{refs}\appendix\chapter{Local}\citenum{same}\printbibliography\end{document}");
    assert_eq!(cites(&doc), ["[1]", "A.1"]);
}

#[test]
fn ambiguous_main_bbl_is_an_explicit_error_even_with_independent_units() {
    let p = Project::new();
    p.write("main.bbl", r"\bibitem{one}One.");
    p.write("stale.bbl", r"\bibitem{two}Two.");
    p.write("bu1.bbl", r"\bibitem{local}Local.");
    let error = parse_document(
        r"\documentclass{article}\begin{document}
\begin{bibunit}\cite{local}\putbib\end{bibunit}\end{document}",
        p.0.to_str().unwrap(),
        None,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("ambiguous bibliography"),
        "{error}"
    );
}
