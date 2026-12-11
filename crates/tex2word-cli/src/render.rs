//! Run a configured document renderer without going through a shell.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_RENDER_TEMP: AtomicU64 = AtomicU64::new(0);

/// Errors returned while invoking an external document renderer.
#[derive(Debug)]
pub enum RenderError {
    InvalidCommand(String),
    InputNotFound(String),
    InputOutputSame(String),
    InputIo(std::io::Error),
    OutputDirectoryIo(std::io::Error),
    Spawn(std::io::Error),
    OutputIo(std::io::Error),
    Failed(Option<i32>),
    OutputMissing(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCommand(message) => write!(f, "invalid renderer command: {message}"),
            Self::InputNotFound(path) => write!(f, "input DOCX not found: {path}"),
            Self::InputOutputSame(path) => {
                write!(f, "input and output resolve to the same file: {path}")
            }
            Self::InputIo(error) => write!(f, "could not read input DOCX: {error}"),
            Self::OutputDirectoryIo(error) => {
                write!(f, "could not create output directory: {error}")
            }
            Self::Spawn(error) => write!(f, "could not start renderer: {error}"),
            Self::OutputIo(error) => write!(f, "could not publish rendered PDF: {error}"),
            Self::Failed(Some(code)) => write!(f, "renderer exited with status {code}"),
            Self::Failed(None) => write!(f, "renderer was terminated without an exit code"),
            Self::OutputMissing(path) => {
                write!(
                    f,
                    "renderer succeeded but did not create output PDF: {path}"
                )
            }
        }
    }
}

impl std::error::Error for RenderError {}

/// Render input to output by executing a tokenized command template.
///
/// The first template token is the executable. The template must include the
/// {input} and {output} placeholders; {output_dir} is also available. Tokens are
/// passed directly to the process, so no shell expansion, pipeline, or
/// redirection is performed. Quotes group whitespace in the template.
pub fn render_docx(command: &str, input: &Path, output: &Path) -> Result<(), RenderError> {
    let input_display = input.display().to_string();
    let metadata = std::fs::metadata(input).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            RenderError::InputNotFound(input_display.clone())
        } else {
            RenderError::InputIo(error)
        }
    })?;
    if !metadata.is_file() {
        return Err(RenderError::InvalidCommand(format!(
            "input is not a regular file: {input_display}"
        )));
    }
    if paths_refer_to_same_file(input, output, &metadata) {
        return Err(RenderError::InputOutputSame(input_display));
    }

    let tokens = tokenize(command)?;
    if tokens.is_empty() {
        return Err(RenderError::InvalidCommand(
            "expected an executable and its arguments".into(),
        ));
    }
    if tokens[0].is_empty() {
        return Err(RenderError::InvalidCommand(
            "executable name must not be empty".into(),
        ));
    }
    if tokens[0].contains('{') || tokens[0].contains('}') {
        return Err(RenderError::InvalidCommand(
            "placeholders are only supported in arguments, not the executable".into(),
        ));
    }
    let input_path = input.as_os_str();
    let output_dir_path = output.parent().unwrap_or_else(|| Path::new("."));
    let output_dir = output_dir_path.as_os_str();
    let has_input = tokens.iter().skip(1).any(|token| token.contains("{input}"));
    let has_output = tokens
        .iter()
        .skip(1)
        .any(|token| token.contains("{output}") && !token.contains("{output_dir}"));
    if !has_input || !has_output {
        return Err(RenderError::InvalidCommand(
            "arguments must include both {input} and {output} placeholders".into(),
        ));
    }
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(RenderError::OutputDirectoryIo)?;
    }
    let staging_output = unique_sibling(output, "render", "pdf");
    let output_path = staging_output.as_os_str();
    let mut command_args = Vec::with_capacity(tokens.len().saturating_sub(1));
    for token in tokens.iter().skip(1) {
        let (expanded, _, _) = expand_token(token, input_path, output_path, output_dir);
        command_args.push(expanded);
    }

    let mut process = Command::new(&tokens[0]);
    process.args(command_args);
    let status = match process.status() {
        Ok(status) => status,
        Err(error) => {
            let _ = std::fs::remove_file(&staging_output);
            return Err(RenderError::Spawn(error));
        }
    };
    if !status.success() {
        let _ = std::fs::remove_file(&staging_output);
        return Err(RenderError::Failed(status.code()));
    }
    if !staging_output.is_file() {
        let _ = std::fs::remove_file(&staging_output);
        return Err(RenderError::OutputMissing(output.display().to_string()));
    }
    if let Err(error) = publish_output(&staging_output, output) {
        let _ = std::fs::remove_file(&staging_output);
        return Err(error);
    }
    Ok(())
}

fn paths_refer_to_same_file(
    input: &Path,
    output: &Path,
    input_metadata: &std::fs::Metadata,
) -> bool {
    let Ok(output_metadata) = std::fs::metadata(output) else {
        return false;
    };
    if !output_metadata.is_file() {
        return false;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if input_metadata.dev() == output_metadata.dev()
            && input_metadata.ino() == output_metadata.ino()
        {
            return true;
        }
    }

    match (input.canonicalize(), output.canonicalize()) {
        (Ok(input), Ok(output)) => input == output,
        _ => false,
    }
}

