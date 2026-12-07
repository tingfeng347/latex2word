use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, Element};
use tex2word_ooxml::zip::Archive;

fn effective_level(numbering: &Element, num_id: &str, level: &str) -> Element {
    let num = numbering
        .findall(&qn("w:num"))
        .into_iter()
        .find(|n| n.get(&qn("w:numId")) == Some(num_id))
        .unwrap();
    if let Some(lvl) = num
        .findall(&qn("w:lvlOverride"))
        .into_iter()
        .find(|n| n.get(&qn("w:ilvl")) == Some(level))
        .and_then(|n| n.find(&qn("w:lvl")))
    {
        return lvl.clone();
    }
    let abstract_id = num
        .find(&qn("w:abstractNumId"))
        .unwrap()
        .get(&qn("w:val"))
        .unwrap();
    numbering
        .findall(&qn("w:abstractNum"))
        .into_iter()
        .find(|n| n.get(&qn("w:abstractNumId")) == Some(abstract_id))
        .unwrap()
        .findall(&qn("w:lvl"))
        .into_iter()
        .find(|n| n.get(&qn("w:ilvl")) == Some(level))
        .unwrap()
        .clone()
}

fn level_for(source: &str, text: &str) -> (String, Element) {
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let zip = Archive::new(&result.docx).unwrap();
    let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
    let numbering = fromstring(&zip.read("word/numbering.xml").unwrap()).unwrap();
    let p = doc
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|p| p.itertext() == text)
        .unwrap();
    let props = p.find(&qn("w:pPr")).unwrap().find(&qn("w:numPr")).unwrap();
    let level = props
        .find(&qn("w:ilvl"))
        .unwrap()
        .get(&qn("w:val"))
        .unwrap();
    let id = props
        .find(&qn("w:numId"))
        .unwrap()
        .get(&qn("w:val"))
        .unwrap();
    (level.to_string(), effective_level(&numbering, id, level))
}

#[test]
fn enumerate_inside_itemize_keeps_first_enumeration_counter() {
    let (indent, level) = level_for(
        r"\documentclass{article}\begin{document}\begin{itemize}\item Outer
\begin{enumerate}\item Inner\item Next\end{enumerate}\end{itemize}\end{document}",
        "Inner",
    );
    assert_eq!(
        indent, "1",
        "the nested list must remain structurally nested"
    );
    assert_eq!(
        level.find(&qn("w:numFmt")).unwrap().get(&qn("w:val")),
        Some("decimal")
    );
    assert_eq!(
        level.find(&qn("w:lvlText")).unwrap().get(&qn("w:val")),
        Some("%2.")
    );
}

#[test]
fn intervening_itemize_does_not_advance_enumeration_counter_depth() {
    let (indent, level) = level_for(
        r"\documentclass{article}\begin{document}\begin{enumerate}\item Outer
\begin{itemize}\item Middle\begin{enumerate}\item Deep\end{enumerate}
\end{itemize}\end{enumerate}\end{document}",
        "Deep",
    );
    assert_eq!(indent, "2");
    assert_eq!(
        level.find(&qn("w:numFmt")).unwrap().get(&qn("w:val")),
        Some("lowerLetter")
    );
    assert_eq!(
        level.find(&qn("w:lvlText")).unwrap().get(&qn("w:val")),
        Some("(%3)")
    );
}

#[test]
fn unicode_bullet_never_forces_a_legacy_symbol_font() {
    let (_, level) = level_for(
        r"\documentclass{article}\begin{document}\begin{itemize}\item Bullet\end{itemize}\end{document}",
        "Bullet",
    );
    let fonts = level.iter(Some(&qn("w:rFonts")));
    assert!(
        !fonts.iter().any(|font| ["w:ascii", "w:hAnsi"]
            .iter()
            .any(|key| { matches!(font.get(&qn(key)), Some("Symbol" | "Wingdings")) })),
        "Unicode bullets must use Unicode font mapping: {level:?}"
    );
}
