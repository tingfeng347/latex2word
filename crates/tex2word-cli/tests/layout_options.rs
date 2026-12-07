use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word::ir::json;

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-cli-layout-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.tex"),
            r"\documentclass[twocolumn]{article}\begin{document}Body.\end{document}",
        )
        .unwrap();
        Self(dir)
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
fn explicit_single_column_is_an_override_and_invalid_counts_fail() {
    let f = Fixture::new();
    assert!(f
        .command()
        .args(["--columns", "1"])
        .output()
        .unwrap()
        .status
        .success());
    // The IR embedded by the CLI must agree with the explicit override.
    let recovered = tex2word::roundtrip::recover_ir(&std::fs::read(f.0.join("out.docx")).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(recovered.meta.columns, 1);
    for value in ["0", "-1", "9"] {
        std::fs::remove_file(f.0.join("out.docx")).unwrap_or(());
        let result = f.command().args(["--columns", value]).output().unwrap();
        assert!(!result.status.success(), "{value}");
        assert!(!f.0.join("out.docx").exists());
    }
    json::parse(&std::fs::read_to_string(f.0.join("report.json")).unwrap()).unwrap();
}

#[test]
fn resolved_layout_option_is_enforced_and_is_editable_only() {
    let f = Fixture::new();
    let missing = f
        .command()
        .args(["--resolved-layout", "missing.json"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("resolved layout"));
    assert!(!f.0.join("out.docx").exists());
    for mode in ["fidelity", "positioned"] {
        let result = f
            .command()
            .args(["--resolved-layout", "missing.json", "--mode", mode])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&result.stderr).contains("requires editable mode"));
    }
}
