use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;
use tex2word_ir::walk::{self, NodeRef};
use tex2word_ir::{Document, Inline};

static IDS: AtomicUsize = AtomicUsize::new(0);

fn parse_with_thuthesis_dates(preamble: &str, citations: &str) -> Document {
    let path = std::env::temp_dir().join(format!(
        "t2w-natbib-dates-{}-{}",
        std::process::id(),
        IDS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(
        path.join("main.bbl"),
        // Real labels from repair-cycle-10's thuthesis-example reference BBL.
        r"\begin{thebibliography}{2}
\bibitem[王夫之(1865（清同治四年）)]{wangfuzhi1865songlun}王夫之. 宋论.
\bibitem[中国图书馆学会(1957/1990)]{tushuguan1957tushuguanxue}中国图书馆学会. 图书馆学通讯.
\end{thebibliography}",
    )
    .unwrap();
    let source = format!(
        r"\documentclass{{article}}{preamble}
\begin{{document}}{citations}\bibliography{{refs}}\end{{document}}"
    );
    let result = parse_document(&source, path.to_str().unwrap(), None);
    std::fs::remove_dir_all(&path).unwrap();
    result.unwrap().0
}

fn citations(doc: &Document) -> Vec<String> {
    let mut result = Vec::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let NodeRef::Inline(Inline::Cite(cite)) = node {
            result.push(cite.rendered.clone().unwrap_or_default());
        }
    });
    result
}

#[test]
fn numeric_style_overrides_extended_natbib_dates() {
    let doc = parse_with_thuthesis_dates(
        r"\bibliographystyle{thuthesis-numeric}",
        r"\cite{wangfuzhi1865songlun,tushuguan1957tushuguanxue}",
    );
    assert_eq!(citations(&doc), ["[1, 2]"]);
}

#[test]
fn author_year_style_keeps_extended_natbib_dates() {
    let doc = parse_with_thuthesis_dates(
        r"\usepackage[authoryear]{natbib}\bibliographystyle{thuthesis-author-year}",
        r"\citep{wangfuzhi1865songlun,tushuguan1957tushuguanxue}
\citet{wangfuzhi1865songlun}\citeauthor{tushuguan1957tushuguanxue}
\citeyear{tushuguan1957tushuguanxue}",
    );
    assert_eq!(
        citations(&doc),
        [
            "(王夫之, 1865（清同治四年）; 中国图书馆学会, 1957/1990)",
            "王夫之 (1865（清同治四年）)",
            "中国图书馆学会",
            "1957/1990",
        ]
    );
}
