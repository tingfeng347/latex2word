use tex2word_frontend::parser::parse_document;
use tex2word_ir::Block;

#[test]
fn expl3_environment_implementation_is_not_rendered_as_document_content() {
    let source = r"\documentclass{article}
\ExplSyntaxOn
\NewDocumentEnvironment{custombox}{O{}}
  {\tl_set:Nn \l_custombox_tl {#1}\par}
  {\tl_use:N \l_custombox_tl}
\ExplSyntaxOff
\begin{document}
Before.
\begin{custombox}[Label]Visible body.\end{custombox}
After.
\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let rendered = format!("{:?}", doc.blocks);
    assert!(rendered.contains("Visible body"), "{rendered}");
    assert!(!rendered.contains("custombox_tl"), "{rendered}");
    assert!(!rendered.contains("tl_set"), "{rendered}");
    assert!(
        report
            .entries
            .iter()
            .any(|e| format!("{e:?}").contains("custombox")),
        "{:?}",
        report.entries
    );
}

#[test]
fn expl3_command_implementation_stays_an_explicit_unsupported_call() {
    let source = r"\documentclass{article}
\NewDocumentCommand{\widget}{m}{\tl_set:Nn \l_widget_tl {#1}\tl_use:N \l_widget_tl}
\newcommand{\safe}[1]{\textbf{#1}}
\begin{document}\safe{Kept} \widget{Visible argument}\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let rendered = format!("{:?}", doc.blocks);
    assert!(rendered.contains("Kept"), "{rendered}");
    assert!(rendered.contains("Visible argument"), "{rendered}");
    assert!(!rendered.contains("widget_tl"), "{rendered}");
    assert!(
        report
            .entries
            .iter()
            .any(|e| format!("{e:?}").contains("widget")),
        "{:?}",
        report.entries
    );
}

#[test]
fn safe_environment_expansion_preserves_control_word_boundaries() {
    let source = r"\documentclass{article}
\newenvironment{plainbox}{\par}{\par}
\begin{document}Before.\begin{plainbox}Visible body.\end{plainbox}After.\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let rendered = format!("{:?}", doc.blocks);
    assert!(rendered.contains("Visible body"), "{rendered}");
    assert!(rendered.contains("After."), "{rendered}");
    assert!(report.entries.is_empty(), "{:?}", report.entries);
    assert_eq!(doc.blocks.len(), 3, "{rendered}");
}

#[test]
fn local_package_expl3_wrappers_do_not_leak_and_math_subscripts_still_expand() {
    let dir = std::env::temp_dir().join(format!("t2w-expl-code-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("program.sty"),
        r"\ProvidesExplPackage{program}{2026-01-01}{1}{Demo}
\NewDocumentCommand{\widget}{m}{\tl_set:Nn \l_widget_tl {#1}\tl_use:N \l_widget_tl}
\newcommand{\weight}{\alpha_i}",
    )
    .unwrap();
    let source = r"\documentclass{article}\usepackage{program}
\begin{document}\widget{Visible} $\weight$\end{document}";
    let (doc, report) = parse_document(source, dir.to_str().unwrap(), None).unwrap();
    let rendered = format!("{:?}", doc.blocks);
    assert!(!rendered.contains("widget_tl"), "{rendered}");
    assert!(rendered.contains("alpha_i"), "{rendered}");
    assert!(
        report
            .entries
            .iter()
            .any(|e| format!("{e:?}").contains("widget")),
        "{:?}",
        report.entries
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn structural_commands_inside_size_groups_remain_native_blocks() {
    let source = r"\documentclass{article}\begin{document}
{\small \tableofcontents}
{\small \section{Grouped heading}A paragraph.\par Another paragraph.}
\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    assert!(
        matches!(doc.blocks.first(), Some(Block::TableOfContents(_))),
        "{:?}",
        doc.blocks
    );
    assert!(
        doc.blocks.iter().any(|b| matches!(b, Block::Heading(_))),
        "{:?}",
        doc.blocks
    );
    assert!(report.entries.is_empty(), "{:?}", report.entries);
}
