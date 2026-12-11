use tex2word_frontend::macros::expand_macros;

#[test]
fn incomplete_recursive_condition_preserves_its_original_call() {
    let source =
        r"\NewDocumentCommand{\IfNoValueF}{m}{\IfNoValueF{#1}\IfNoValueF{#1}}\IfNoValueF{x}";
    assert_eq!(expand_macros(source, "."), r"\IfNoValueF{x}");
}

#[test]
fn recursive_argument_growth_preserves_its_original_call() {
    let source = r"\newcommand{\loop}[1]{\loop{#1#1}}\loop{x}";
    assert_eq!(expand_macros(source, "."), r"\loop{x}");
}

#[test]
fn delimited_recursion_preserves_its_original_call() {
    let source = r"\def\loop#1;{\loop#1#1;}\loop x;";
    assert_eq!(expand_macros(source, "."), r"\loop x;");
}

#[test]
fn self_replicating_ordinary_macros_preserve_the_original_call() {
    let source = r"\newcommand{\loop}{\loop\loop}\loop";
    assert_eq!(expand_macros(source, "."), r"\loop");
}

#[test]
fn mutually_recursive_macros_preserve_the_original_call() {
    let source = r"\newcommand{\a}{\b}\newcommand{\b}{\a}\a";
    assert_eq!(expand_macros(source, "."), r"\a");
}

#[test]
fn finite_expansion_keeps_large_unicode_documents() {
    let text = "中文正文。".repeat(20_000);
    let source = format!("\\newcommand{{\\pair}}[1]{{#1#1}}{text}\\pair{{有效}}");
    assert_eq!(expand_macros(&source, "."), format!("{text}有效有效"));
}
