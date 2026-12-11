use tex2word_frontend::parser::parse_document;
use tex2word_ir::{
    crossref::{inline_text, resolve_crossrefs},
    Block, Inline,
};

#[test]
fn subcaptionbox_labels_belong_to_each_subfigure_and_keep_the_parent_target() {
    let source = r"\documentclass{article}\usepackage{subcaption}\begin{document}
\section{Previous}\label{sec:previous}
\begin{figure}
\subcaptionbox{Panel A\label{fig:a}}{\includegraphics{a.pdf}}
\subcaptionbox{Panel B\label{fig:b}}{\includegraphics{b.pdf}}
\caption{Both panels}\label{fig:parent}
\end{figure}
See \ref{fig:a}, \ref{fig:b}, and \ref{fig:parent}.
\end{document}";
    let (mut doc, mut report) = parse_document(source, ".", None).unwrap();
    let figures: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Figure(figure) => Some(figure),
            _ => None,
        })
        .collect();
    assert_eq!(figures.len(), 1, "{figures:#?}");
    let figure = figures[0];
    assert_eq!(figure.label.as_deref(), Some("fig:parent"));
    assert_eq!(inline_text(figure.caption.as_ref().unwrap()), "Both panels");
    assert_eq!(figure.subfigures.len(), 2, "{figure:#?}");
    for (sub, letter) in figure.subfigures.iter().zip(["a", "b"]) {
        assert_eq!(sub.label.as_deref(), Some(format!("fig:{letter}").as_str()));
        assert_eq!(sub.image.as_ref().unwrap().path, format!("{letter}.pdf"));
    }
    assert_eq!(
        inline_text(figure.subfigures[0].caption.as_ref().unwrap()),
        "Panel A"
    );
    assert_eq!(
        inline_text(figure.subfigures[1].caption.as_ref().unwrap()),
        "Panel B"
    );
    resolve_crossrefs(&mut doc, &mut report);
    assert_eq!(doc.labels.get("fig:a").unwrap().sub.as_deref(), Some("a"));
    assert_eq!(doc.labels.get("fig:b").unwrap().sub.as_deref(), Some("b"));
    assert_eq!(doc.labels.get("fig:a").unwrap().bookmark, "fig_parent");
    assert_eq!(doc.labels.get("fig:b").unwrap().bookmark, "fig_parent");
    assert_eq!(doc.labels.get("sec:previous").unwrap().kind, "section");
    assert!(
        !doc.label_aliases.contains_key("fig:a"),
        "{:?}",
        doc.label_aliases
    );
    assert!(
        !doc.label_aliases.contains_key("fig:b"),
        "{:?}",
        doc.label_aliases
    );
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.message.contains("unresolved reference")),
        "{:?}",
        report.entries
    );
}

#[test]
fn subcaptionbox_uses_long_caption_and_consumes_layout_options() {
    let source = r"\documentclass{article}\usepackage{subcaption}\begin{document}
\begin{figure}
\subcaptionbox[Short]{Long \emph{caption} $x^2$\label{fig:a}}[.4\linewidth][l]{\includegraphics[width=\linewidth]{a.pdf}}
\caption{Parent}\label{fig:parent}
\end{figure}\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let Block::Figure(figure) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks)
    };
    assert_eq!(figure.subfigures.len(), 1, "{figure:#?}");
    let sub = &figure.subfigures[0];
    assert_eq!(sub.label.as_deref(), Some("fig:a"));
    let caption = sub.caption.as_ref().unwrap();
    assert_eq!(inline_text(caption), "Long caption");
    assert!(caption
        .iter()
        .any(|inline| matches!(inline, Inline::Emphasis(_))));
    assert!(caption
        .iter()
        .any(|inline| matches!(inline, Inline::Math(math) if math.latex == "x^2")));
    assert_eq!(sub.image.as_ref().unwrap().path, "a.pdf");
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.construct == "\\subcaptionbox"),
        "{:?}",
        report.entries
    );
}

#[test]
fn exposed_thuthesis_subcaptionbox_references_retain_both_subfigure_targets() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(base.join("thuthesis-example.tex")).unwrap();
    let (mut doc, mut report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    resolve_crossrefs(&mut doc, &mut report);
    for (key, letter) in [("fig:subfig-a", "a"), ("fig:subfig-b", "b")] {
        let target = doc
            .labels
            .get(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        assert_eq!(target.sub.as_deref(), Some(letter));
        assert_eq!(target.bookmark, "fig_multi_image");
    }
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.message.contains("unresolved reference")),
        "{:?}",
        report.entries
    );
}
