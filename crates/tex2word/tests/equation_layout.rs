use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;
use tex2word_ooxml::zip::Archive;

#[test]
fn numbered_equation_tabs_follow_the_source_text_width() {
    for (width, center, right) in [("5.5in", "3960", "7920"), ("6in", "4320", "8640")] {
        let source = format!(
            r"\documentclass{{article}}
\usepackage[letterpaper,textwidth={width}]{{geometry}}
\begin{{document}}\begin{{equation}}E=mc^2\label{{eq:energy}}\end{{equation}}
See equation \eqref{{eq:energy}}.\end{{document}}"
        );
        let converted = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let xml = archive.read("word/document.xml").unwrap();
        let root = fromstring(&xml).unwrap();
        let tabs: Vec<_> = root
            .iter(Some(&qn("w:tab")))
            .into_iter()
            .filter(|node| node.get(&qn("w:pos")).is_some())
            .collect();
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].get(&qn("w:pos")), Some(center), "{width}");
        assert_eq!(tabs[1].get(&qn("w:pos")), Some(right), "{width}");
        assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 1);
        assert!(tex2word_validate::validate_docx(&converted.docx)
            .unwrap()
            .is_empty());
    }
}
