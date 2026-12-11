use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Result<Self, super::FidelityError> {
        let root = std::env::temp_dir();
        for _ in 0..100 {
            let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("tex2word-fidelity-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(super::FidelityError(format!("{}: {e}", path.display()))),
            }
        }
        Err(super::FidelityError(
            "could not allocate a unique temporary directory".into(),
        ))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn compile_source(
    source: &str,
    base_dir: &str,
    output_dir: &Path,
    jobname: &str,
) -> Result<String, super::FidelityError> {
    validate_jobname(jobname)?;
    let engine = select_engine(source)?;
    let tex_path = output_dir.join(format!("{jobname}.tex"));
    std::fs::write(&tex_path, source)
        .map_err(|e| super::FidelityError(format!("cannot write temporary TeX source: {e}")))?;

    for pass in 1..=2 {
        let result = Command::new(&engine)
            .arg("-interaction=nonstopmode")
            .arg("-halt-on-error")
            .arg("-file-line-error")
            .arg("-synctex=1")
            .arg("-no-shell-escape")
            .arg(format!("-jobname={jobname}"))
            .arg(format!("-output-directory={}", output_dir.display()))
            .arg(&tex_path)
            .current_dir(base_dir)
            .output()
            .map_err(|e| {
                super::FidelityError(format!(
                    "cannot run {engine}; install a TeX Live engine: {e}"
                ))
            })?;
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        let tail = format!("{stdout}\n{stderr}");
        if !result.status.success() {
            return Err(super::FidelityError(format!(
                "{engine} failed on pass {pass}: {}",
                tail.chars()
                    .rev()
                    .take(5000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            )));
        }
    }
    let pdf = output_dir.join(format!("{jobname}.pdf"));
    if !pdf.is_file() {
        return Err(super::FidelityError(format!(
            "{engine} succeeded but did not produce {}",
            pdf.display()
        )));
    }
    Ok(engine)
}

fn validate_jobname(jobname: &str) -> Result<(), super::FidelityError> {
    if jobname.is_empty()
        || jobname == "."
        || jobname == ".."
        || jobname.contains('/')
        || jobname.contains('\\')
    {
        return Err(super::FidelityError(format!(
            "invalid TeX job name {jobname:?}"
        )));
    }
    Ok(())
}

fn select_engine(source: &str) -> Result<String, super::FidelityError> {
    if let Ok(engine) = std::env::var("TEX2WORD_FIDELITY_ENGINE") {
        if !matches!(engine.as_str(), "xelatex" | "lualatex" | "pdflatex") {
            return Err(super::FidelityError(format!(
                "unsupported TEX2WORD_FIDELITY_ENGINE={engine:?}; choose xelatex, lualatex, or pdflatex"
            )));
        }
        return Ok(engine);
    }
    let required = if ["fontspec", "xeCJK", "unicode-math", "polyglossia"]
        .iter()
        .any(|package| source.contains(package))
    {
        Some("xelatex")
    } else if source.contains("\\directlua") {
        Some("lualatex")
    } else {
        None
    };
    if let Some(engine) = required {
        return Ok(engine.to_string());
    }
    for engine in ["xelatex", "lualatex", "pdflatex"] {
        if Command::new(engine).arg("--version").output().is_ok() {
            return Ok(engine.to_string());
        }
    }
    Err(super::FidelityError(
        "no TeX engine found (tried xelatex, lualatex, and pdflatex)".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_tex_job_names_but_rejects_path_components() {
        assert!(validate_jobname("paper-main").is_ok());
        assert!(validate_jobname("paper/main").is_err());
        assert!(validate_jobname(r"paper\main").is_err());
        assert!(validate_jobname("..").is_err());
    }
}
