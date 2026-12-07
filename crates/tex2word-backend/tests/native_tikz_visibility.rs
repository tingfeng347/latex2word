use tex2word_backend::tikz;

#[test]
fn actual_tex_transparent_paths_are_not_silently_made_opaque() {
    if tikz::which("latex").is_none() || tikz::which("dvisvgm").is_none() {
        assert!(
            std::env::var_os("T2W_REQUIRE_TIKZ").is_none(),
            "native TikZ tools required"
        );
        return;
    }
    let source = concat!(
        r"\begin{figure}\centering",
        r"\begin{tikzpicture}\fill[red,opacity=0] (0,0) rectangle (1,1);\end{tikzpicture}",
        r"\par\begin{tikzpicture}\fill[blue] (0,0) rectangle (1,1);\end{tikzpicture}",
        r"\end{figure}"
    );
    let converted = tikz::render_native_figure(source, "", ".", 5_029_200);
    assert!(
        converted.is_err(),
        "the bounded native subset must refuse unsupported TeX transparency rather than paint an opaque red rectangle"
    );
}
