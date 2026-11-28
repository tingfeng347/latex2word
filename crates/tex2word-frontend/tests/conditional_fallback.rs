use tex2word_frontend::macros::expand_macros;

#[test]
fn ordinary_commands_do_not_execute_xparse_presence_tests() {
    let source = r"\newcommand{\fragment}{\IfValueTF}\fragment";
    assert_eq!(expand_macros(source, "."), r"\IfValueTF");
    let source = r"\newcommand{\fragment}[1]{\IfNoValueF{#1}}\fragment{x}";
    assert_eq!(expand_macros(source, "."), r"\IfNoValueF{x}");
}

#[test]
fn missing_or_unbraced_conditional_branches_preserve_all_remaining_text() {
    for (body, expected) in [
        (r"\IfValueTF{#1}{yes}", r"\IfValueTF{x}{yes}"),
        (
            r"\IfNoValueF{#1}\unknown tail",
            r"\IfNoValueF{x}\unknown tail",
        ),
        (r"\IfInteger{1}{yes}", r"\IfInteger{1}{yes}"),
        (r"\IfEqCase{1}{{1}{yes}{2}}", r"\IfEqCase{1}{{1}{yes}{2}}"),
    ] {
        let source = format!(r"\NewDocumentCommand{{\fragment}}{{m}}{{{body}}}\fragment{{x}}");
        assert_eq!(expand_macros(&source, "."), expected, "{source}");
    }
}

#[test]
fn xstring_tests_with_unresolved_control_sequences_stay_visible() {
    let source = r"\newcommand{\fragment}{\IfInteger{\unknown}{yes}{no}}\fragment";
    assert_eq!(expand_macros(source, "."), r"\IfInteger{\unknown}{yes}{no}");
}

#[test]
fn optional_brace_arguments_distinguish_absent_empty_and_supplied_values() {
    let source = r"\NewDocumentCommand{\amount}{g}{\IfNoValueTF{#1}{percentage points}{#1pp}\xspace}\amount{3} (\amount) [\amount{}]";
    assert_eq!(
        expand_macros(source, "."),
        r"3pp\xspace (percentage points\xspace) [pp\xspace]"
    );
    let source = r"\NewDocumentCommand{\amount}{G{default}}{[#1]}\amount{value} \amount";
    assert_eq!(expand_macros(source, "."), "[value] [default]");
}
