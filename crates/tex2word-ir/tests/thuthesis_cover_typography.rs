//! Compare native cover metrics with the actual class's inherited font state.
use std::path::PathBuf;
use tex2word_ir::ClassPage;

fn group(source: &str, mut position: usize) -> (&str, usize) {
    while source
        .as_bytes()
        .get(position)
        .is_some_and(u8::is_ascii_whitespace)
    {
        position += 1;
    }
    assert_eq!(source.as_bytes().get(position), Some(&b'{'));
    let begin = position + 1;
    let mut depth = 1usize;
    position += 1;
    while depth > 0 {
        match source
            .as_bytes()
            .get(position)
            .expect("balanced source definition")
        {
            b'\\' => position += 2,
            b'{' => {
                depth += 1;
                position += 1;
            }
            b'}' => {
                depth -= 1;
                position += 1;
            }
            _ => position += 1,
        }
    }
    (&source[begin..position - 1], position)
}

fn definition<'a>(source: &'a str, declaration: &str) -> &'a str {
    let start = source
        .find(declaration)
        .unwrap_or_else(|| panic!("missing source {declaration}"))
        + declaration.len();
    group(source, start).0
}

fn bp(source: &str) -> f64 {
    source
        .trim()
        .strip_suffix("bp")
        .expect("class uses PostScript points")
        .parse()
        .unwrap()
}

fn native_metric(size_bp: f64, line_bp: f64) -> (i64, i64) {
    (
        (size_bp * 2.0).round() as i64,
        (line_bp * 20.0).round() as i64,
    )
}

fn explicit_before(source: &str, target: &str) -> (i64, i64) {
    let prefix = &source[..source.find(target).unwrap()];
    let start = prefix
        .rfind(r"\fontsize")
        .expect("explicit source fontsize")
        + r"\fontsize".len();
    let (size, end) = group(prefix, start);
    let (line, _) = group(prefix, end);
    native_metric(bp(size), bp(line))
}

fn default_multiplier(class: &str) -> f64 {
    let factory = definition(class, r"\def\thu@def@fontsize#1#2");
    assert!(factory.contains(r"\fontsize{#2}{##1\dimexpr #2}\selectfont"));
    let start = factory.find(r"\endcsname[1][").unwrap() + r"\endcsname[1][".len();
    factory[start..].split(']').next().unwrap().parse().unwrap()
}

fn named_before(class: &str, source: &str, name: &str, target: &str) -> (i64, i64) {
    let declaration = format!(r"\thu@def@fontsize{{{name}}}");
    let size = group(class, class.find(&declaration).unwrap() + declaration.len()).0;
    let prefix = &source[..source.find(target).unwrap()];
    let command = format!(r"\{name}");
    let after = &prefix[prefix.rfind(&command).unwrap() + command.len()..];
    let multiplier = after
        .strip_prefix('[')
        .map(|raw| raw.split(']').next().unwrap().parse().unwrap())
        .unwrap_or_else(|| default_multiplier(class));
    native_metric(bp(size), bp(size) * multiplier)
}

#[test]
fn native_cover_size_and_leading_follow_the_actual_class_definitions() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example/thuthesis.cls");
    let class = std::fs::read_to_string(path).unwrap();
    let zh = definition(&class, r"\newcommand\thu@titlepage@thesis");
    let zh_degree = definition(&class, r"\newcommand\thu@title@page@degree@category");
    let zh_date = definition(&class, r"\newcommand\thu@titlepage@date");
    let en = definition(&class, r"\newcommand\thu@titlepage@en@graduate@academic");
    let en_title = definition(&class, r"\newcommand\thu@titlepage@en@title");
    let en_degree = definition(&class, r"\newcommand\thu@titlepage@en@degree");
    let en_date = definition(&class, r"\newcommand\thu@titlepage@en@date");
    // These paragraphs inherit the surrounding sanhao setting; bold and
    // family declarations inside degree prose do not change its dimensions.
    assert!(!en_degree.contains(r"\fontsize") && !en_degree.contains(r"\sanhao"));
    let zh_title_metric = explicit_before(zh, r"\thu@title\par");
    let zh_degree_metric = explicit_before(zh_degree, r"\thu@degree@category");
    let zh_info_metric = explicit_before(zh, r"\thu@titlepage@info");
    let zh_date_metric = named_before(&class, zh_date, "sanhao", r"\thu@format@date");
    let en_title_metric = explicit_before(en_title, r"\thu@title@en\par");
    let en_body_metric = named_before(&class, en, "sanhao", r"\thu@titlepage@en@degree");
    let en_supervisor_metric = named_before(&class, en, "xiaosan", r"\thu@titlepage@en@supervisor");
    let en_date_metric = named_before(&class, en_date, "sanhao", r"\thu@format@date");
    for (language, metrics) in [
        (
            "zh",
            [
                zh_title_metric,
                zh_degree_metric,
                zh_info_metric,
                zh_date_metric,
            ],
        ),
        (
            "en",
            [
                en_title_metric,
                en_body_metric,
                en_supervisor_metric,
                en_date_metric,
            ],
        ),
    ] {
        let page = ClassPage {
            source_command: "maketitle".into(),
            profile: format!("thuthesis-graduate-cover-{language}-academic-v1"),
            ..Default::default()
        };
        for role in std::iter::once("title").chain(page.cover_roles().unwrap().iter().copied()) {
            let expected = match (language, role) {
                (_, "title") => metrics[0],
                (_, "date") => metrics[3],
                ("zh", "degree") => metrics[1],
                ("zh", _) => metrics[2],
                ("en", "supervisor" | "associate-supervisor" | "co-supervisor") => metrics[2],
                _ => metrics[1],
            };
            let actual = page.cover_layout(role).unwrap();
            assert_eq!(
                (actual.0, actual.1),
                expected,
                "{language} {role}: source font size and baseline"
            );
        }
    }
}
