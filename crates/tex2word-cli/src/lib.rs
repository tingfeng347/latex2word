//! Reusable helpers exposed by the `tex2word` command-line package.

pub mod iterate;
pub mod render;

pub use iterate::{
    run_iterations, BoundedAction, ComparisonScore, IterationError, IterationReport,
    IterationRound, RepairPatch,
};
pub use render::{render_docx, RenderError};
