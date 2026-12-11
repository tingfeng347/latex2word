use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Packages(PathBuf);

impl Packages {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-package-switches-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mode.sty"),
            r"
\newif\if@published\@publishedfalse
\DeclareOption{final}{\@publishedtrue}
\DeclareOption{draft}{\@publishedfalse}
\ProcessOptions\relax
\newif\if@hidden\@hiddentrue
\if@published\@hiddenfalse\fi
",
        )
        .unwrap();
        std::fs::write(
            dir.join("words.sty"),
            r"
\newcommand{\visibility}[2][Private]{\if@hidden#1\else#2\fi}
\newcommand{\unknownflag}[1]{\if@notdeclared#1\else Other\fi}
",
        )
        .unwrap();
        Self(dir)
    }

    fn parse(&self, options: &str) -> String {
        let source = format!(
            r"\documentclass{{article}}\usepackage[{options}]{{mode}}\usepackage{{words}}\begin{{document}}\visibility{{Visible}}\end{{document}}"
        );
        let doc = parse_document(&source, self.0.to_str().unwrap(), None)
            .unwrap()
            .0;
        format!("{:?}", doc.blocks)
    }
}

impl Drop for Packages {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn declared_options_choose_cross_package_switch_branches() {
    let packages = Packages::new();
    let published = packages.parse("final");
    assert!(
        published.contains("Visible") && !published.contains("Private"),
        "{published}"
    );
    assert!(!published.contains("RawInline"), "{published}");
    let hidden = packages.parse("");
    assert!(
        hidden.contains("Private") && !hidden.contains("Visible"),
        "{hidden}"
    );
    assert!(!hidden.contains("RawInline"), "{hidden}");
}

#[test]
fn unknown_option_or_switch_keeps_the_original_macro_diagnostic() {
    let packages = Packages::new();
    let unknown_option = packages.parse("mystery");
    assert!(unknown_option.contains("RawInline"), "{unknown_option}");
    let source = r"\documentclass{article}\usepackage{words}\begin{document}\unknownflag{Secret}\end{document}";
    let doc = parse_document(source, packages.0.to_str().unwrap(), None)
        .unwrap()
        .0;
    assert!(format!("{:?}", doc.blocks).contains("RawInline"));
}

#[test]
fn supplied_paper_final_option_resolves_its_conditional_note_macro() {
    let source = r"\documentclass{article}\usepackage[final]{styles/neurips_2024}\usepackage{styles/detikzify}\begin{document}Body\footnote{\anonymize{\url{https://example.test}}}.\end{document}";
    let directory = format!("{}/../../examples/detikzify", env!("CARGO_MANIFEST_DIR"));
    let doc = parse_document(source, &directory, None).unwrap().0;
    let ir = format!("{:?}", doc.blocks);
    assert!(!ir.contains("RawInline"), "{ir}");
    assert!(ir.contains("https://example.test"), "{ir}");
}

#[test]
fn supplied_paper_optional_unit_and_negated_package_test_leave_no_raw_text() {
    let source = r"\documentclass{article}\usepackage[final]{styles/neurips_2024}\usepackage{styles/detikzify}\begin{document}\pp{3} (\pp).\makeatletter\unless\if@preprint Final\else Draft\fi\makeatother\end{document}";
    let directory = format!("{}/../../examples/detikzify", env!("CARGO_MANIFEST_DIR"));
    let doc = parse_document(source, &directory, None).unwrap().0;
    let ir = format!("{:?}", doc.blocks);
    assert!(
        ir.contains("3pp") && ir.contains("percentage points"),
        "{ir}"
    );
    assert!(ir.contains("Final") && !ir.contains("Draft"), "{ir}");
    assert!(!ir.contains("RawInline") && !ir.contains("#1"), "{ir}");
}

#[test]
fn assignments_inside_an_unknown_test_do_not_establish_a_switch_value() {
    let packages = Packages::new();
    std::fs::write(packages.0.join("uncertain.sty"), r"\newif\ifchoice\choicefalse\ifnum\value{page}>1\choicetrue\fi\newcommand{\uncertainword}{\ifchoice Left\else Right\fi}").unwrap();
    let source = r"\documentclass{article}\usepackage{uncertain}\begin{document}\uncertainword\end{document}";
    let doc = parse_document(source, packages.0.to_str().unwrap(), None)
        .unwrap()
        .0;
    let ir = format!("{:?}", doc.blocks);
    assert!(ir.contains("RawInline"), "{ir}");
    assert!(!ir.contains("Left") && !ir.contains("Right"), "{ir}");
}

#[test]
fn document_conditions_follow_package_switches_and_unless() {
    let packages = Packages::new();
    let source = r"\documentclass{article}\usepackage[final]{mode}\begin{document}\makeatletter\unless\if@published Hidden\else Visible\fi\makeatother\end{document}";
    let doc = parse_document(source, packages.0.to_str().unwrap(), None)
        .unwrap()
        .0;
    let ir = format!("{:?}", doc.blocks);
    assert!(ir.contains("Visible"), "{ir}");
    assert!(!ir.contains("Hidden") && !ir.contains("RawInline"), "{ir}");
}

#[test]
fn package_switch_resolution_preserves_literal_listing_conditions() {
    let packages = Packages::new();
    let source = r"\documentclass{article}\usepackage[final]{mode}\begin{document}\begin{verbatim}\unless\if@published Literal\else Other\fi\end{verbatim}\end{document}";
    let doc = parse_document(source, packages.0.to_str().unwrap(), None)
        .unwrap()
        .0;
    let ir = format!("{:?}", doc.blocks);
    assert!(
        ir.contains("Literal") && ir.contains("Other") && ir.contains("unless"),
        "{ir}"
    );
}
