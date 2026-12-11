//! Source decoding is exercised through the same file entry point as the CLI.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tex2word::{convert_file, ConvertOptions};
use tex2word_ooxml::zip::Archive;

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "t2w-source-encoding-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn convert_xml(&self, input: &Path) -> Result<String, tex2word::Error> {
        let output = self.0.join("output.docx");
        let (_, result) = convert_file(
            input.to_str().unwrap(),
            Some(output.to_str().unwrap()),
            &ConvertOptions::default(),
        )?;
        let archive = Archive::new(&result.docx).unwrap();
        Ok(String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn decodes_explicit_latin1_main_source_without_losing_characters() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\usepackage[latin1]{inputenc}\n\\begin{document}Gr\xfc\xdfe.\\end{document}",
    );
    let xml = project.convert_xml(&main).expect("declared Latin-1 source");
    assert!(xml.contains("Grüße."), "{xml}");
}

#[test]
fn input_and_nested_include_inherit_the_declared_source_encoding() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\usepackage[latin1]{inputenc}\n\\begin{document}\\input{chapters/first}\\end{document}",
    );
    project.write(
        "chapters/first.tex",
        b"Gr\xfc\xdfe. \\include{chapters/second}",
    );
    project.write("chapters/second.tex", b"Caf\xe9.");
    let xml = project
        .convert_xml(&main)
        .expect("inherited Latin-1 inputs");
    assert!(xml.contains("Grüße."), "{xml}");
    assert!(xml.contains("Café."), "{xml}");
}

#[test]
fn decodes_explicit_windows_1252_as_windows_1252_not_latin1() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\usepackage[ansinew]{inputenc}\n\\begin{document}\x93Price \x80 5\x94\\end{document}",
    );
    let xml = project
        .convert_xml(&main)
        .expect("declared Windows-1252 source");
    assert!(xml.contains("“Price € 5”"), "{xml}");
}

#[test]
fn strips_utf8_bom_from_main_and_included_source() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\xef\xbb\xbf\\documentclass{article}\n\\begin{document}\\input{body}\\end{document}",
    );
    project.write("body.tex", "\u{feff}Hello, 世界.".as_bytes());
    let xml = project.convert_xml(&main).expect("UTF-8 BOM source");
    assert!(xml.contains("Hello, 世界."), "{xml}");
    assert!(!xml.contains('\u{feff}'), "unexpected BOM in DOCX: {xml}");
}

#[test]
fn undeclared_invalid_bytes_fail_with_the_input_path() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\begin{document}Bad \xff.\\end{document}",
    );
    let error = project
        .convert_xml(&main)
        .expect_err("do not guess an encoding");
    let message = error.to_string();
    assert!(message.contains("main.tex"), "missing path: {message}");
    assert!(
        message.to_lowercase().contains("encoding"),
        "missing encoding diagnostic: {message}"
    );
}

#[test]
fn commented_encoding_declaration_does_not_authorize_legacy_bytes() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n% \\usepackage[latin1]{inputenc}\n\\begin{document}Bad \xff.\\end{document}",
    );
    assert!(project.convert_xml(&main).is_err());
}

#[test]
fn utf8_declaration_does_not_silently_fallback_to_latin1() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\usepackage[utf8]{inputenc}\n\\begin{document}Bad \xff.\\end{document}",
    );
    assert!(project.convert_xml(&main).is_err());
}

#[test]
fn a_bom_override_is_inherited_by_further_nested_inputs() {
    let project = Project::new();
    let main = project.write(
        "main.tex",
        b"\\documentclass{article}\n\\usepackage[latin1]{inputenc}\n\\begin{document}\\input{utf8}\\end{document}",
    );
    project.write("utf8.tex", "\u{feff}\\input{nested}".as_bytes());
    project.write("nested.tex", "Café 世界.".as_bytes());
    let xml = project
        .convert_xml(&main)
        .expect("BOM changes inherited encoding");
    assert!(xml.contains("Café 世界."), "{xml}");
    assert!(!xml.contains("CafÃ"), "mojibake: {xml}");
}

