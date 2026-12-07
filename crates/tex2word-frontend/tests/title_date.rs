use tex2word_frontend::parser::parse_document;

#[test]
fn custom_title_without_date_does_not_invent_today() {
    let source = r"
\documentclass{article}
\renewcommand{\@maketitle}{\vbox{\@title\par\@author}}
\title{A paper}\author{An author}
\begin{document}\maketitle Body.\end{document}
";
    let (document, _) = parse_document(source, ".", None).unwrap();
    assert!(document.meta.date.is_none(), "{:?}", document.meta.date);
}

#[test]
fn article_and_custom_title_using_date_keep_the_default() {
    for title_definition in [
        "",
        r"\renewcommand{\@maketitle}{\@title\par\@author\par\@date}",
    ] {
        let source = format!(
            r"\documentclass{{article}}{title_definition}\title{{A paper}}\begin{{document}}\maketitle Body.\end{{document}}"
        );
        let (document, _) = parse_document(&source, ".", None).unwrap();
        assert!(document.meta.date.is_some());
    }
}

#[test]
fn ieee_title_does_not_inherit_articles_default_today() {
    let source = r"\documentclass[conference]{IEEEtran}\title{A paper}
\author{An author}\begin{document}\maketitle Body.\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    assert!(document.meta.date.is_none(), "{:?}", document.meta.date);
}
