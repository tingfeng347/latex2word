//! Reusable helpers exposed by the `tex2word` command-line package.

pub mod render;

pub use render::{render_docx, RenderError};
