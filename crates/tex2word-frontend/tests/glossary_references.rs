use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

#[test]
fn glossary_math_references_resolve_balanced_fields_before_math_conversion() {
    let source = r"\documentclass{article}
\newglossaryentry{set}{name={$\mathcal{S}$},text={\mathcal{S}},description={A set}}
\newglossaryentry{card}{name={$|\glsentrytext{set}|$},text={|\glsentrytext{set}|},description={Cardinality}}
\begin{document}$\gls{set}$ and $\gls{card}$.
\begin{equation}\gls{card}=3\end{equation}\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks)
    };
    let math: Vec<_> = p
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Math(m) => Some(m.latex.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(math, vec![r"\mathcal{S}", r"|\mathcal{S}|"]);
    let Block::MathBlock(m) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks)
    };
    assert_eq!(m.latex, r"|\mathcal{S}|=3");
    assert!(report.entries.is_empty(), "{:?}", report.entries);
}

#[test]
fn glossary_names_keep_formatting_and_declared_irregular_plurals() {
    let source = r"\documentclass{article}
\newglossaryentry{elite}{name={{\'e}lite},description={A group}}
\newterm[plural={people}]{person}
\begin{document}\Gls{elite}, \glspl{person}.\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let rendered = format!("{:?}", doc.blocks);
    assert!(rendered.contains("Élite"), "{rendered}");
    assert!(rendered.contains("people"), "{rendered}");
    assert!(!rendered.contains("RawInline"), "{rendered}");
    assert!(report.entries.is_empty(), "{:?}", report.entries);
}

#[test]
fn missing_or_cyclic_glossary_references_are_reported_and_do_not_hang() {
    let source = r"\documentclass{article}
\newglossaryentry{loop}{name={\gls{loop}}}
\begin{document}\gls{missing} $\gls{loop}$\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    assert!(format!("{:?}", doc.blocks).contains("missing"));
    assert!(report.entries.len() >= 2, "{:?}", report.entries);
}

#[test]
fn printed_glossary_types_do_not_mix_acronyms_and_regular_entries() {
    let source = r"\documentclass{article}
\newacronym{api}{API}{application programming interface}
\newglossaryentry{apple}{name={apple},description={A fruit}}
\newglossaryentry{notation}{name={symbol},description={A symbol},type={symbols}}
\begin{document}
\printglossary
\printglossary[type={symbols}]
\printacronyms
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let lists: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::ItemList(list) => Some(format!("{:?}", list.items)),
            _ => None,
        })
        .collect();
    assert_eq!(lists.len(), 3, "{:?}", doc.blocks);
    assert!(lists[0].contains("apple"), "{:?}", lists);
    assert!(!lists[0].contains("API"), "{:?}", lists);
    assert!(!lists[0].contains("symbol"), "{:?}", lists);
    assert!(lists[1].contains("symbol"), "{:?}", lists);
    assert!(!lists[1].contains("API"), "{:?}", lists);
    assert!(!lists[1].contains("apple"), "{:?}", lists);
    assert!(lists[2].contains("API"), "{:?}", lists);
    assert!(!lists[2].contains("apple"), "{:?}", lists);
    assert!(!lists[2].contains("symbol"), "{:?}", lists);
}
