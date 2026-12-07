use tex2word_frontend::parser::parse_document;
use tex2word_ir::Block;

#[test]
fn input_stream_preserves_percent_in_inline_literal_arguments() {
    for literal in [
        r"\url{https://example.test/a%20b}",
        r"\path{directory/100%/file}",
        r"\nolinkurl{https://example.test/a%20b}",
        r"\lstinline|left % right|",
        r"\lstinline[language=TeX]{left % right}",
        r"\url {https://example.test/a%20b}",
        r"\lstinline [language=TeX] |left % right|",
    ] {
        let source = format!("{literal} after % real comment\n  next");
        let flattened = tex2word_frontend::preprocess::flatten_inputs(&source, ".").unwrap();
        assert_eq!(flattened, format!("{literal} after next"));
    }
}

#[test]
fn shortverb_normalization_leaves_inline_literal_arguments_unchanged() {
    for literal in [
        r"\url{https://example.test/|literal|}",
        r"\path{directory/|literal|}",
        r"\nolinkurl{https://example.test/|literal|}",
        r"\lstinline!|literal|!",
        r"\lstinline[language=TeX]{|literal|}",
    ] {
        let source = format!(r"\MakeShortVerb{{\|}}{literal} |active|");
        let normalized = tex2word_frontend::preprocess::normalize_shortverbs(&source);
        assert_eq!(
            normalized,
            format!(r"\MakeShortVerb{{\|}}{literal} \verb|active|")
        );
    }
}

#[test]
fn input_stream_does_not_execute_commands_inside_inline_literal_arguments() {
    for literal in [
        r"\url{https://example.test/\input{missing}}",
        r"\path{directory/\input{missing}}",
        r"\nolinkurl{https://example.test/\input{missing}}",
        r"\lstinline|\input{missing}|",
        r"\lstinline[language=TeX]{\MakeShortVerb{\|}\input{missing}}",
    ] {
        let source = format!("{literal} |ordinary|");
        let flattened = tex2word_frontend::preprocess::flatten_inputs(&source, ".").unwrap();
        assert_eq!(flattened, source);
    }
}

#[test]
fn shortverb_command_text_does_not_execute_as_tex() {
    let source = r#"\documentclass{article}
\usepackage{shortvrb}
\MakeShortVerb{\|}
\begin{document}
The command |\appendix| is only documentation.
\section{Still chapter text}
Body.
\end{document}"#;
    let (document, _report) = parse_document(source, ".", None).unwrap();
    let heading = document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Heading(heading)
                if format!("{:?}", heading.inlines).contains("Still chapter text") =>
            {
                Some(heading)
            }
            _ => None,
        })
        .expect("section heading should be parsed");

    assert!(
        !heading.appendix,
        "a command inside shortverb text changed heading numbering: {heading:?}"
    );
    let ir = format!("{:?}", document.blocks);
    assert!(
        ir.contains(r"\appendix"),
        "the literal command should remain visible as code: {ir}"
    );
}

#[test]
fn shortverb_state_from_main_file_applies_to_input_files() {
    let dir = std::env::temp_dir().join(format!(
        "t2w-shortverb-input-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("chapter.tex"),
        r"Literal |\appendix| in an input file.",
    )
    .unwrap();

    let source = r"\documentclass{article}
\MakeShortVerb{\|}
\begin{document}
\input{chapter}
\end{document}";
    let preprocessed =
        tex2word_frontend::preprocess::preprocess(source, dir.to_str().unwrap()).unwrap();
    assert!(
        preprocessed.contains(r"\verb|\appendix|"),
        "shortverb state was lost while flattening input: {preprocessed}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bxjscls_manual_does_not_enter_appendix_before_document_end() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/bxjscls-manual");
    let source = std::fs::read_to_string(root.join("bxjscls-manual.tex")).unwrap();
    let (document, _report) = parse_document(&source, root.to_str().unwrap(), None).unwrap();
    let appendix_headings: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) if heading.appendix => Some(format!("{:?}", heading.inlines)),
            _ => None,
        })
        .collect();

    assert!(
        appendix_headings.is_empty(),
        "shortverb documentation activated appendix numbering before the real \\appendix: {appendix_headings:?}"
    );
}