#[test]
fn decodes_bom_marked_utf16_sources_in_both_byte_orders() {
    for little_endian in [true, false] {
        let project = Project::new();
        let source = "\\documentclass{article}\r\n\\begin{document}Unicode 世界.\\end{document}";
        let mut bytes = if little_endian {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for unit in source.encode_utf16() {
            bytes.extend(if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        let main = project.write("main.tex", &bytes);
        let xml = project
            .convert_xml(&main)
            .expect("BOM marked UTF-16 source");
        assert!(xml.contains("Unicode 世界."), "{xml}");
    }
}

#[test]
fn unknown_named_encoding_and_conflicting_bom_fail_explicitly() {
    let project = Project::new();
    let main = project.write("main.tex", b"\\documentclass{article}\n\\usepackage[koi8-r]{inputenc}\n\\begin{document}Text.\\end{document}");
    let error = project
        .convert_xml(&main)
        .expect_err("unsupported declaration");
    assert!(error.to_string().contains("koi8-r"), "{error}");
    project.write("main.tex", b"\xef\xbb\xbf\\documentclass{article}\n\\usepackage[latin1]{inputenc}\n\\begin{document}Text.\\end{document}");
    let error = project.convert_xml(&main).expect_err("conflicting BOM");
    assert!(error.to_string().contains("BOM conflicts"), "{error}");
}

#[test]
fn inputenc_options_can_span_commented_preamble_lines() {
    let project = Project::new();
    let main = project.write("main.tex", b"\\documentclass{article}\n\\usepackage[% file encoding\nlatin1% option end\n]{% package\ninputenc}\n\\begin{document}Caf\xe9.\\end{document}");
    let xml = project
        .convert_xml(&main)
        .expect("comments in inputenc options");
    assert!(xml.contains("Café."), "{xml}");
}

#[test]
fn unused_macro_definition_is_not_an_active_encoding_declaration() {
    let project = Project::new();
    let main = project.write("main.tex", b"\\documentclass{article}\n\\newcommand{\\example}{\\usepackage[latin1]{inputenc}}\n\\begin{document}Bad \xff.\\end{document}");
    assert!(
        project.convert_xml(&main).is_err(),
        "an unused definition must not enable Latin-1"
    );
}

#[test]
fn legacy_decoding_does_not_change_utf8_only_read_text_error_handling() {
    use tex2word::ir::pyos::{self, Errors};
    let project = Project::new();
    let path = project.write("legacy.tex", b"\\usepackage[latin1]{inputenc}\nCaf\xe9.");
    assert!(pyos::read_text(path.to_str().unwrap(), Errors::Strict).is_err());
    let ignored = pyos::read_text(path.to_str().unwrap(), Errors::Ignore).unwrap();
    assert!(ignored.ends_with("Caf."), "{ignored}");
    let replaced = pyos::read_text(path.to_str().unwrap(), Errors::Replace).unwrap();
    assert!(replaced.ends_with("Caf\u{fffd}."), "{replaced}");
    let decoded = pyos::read_tex_source(path.to_str().unwrap(), Errors::Strict).unwrap();
    assert!(decoded.ends_with("Café."), "{decoded}");
}

#[test]
fn temporary_source_encoding_round_trips_legacy_bytes_without_mojibake() {
    use tex2word::ir::pyos::{self, Errors};
    let project = Project::new();
    for (name, original) in [
        (
            "latin1.tex",
            b"\\usepackage[latin1]{inputenc}\nGr\xfc\xdfe.".as_slice(),
        ),
        (
            "windows.tex",
            b"\\usepackage[cp1252]{inputenc}\n\x93Price \x80 5\x94".as_slice(),
        ),
    ] {
        let input = project.write(name, original);
        let decoded = pyos::read_tex_source(input.to_str().unwrap(), Errors::Strict).unwrap();
        let reencoded = pyos::encode_tex_source(&decoded).unwrap();
        assert_eq!(reencoded, original);
    }
}

#[test]
fn temporary_source_encoding_rejects_unrepresentable_characters_and_bom_conflicts() {
    use tex2word::ir::pyos;
    for source in [
        "\\usepackage[latin1]{inputenc}\n世界",
        "\\usepackage[cp1252]{inputenc}\n🙂",
    ] {
        let error = pyos::encode_tex_source(source).unwrap_err();
        assert!(
            error.to_string().contains("cannot be represented"),
            "{error}"
        );
    }
    let error =
        pyos::encode_tex_source("\u{feff}\\usepackage[latin1]{inputenc}\nText.").unwrap_err();
    assert!(error.to_string().contains("BOM conflicts"), "{error}");
}

#[test]
#[ignore = "requires pdflatex and a PDF geometry backend"]
fn fidelity_preserves_declared_latin1_in_semantic_and_compiled_text() {
    let project = Project::new();
    let main = project.write("main.tex", b"\\documentclass{article}\n\\usepackage[latin1]{inputenc}\n\\usepackage[T1]{fontenc}\n\\begin{document}Gr\xfc\xdfe.\\end{document}");
    let output = project.0.join("fidelity.docx");
    let (_, result, report) = tex2word::fidelity::convert_file_fidelity(
        main.to_str().unwrap(),
        Some(output.to_str().unwrap()),
        &ConvertOptions::default(),
    )
    .expect("legacy source must compile without UTF-8/Latin-1 mojibake");
    assert_eq!(report.engine, "pdflatex");
    let archive = Archive::new(&result.docx).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    assert!(xml.contains("Grüße."), "{xml}");
    let rendered_text: String = report
        .layout
        .pages
        .iter()
        .flat_map(|p| &p.glyphs)
        .map(|g| g.text.as_str())
        .collect();
    assert!(
        rendered_text.contains("Grüße."),
        "compiled PDF text: {rendered_text}"
    );
    assert!(
        !rendered_text.contains("GrÃ"),
        "compiled PDF mojibake: {rendered_text}"
    );
}
