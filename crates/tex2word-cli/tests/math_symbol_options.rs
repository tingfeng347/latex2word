use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "t2w-cli-math-symbols-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("main.tex"),
            r"\documentclass{article}\begin{document}$\symbf{x}+\symbfsf{T}$\end{document}",
        )
        .unwrap();
        Self(path)
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tex2word"));
        cmd.current_dir(&self.0).args([
            "convert",
            "main.tex",
            "-o",
            "out.docx",
            "--report",
            "report.json",
        ]);
        cmd
    }
}

#[test]
fn explicit_math_symbol_choices_are_accepted_and_disclosed() {
    let fixture = Fixture::new();
    let output = fixture
        .command()
        .args(["--math-bold-style", "iso", "--math-sans-style", "italic"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(fixture.0.join("out.docx").is_file());
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.0.join("report.json")).unwrap()).unwrap();
    assert!(report["entries"].as_array().unwrap().iter().any(|entry| {
        entry["construct"] == "math-symbol-style"
            && entry["severity"] == "info"
            && entry["message"]
                .as_str()
                .unwrap()
                .contains("explicit --math-bold-style: iso")
            && entry["message"]
                .as_str()
                .unwrap()
                .contains("explicit --math-sans-style: italic")
    }));
}

#[test]
fn either_math_symbol_choice_can_be_supplied_alone() {
    for (flag, value, peer) in [
        (
            "--math-bold-style",
            "iso",
            "--math-sans-style omitted; unicode-math TeX default: upright",
        ),
        (
            "--math-sans-style",
            "italic",
            "--math-bold-style omitted; unicode-math TeX default: tex",
        ),
    ] {
        let fixture = Fixture::new();
        let output = fixture.command().args([flag, value]).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = std::fs::read_to_string(fixture.0.join("report.json")).unwrap();
        assert!(report.contains(peer), "{report}");
    }
}

#[test]
fn invalid_math_symbol_choices_fail_before_writing_a_docx() {
    let fixture = Fixture::new();
    for (flag, value) in [
        ("--math-bold-style", "ISO"),
        ("--math-bold-style", "upright"),
        ("--math-sans-style", "tex"),
        ("--math-sans-style", "ITALIC"),
    ] {
        let output = fixture.command().args([flag, value]).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("invalid choice"));
        assert!(!fixture.0.join("out.docx").exists());
    }
}

#[test]
fn math_symbol_overrides_require_editable_mode() {
    let fixture = Fixture::new();
    for mode in ["fidelity", "positioned"] {
        for (flag, value) in [
            ("--math-bold-style", "iso"),
            ("--math-sans-style", "italic"),
        ] {
            let output = fixture
                .command()
                .args(["--mode", mode, flag, value])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(String::from_utf8_lossy(&output.stderr).contains("require editable mode"));
            assert!(!fixture.0.join("out.docx").exists());
        }
    }
}

#[test]
fn convert_help_documents_independent_math_defaults() {
    let output = Command::new(env!("CARGO_BIN_EXE_tex2word"))
        .args(["convert", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--math-bold-style {tex,iso}"));
    assert!(help.contains("--math-sans-style {upright,italic}"));
    assert!(help.contains("default (bold: tex; sans: upright)"));
}
