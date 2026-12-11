use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Packages(PathBuf);

impl Packages {
    fn new(quantities: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-units-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("quantities.sty"), quantities).unwrap();
        Self(dir)
    }

    fn text(&self, source: &str) -> String {
        paragraph_text(source, self.0.to_str().unwrap())
    }
}

impl Drop for Packages {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn paragraph_text(source: &str, base_dir: &str) -> String {
    let (doc, _) = parse_document(source, base_dir, None).unwrap();
    doc.blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(inline_text(&paragraph.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_units_package_example_in_verbatim_does_not_change_siunitx_options() {
    let source = r"\documentclass{article}\usepackage{siunitx,fancyvrb}
\begin{document}
\begin{Verbatim}
\usepackage{units}
\end{Verbatim}
Speed: \unit[per-mode=symbol]{\metre\per\second}.
\end{document}";
    assert_eq!(paragraph_text(source, "."), "Speed: m/s.");
}

#[test]
fn an_active_local_package_can_require_units_quantity_syntax() {
    let packages = Packages::new(r"\RequirePackage{units}");
    let source = r"\documentclass{article}\usepackage{quantities}
\begin{document}Width: \unit[11]{inches}.\end{document}";
    assert_eq!(packages.text(source), "Width: 11 inches.");
}

#[test]
fn inactive_or_unresolved_local_dependencies_do_not_change_siunitx_options() {
    for package in [
        r"\iffalse\RequirePackage{units}\fi",
        r"\ifnum1=0\RequirePackage{units}\else\relax\fi",
        r"\newcommand{\example}{\RequirePackage{units}}",
        r"\DeclareOption{quantity}{\RequirePackage{units}}\ProcessOptions\relax",
        r"\begin{Verbatim}\RequirePackage{units}\end{Verbatim}",
        "\\endinput\n\\RequirePackage{units}",
    ] {
        let packages = Packages::new(package);
        let source = r"\documentclass{article}\usepackage{siunitx,quantities}
\begin{document}Speed: \unit[per-mode=symbol]{\metre\per\second}.\end{document}";
        assert_eq!(packages.text(source), "Speed: m/s.", "{package}");
    }
}

#[test]
fn a_false_preamble_import_does_not_change_siunitx_options() {
    let source = r"\documentclass{article}\usepackage{siunitx}
\iffalse\usepackage{units}\fi
\begin{document}Speed: \unit[per-mode=symbol]{\metre\per\second}.\end{document}";
    assert_eq!(paragraph_text(source, "."), "Speed: m/s.");
}

#[test]
fn a_selected_local_package_option_can_require_units() {
    let packages =
        Packages::new(r"\DeclareOption{quantity}{\RequirePackage{units}}\ProcessOptions\relax");
    let source = r"\documentclass{article}\usepackage[quantity]{quantities}
\begin{document}Width: \unit[11]{inches}.\end{document}";
    assert_eq!(packages.text(source), "Width: 11 inches.");
}

#[test]
fn an_active_nested_local_dependency_can_enable_units_without_looping() {
    let packages = Packages::new(r"\RequirePackage{measurements}");
    std::fs::write(
        packages.0.join("measurements.sty"),
        r"\RequirePackage{quantities}\RequirePackage{units}",
    )
    .unwrap();
    let source = r"\documentclass{article}\usepackage{quantities}
\begin{document}Width: \unit[11]{inches}.\end{document}";
    assert_eq!(packages.text(source), "Width: 11 inches.");
}

#[test]
fn an_inactive_local_package_import_cannot_enable_its_units_dependency() {
    let packages = Packages::new(r"\RequirePackage{units}");
    let source = r"\documentclass{article}\usepackage{siunitx}
\iffalse\usepackage{quantities}\fi
\begin{document}Speed: \unit[per-mode=symbol]{\metre\per\second}.\end{document}";
    assert_eq!(packages.text(source), "Speed: m/s.");
}

#[test]
fn conditional_option_declarations_cannot_promote_an_unresolved_units_dependency() {
    let packages = Packages::new(
        r"\ifnum1=0\DeclareOption{quantity}{\RequirePackage{units}}\else\DeclareOption{quantity}{\relax}\fi\ProcessOptions\relax",
    );
    let source = r"\documentclass{article}\usepackage{siunitx}\usepackage[quantity]{quantities}
\begin{document}Speed: \unit[per-mode=symbol]{\metre\per\second}.\end{document}";
    assert_eq!(packages.text(source), "Speed: m/s.");
}
