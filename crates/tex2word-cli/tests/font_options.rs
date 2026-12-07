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
            "t2w-cli-fonts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("main.tex"),
            r"\documentclass{article}\begin{document}本文 \texttt{code}.\end{document}",
        )
        .unwrap();
        Self(path)
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tex2word"));
        cmd.current_dir(&self.0)
            .args(["convert", "main.tex", "-o", "out.docx"]);
        cmd
    }
}

#[test]
fn explicit_font_options_reach_the_conversion_metadata() {
    let fixture = Fixture::new();
    let output = fixture
        .command()
        .args([
            "--main-font",
            "Times New Roman",
            "--cjk-main-font",
            "Hiragino Mincho ProN",
            "--cjk-sans-font",
            "Hiragino Kaku Gothic ProN",
            "--cjk-mono-font",
            "Hiragino Kaku Gothic ProN",
            "--mono-font",
            "Menlo",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ir = tex2word::roundtrip::recover_ir(&std::fs::read(fixture.0.join("out.docx")).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(ir.meta.main_font.as_deref(), Some("Times New Roman"));
    assert_eq!(
        ir.meta.cjk_main_font.as_deref(),
        Some("Hiragino Mincho ProN")
    );
    assert_eq!(
        ir.meta.cjk_sans_font.as_deref(),
        Some("Hiragino Kaku Gothic ProN")
    );
    assert_eq!(
        ir.meta.cjk_mono_font.as_deref(),
        Some("Hiragino Kaku Gothic ProN")
    );
}

#[test]
fn empty_font_options_fail_before_writing_a_docx() {
    let fixture = Fixture::new();
    for flag in [
        "--main-font",
        "--cjk-main-font",
        "--cjk-sans-font",
        "--cjk-mono-font",
        "--mono-font",
    ] {
        let output = fixture.command().args([flag, "   "]).output().unwrap();
        assert!(!output.status.success(), "{flag}");
        assert!(!fixture.0.join("out.docx").exists(), "{flag}");
    }
}

#[test]
fn font_overrides_are_rejected_in_fixed_layout_modes() {
    let fixture = Fixture::new();
    for mode in ["fidelity", "positioned"] {
        let output = fixture
            .command()
            .args(["--mode", mode, "--main-font", "Times New Roman"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("require editable mode"));
        assert!(!fixture.0.join("out.docx").exists());
    }
}
