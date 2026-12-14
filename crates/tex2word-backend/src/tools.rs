/// The Python baseline has no external rasterizer or TikZ engine. Its golden
/// suite must be independent of the tools installed on the developer's PATH.
pub fn which(name: &str) -> Option<String> {
    if std::env::var_os("TEX2WORD_NO_EXTERNAL_TOOLS").is_some() {
        return None;
    }
    tex2word_ir::pyos::which(name).map(|path| path.to_string_lossy().into_owned())
}