fn unique_sibling(path: &Path, purpose: &str, extension: &str) -> std::path::PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path.file_stem().unwrap_or_else(|| OsStr::new("render"));
    loop {
        let serial = NEXT_RENDER_TEMP.fetch_add(1, Ordering::Relaxed);
        let mut name = OsString::from(".");
        name.push(stem);
        name.push(format!(
            ".tex2word-{purpose}-{}-{serial}.{extension}",
            std::process::id()
        ));
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
}

fn publish_output(staging: &Path, output: &Path) -> Result<(), RenderError> {
    if !output.exists() {
        return std::fs::rename(staging, output).map_err(RenderError::OutputIo);
    }
    if !output.is_file() {
        return Err(RenderError::InvalidCommand(format!(
            "output path is not a regular file: {}",
            output.display()
        )));
    }

    // Moving the old result aside keeps replacement workable on platforms
    // where rename does not overwrite an existing destination.
    let backup = unique_sibling(output, "backup", "pdf");
    std::fs::rename(output, &backup).map_err(RenderError::OutputIo)?;
    if let Err(error) = std::fs::rename(staging, output) {
        let _ = std::fs::rename(&backup, output);
        return Err(RenderError::OutputIo(error));
    }
    std::fs::remove_file(backup).map_err(RenderError::OutputIo)
}

/// Split the command template on unquoted whitespace. This is intentionally a
/// small, platform-neutral tokenizer, not a shell: metacharacters remain plain
/// argument text and no environment variables are expanded.
fn tokenize(command: &str) -> Result<Vec<String>, RenderError> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }

    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote = Quote::None;
    let mut started = false;
    let mut chars = command.chars().peekable();
    while let Some(character) = chars.next() {
        match (quote, character) {
            (Quote::None, '\'') => {
                quote = Quote::Single;
                started = true;
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                started = true;
            }
            (Quote::Single, '\'') => quote = Quote::None,
            (Quote::Double, '"') => quote = Quote::None,
            (Quote::None, c) if c.is_whitespace() => {
                if started {
                    tokens.push(std::mem::take(&mut token));
                    started = false;
                }
            }
            (Quote::None, '\\') | (Quote::Double, '\\') => {
                match chars.peek().copied() {
                    Some(next)
                        if next.is_whitespace() || next == '\'' || next == '"' || next == '\\' =>
                    {
                        token.push(chars.next().expect("peeked character"));
                    }
                    _ => token.push('\\'),
                }
                started = true;
            }
            (_, c) => {
                token.push(c);
                started = true;
            }
        }
    }
    if quote != Quote::None {
        return Err(RenderError::InvalidCommand(
            "unmatched quote in command template".into(),
        ));
    }
    if started {
        tokens.push(token);
    }
    Ok(tokens)
}

fn expand_token(
    token: &str,
    input: &OsStr,
    output: &OsStr,
    output_dir: &OsStr,
) -> (OsString, bool, bool) {
    let placeholder = match token {
        "{input}" => Some((input.to_os_string(), true, false)),
        "{output}" => Some((output.to_os_string(), false, true)),
        "{output_dir}" => Some((output_dir.to_os_string(), false, false)),
        _ => None,
    };
    if let Some((value, has_input, has_output)) = placeholder {
        return (value, has_input, has_output);
    }

    let input_text = input.to_string_lossy();
    let output_text = output.to_string_lossy();
    let output_dir_text = output_dir.to_string_lossy();
    let has_input = token.contains("{input}");
    let has_output = token.contains("{output}") && !token.contains("{output_dir}");
    let expanded = token
        .replace("{input}", &input_text)
        .replace("{output_dir}", &output_dir_text)
        .replace("{output}", &output_text);
    (OsString::from(expanded), has_input, has_output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_quotes_and_preserves_shell_metacharacters_as_plain_text() {
        assert_eq!(
            tokenize(r#"renderer --title 'two words' --output="{output}" | cat"#).unwrap(),
            [
                "renderer",
                "--title",
                "two words",
                "--output={output}",
                "|",
                "cat"
            ]
        );
    }

    #[test]
    fn preserves_backslashes_in_quoted_windows_executable_paths() {
        assert_eq!(
            tokenize(r#""C:\Program Files\Writer\render.exe" {input} {output}"#).unwrap(),
            [
                r#"C:\Program Files\Writer\render.exe"#,
                "{input}",
                "{output}"
            ]
        );
    }

    #[test]
    fn rejects_unmatched_quotes() {
        assert!(matches!(
            tokenize("renderer 'unfinished"),
            Err(RenderError::InvalidCommand(_))
        ));
    }

    #[test]
    fn expands_placeholders_without_splitting_paths() {
        let (arg, has_input, has_output) = expand_token(
            "--input={input}",
            OsStr::new("folder with spaces/in.docx"),
            OsStr::new("out folder/out.pdf"),
            OsStr::new("out folder"),
        );
        assert_eq!(arg, OsStr::new("--input=folder with spaces/in.docx"));
        assert!(has_input);
        assert!(!has_output);
    }

    #[test]
    fn rejects_the_same_existing_file_through_relative_path_aliases() {
        let temp = Path::new(".").join(format!(
            "tex2word-render-same-file-{}-{}",
            std::process::id(),
            NEXT_RENDER_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&temp).unwrap();
        let input = temp.join("input.docx");
        std::fs::write(&input, b"docx").unwrap();
        let alias = temp.join(".").join("input.docx");
        let error = render_docx("", &input, &alias).unwrap_err();
        assert!(matches!(error, RenderError::InputOutputSame(_)));
        let _ = std::fs::remove_dir_all(temp);
    }
}
