//! The IR node types — a one-to-one mirror of the Python reference's `ir.py`.
//!
//! Every dataclass there is a struct here with the same fields, the same
//! defaults and the same JSON form (`{"@type": "<ClassName>", <fields>}`), so a
//! document serialised by either implementation deserialises in the other.
//! Python's `Literal[...]`-typed fields stay plain strings, because the
//! reference itself stores values outside the declared literals (a label kind
//! of `"algorithm"`, say); the accepted values are listed on each field.

use crate::dict::Dict;
use crate::json::{FromJson, JsonError, ToJson, Value};

/// Look up an object key (helper for the generated `from_json`).
fn lookup<'a>(obj: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

macro_rules! node {
    (
        $(#[$meta:meta])*
        $name:ident {
            $(
                $(#[$fmeta:meta])*
                $field:ident : $ty:ty = $json:literal => $default:expr
                $(; omit_none = $omit_none:literal)?
                $(; omit_false = $omit_false:literal)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $( $field: $default, )* }
            }
        }

        impl $name {
            /// The JSON discriminator (`@type`) — the Python class name.
            pub const TYPE: &'static str = stringify!($name);
        }

        impl ToJson for $name {
            #[allow(unused_mut)]
            fn to_json(&self) -> Value {
                let mut obj: Vec<(String, Value)> =
                    vec![("@type".to_string(), Value::Str(stringify!($name).to_string()))];
                $(
                    let value = self.$field.to_json();
                    let omit_none = false $(|| $omit_none)?;
                    let omit_false = false $(|| $omit_false)?;
                    if !(omit_none && matches!(value, Value::Null))
                        && !(omit_false && matches!(value, Value::Bool(false))) {
                        obj.push(($json.to_string(), value));
                    }
                )*
                Value::Object(obj)
            }
        }

        impl FromJson for $name {
            #[allow(unused_variables, unused_mut)]
            fn from_json(v: &Value) -> Result<Self, JsonError> {
                let obj = v.as_object().ok_or_else(|| {
                    JsonError::new(concat!("expected an object for ", stringify!($name)))
                })?;
                let mut out = Self::default();
                $(
                    if let Some(x) = lookup(obj, $json) {
                        out.$field = FromJson::from_json(x).map_err(|e| {
                            JsonError::new(format!(
                                "{}.{}: {}", stringify!($name), $json, e
                            ))
                        })?;
                    }
                )*
                Ok(out)
            }
        }
    };
}

// --------------------------------------------------------------------------- //
// Inline nodes
// --------------------------------------------------------------------------- //

node! {
    /// A run of literal text.
    Text {
        value: String = "value" => String::new(),
    }
}

node! {
    /// A styled span. `kind` is one of `italic`, `upright`, `bold`, `underline`,
    /// `smallcaps`, `typewriter`, `superscript`, `subscript`, `strike`,
    /// `highlight` (JSON field `kind_`).
    Emphasis {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        kind: String = "kind_" => "italic".into(),
    }
}

node! {
    /// Inline math carrying the raw (macro-expanded) LaTeX source.
    Math {
        latex: String = "latex" => String::new(),
    }
}

/// A cross-reference (`\ref`/`\eqref`/`\cref`/`\pageref`/…). `bookmark` is
/// filled in by the cross-reference pass. `style` is `plain` (bare number),
/// `abbrev` (`fig. N`) or `full` (`Figure N`).
///
/// `equation_bare` is an implementation detail. It preserves the distinction
/// between ordinary `\ref{eq:...}` and `\eqref{eq:...}` without changing the
/// Python-compatible JSON shape of the IR: both references have
/// `ref_kind="equation"` after resolution, while only `\eqref` renders
/// parentheses.
#[derive(Debug, Clone, PartialEq)]
pub struct Ref {
    pub key: String,
    /// `generic`, `equation`, `figure`, `table`, `section`, `theorem`,
    /// `page`, `name`, `listitem` (and `algorithm` once resolved).
    pub ref_kind: String,
    pub bookmark: Option<String>,
    pub style: String,
    pub equation_bare: bool,
}

impl Default for Ref {
    fn default() -> Self {
        Self {
            key: String::new(),
            ref_kind: "generic".into(),
            bookmark: None,
            style: "plain".into(),
            equation_bare: false,
        }
    }
}

impl Ref {
    pub const TYPE: &'static str = "Ref";

    /// Whether this resolved equation reference uses ordinary \ref rendering.
    pub fn is_bare_equation(&self) -> bool {
        self.equation_bare
    }

    /// Mark an equation target as originating from ordinary \ref.
    pub fn set_bare_equation(&mut self) {
        self.equation_bare = true;
    }
}

impl ToJson for Ref {
    fn to_json(&self) -> Value {
        Value::Object(vec![
            ("@type".into(), Value::Str(Self::TYPE.into())),
            ("key".into(), self.key.to_json()),
            ("ref_kind".into(), self.ref_kind.to_json()),
            ("bookmark".into(), self.bookmark.to_json()),
            ("style".into(), self.style.to_json()),
        ])
    }
}

impl FromJson for Ref {
    fn from_json(v: &Value) -> Result<Self, JsonError> {
        let obj = v
            .as_object()
            .ok_or_else(|| JsonError::new("expected an object for Ref"))?;
        let mut out = Self::default();
        if let Some(x) = lookup(obj, "key") {
            out.key = String::from_json(x).map_err(|e| JsonError::new(format!("Ref.key: {e}")))?;
        }
        if let Some(x) = lookup(obj, "ref_kind") {
            out.ref_kind =
                String::from_json(x).map_err(|e| JsonError::new(format!("Ref.ref_kind: {e}")))?;
        }
        if let Some(x) = lookup(obj, "bookmark") {
            out.bookmark = Option::<String>::from_json(x)
                .map_err(|e| JsonError::new(format!("Ref.bookmark: {e}")))?;
        }
        if let Some(x) = lookup(obj, "style") {
            out.style =
                String::from_json(x).map_err(|e| JsonError::new(format!("Ref.style: {e}")))?;
        }
        Ok(out)
    }
}

node! {
    /// A citation. `mode` is `paren`, `text`, `bare`, `text-bare`, `foot`,
    /// `author`, `year` or `num`;
    /// `rendered` is the formatted in-text marker filled by the citation pass.
    Cite {
        keys: Vec<String> = "keys" => Vec::new(),
        mode: String = "mode" => "paren".into(),
        prefix: Option<String> = "prefix" => None,
        suffix: Option<String> = "suffix" => None,
        rendered: Option<String> = "rendered" => None,
    }
}

node! {
    /// A hyperlink: an external `url`, or an internal `anchor` (the raw label
    /// until the cross-reference pass replaces it with the sanitized bookmark).
    Link {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        url: String = "url" => String::new(),
        anchor: Option<String> = "anchor" => None,
    }
}

node! {
    /// An explicit line break (`\\`).
    LineBreak {}
}

node! {
    /// A footnote; the back-end lifts its content into `footnotes.xml`.
    Footnote {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        /// block content (lists, quotes, tables, several paragraphs); when
        /// set, the note is these blocks and `inlines` is empty
        blocks: Vec<Block> = "blocks" => Vec::new(),
    }
}

node! {
    /// An endnote; the back-end lifts its content into `endnotes.xml`.
    Endnote {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
    }
}

node! {
    /// An `\index{term}` marker -> a hidden Word `XE` index-entry field.
    IndexEntry {
        term: String = "term" => String::new(),
    }
}

node! {
    /// Coloured inline content: `fg` text colour and/or `bg` shading, each a
    /// 6-hex `RRGGBB` string (`None` = inherit).
    Colored {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        fg: Option<String> = "fg" => None,
        bg: Option<String> = "bg" => None,
    }
}

node! {
    /// A font-size span (`\large` … `\tiny`); `half_points` is Word's `w:sz`.
    FontSize {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        half_points: i64 = "half_points" => 24,
    }
}

node! {
    /// Graceful-degradation escape hatch for inline constructs we can't model.
    RawInline {
        latex: String = "latex" => String::new(),
        reason: String = "reason" => "unsupported".into(),
        /// Unproven readable output; never a replacement for the source or
        /// a claim that this construct was converted without degradation.
        display_fallback: Option<String> = "display_fallback" => None; omit_none = true,
    }
}

node! {
    /// A Word review comment recovered from `comments.xml` at its anchor.
    Comment {
        text: String = "text" => String::new(),
        author: String = "author" => String::new(),
    }
}

node! {
    /// A raster/vector image, used both inline and as a figure's graphic.
    /// Absolute sizes are EMU; `rel_*` are fractions of the text column/height.
    Image {
        path: String = "path" => String::new(),
        width: Option<f64> = "width" => None,
        height: Option<f64> = "height" => None,
        rel_width: Option<f64> = "rel_width" => None,
        rel_height: Option<f64> = "rel_height" => None,
        keep_aspect: bool = "keep_aspect" => false,
        original_format: String = "original_format" => String::new(),
        scale: Option<f64> = "scale" => None,
        /// rotation in degrees (counter-clockwise)
        angle: Option<f64> = "angle" => None,
        /// `[left, bottom, right, top]` in EMU (`trim=`)
        trim: Option<Vec<f64>> = "trim" => None,
        clip: bool = "clip" => false,
        alt: String = "alt" => String::new(),
    }
}

/// Inline-level content (`Inline` in `ir.py`).
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(Text),
    Emphasis(Emphasis),
    Math(Math),
    Ref(Ref),
    Cite(Cite),
    Link(Link),
    LineBreak(LineBreak),
    Footnote(Footnote),
    Endnote(Endnote),
    Colored(Colored),
    FontSize(FontSize),
    Image(Image),
    RawInline(RawInline),
    Comment(Comment),
    IndexEntry(IndexEntry),
}

impl Inline {
    /// Shorthand for `Inline::Text(Text { value })`.
    pub fn text(value: impl Into<String>) -> Inline {
        Inline::Text(Text {
            value: value.into(),
        })
    }

    /// The node's `@type` discriminator.
    pub fn type_name(&self) -> &'static str {
        match self {
            Inline::Text(_) => Text::TYPE,
            Inline::Emphasis(_) => Emphasis::TYPE,
            Inline::Math(_) => Math::TYPE,
            Inline::Ref(_) => Ref::TYPE,
            Inline::Cite(_) => Cite::TYPE,
            Inline::Link(_) => Link::TYPE,
            Inline::LineBreak(_) => LineBreak::TYPE,
            Inline::Footnote(_) => Footnote::TYPE,
            Inline::Endnote(_) => Endnote::TYPE,
            Inline::Colored(_) => Colored::TYPE,
            Inline::FontSize(_) => FontSize::TYPE,
            Inline::Image(_) => Image::TYPE,
            Inline::RawInline(_) => RawInline::TYPE,
            Inline::Comment(_) => Comment::TYPE,
            Inline::IndexEntry(_) => IndexEntry::TYPE,
        }
    }

    /// The child inline list for container nodes (Python's
    /// `hasattr(node, "inlines")`).
    pub fn inlines(&self) -> Option<&Vec<Inline>> {
        match self {
            Inline::Emphasis(n) => Some(&n.inlines),
            Inline::Link(n) => Some(&n.inlines),
            Inline::Footnote(n) => Some(&n.inlines),
            Inline::Endnote(n) => Some(&n.inlines),
            Inline::Colored(n) => Some(&n.inlines),
            Inline::FontSize(n) => Some(&n.inlines),
            _ => None,
        }
    }

    /// Mutable access to the child inline list for container nodes.
    pub fn inlines_mut(&mut self) -> Option<&mut Vec<Inline>> {
        match self {
            Inline::Emphasis(n) => Some(&mut n.inlines),
            Inline::Link(n) => Some(&mut n.inlines),
            Inline::Footnote(n) => Some(&mut n.inlines),
            Inline::Endnote(n) => Some(&mut n.inlines),
            Inline::Colored(n) => Some(&mut n.inlines),
            Inline::FontSize(n) => Some(&mut n.inlines),
            _ => None,
        }
    }
}

impl ToJson for Inline {
    fn to_json(&self) -> Value {
        match self {
            Inline::Text(n) => n.to_json(),
            Inline::Emphasis(n) => n.to_json(),
            Inline::Math(n) => n.to_json(),
            Inline::Ref(n) => n.to_json(),
            Inline::Cite(n) => n.to_json(),
            Inline::Link(n) => n.to_json(),
            Inline::LineBreak(n) => n.to_json(),
            Inline::Footnote(n) => n.to_json(),
            Inline::Endnote(n) => n.to_json(),
            Inline::Colored(n) => n.to_json(),
            Inline::FontSize(n) => n.to_json(),
            Inline::Image(n) => n.to_json(),
            Inline::RawInline(n) => n.to_json(),
            Inline::Comment(n) => n.to_json(),
            Inline::IndexEntry(n) => n.to_json(),
        }
    }
}

impl FromJson for Inline {
    fn from_json(v: &Value) -> Result<Self, JsonError> {
        let ty = v
            .get("@type")
            .and_then(Value::as_str)
            .ok_or_else(|| JsonError::new("inline node without @type"))?;
        Ok(match ty {
            "Text" => Inline::Text(FromJson::from_json(v)?),
            "Emphasis" => Inline::Emphasis(FromJson::from_json(v)?),
            "Math" => Inline::Math(FromJson::from_json(v)?),
            "Ref" => Inline::Ref(FromJson::from_json(v)?),
            "Cite" => Inline::Cite(FromJson::from_json(v)?),
            "Link" => Inline::Link(FromJson::from_json(v)?),
            "LineBreak" => Inline::LineBreak(FromJson::from_json(v)?),
            "Footnote" => Inline::Footnote(FromJson::from_json(v)?),
            "Endnote" => Inline::Endnote(FromJson::from_json(v)?),
            "Colored" => Inline::Colored(FromJson::from_json(v)?),
            "FontSize" => Inline::FontSize(FromJson::from_json(v)?),
            "Image" => Inline::Image(FromJson::from_json(v)?),
            "RawInline" => Inline::RawInline(FromJson::from_json(v)?),
            "Comment" => Inline::Comment(FromJson::from_json(v)?),
            "IndexEntry" => Inline::IndexEntry(FromJson::from_json(v)?),
            other => return Err(JsonError::new(format!("unknown inline type {other:?}"))),
        })
    }
}

// --------------------------------------------------------------------------- //
// Block nodes
// --------------------------------------------------------------------------- //

node! {
    /// Proven direct source owner and its native displayed heading spacing.
    SourceHeadingLayout {
        owner_id: String = "owner_id" => String::new(),
        instance: i64 = "instance" => 1,
        before_twips: Option<i64> = "before_twips" => None; omit_none = true,
        after_twips: Option<i64> = "after_twips" => None; omit_none = true,
    }
}

node! {
    /// A heading. `level` 0 = title, 1 = top section/chapter, 2 = subsection, …
    Heading {
        level: i64 = "level" => 0,
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        label: Option<String> = "label" => None,
        /// false for starred (`\section*`) and run-in headings
        numbered: bool = "numbered" => true,
        /// after `\appendix` -> letter (A, B, …) numbering
        appendix: bool = "appendix" => false,
        /// `\part` -> "Part I" upper-roman, independent of the section counter
        part: bool = "part" => false,
        /// A directly parsed source command, currently only `chapter`.
        /// Unset for synthetic headings and legacy manifests.
        source_command: Option<String> = "source_command" => None; omit_none = true,
        /// A proven source chapter page start; no odd/even-page claim.
        page_break_before: bool = "page_break_before" => false; omit_false = true,
        /// A bounded built-in book/report chapter-heading profile. When set,
        /// the backend emits the source chapter label as native editable text.
        chapter_profile: Option<String> = "chapter_profile" => None; omit_none = true,
        /// Literal built-in chapter label (for example, `Chapter 1` or `Appendix A`).
        chapter_label: Option<String> = "chapter_label" => None; omit_none = true,
        /// Built-in class point-size option used to resolve `\huge`/`\Huge`.
        chapter_class_size: Option<i64> = "chapter_class_size" => None; omit_none = true,
        source_layout: Option<SourceHeadingLayout> = "source_layout" => None; omit_none = true,
    }
}

node! {
    /// A source page request or a synthesized float-page boundary.
    PageBreak {
        kind: String = "kind" => "newpage".into(),
    }
}

node! {
    /// A persistent body-level `\onecolumn` / argument-free `\twocolumn`.
    /// Both commands finish the current page before changing subsequent text.
    ColumnChange {
        columns: i64 = "columns" => 1,
    }
}

node! {
    /// A body paragraph; `align` is `center`/`left`/`right` from the
    /// `center`/`flushleft`/`flushright` environments.
    Paragraph {
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        align: Option<String> = "align" => None,
        /// Explicit paragraph-start request: `\indent` / `\noindent`.
        /// `None` leaves the source document's default indentation in force.
        /// Omit the unset extension to preserve legacy IR and manifest bytes.
        indent: Option<bool> = "indent" => None; omit_none = true,
    }
}

node! {
    /// An independently positioned abstract with source-owned title and
    /// pagination. Unlike legacy title metadata, its body stays in reading order.
    AbstractSection {
        source_environment: String = "source_environment" => "abstract".into(),
        title: Option<Vec<Inline>> = "title" => None,
        blocks: Vec<Block> = "blocks" => Vec::new(),
        page_break_before: bool = "page_break_before" => false,
    }
}

node! {
    /// A class-generated page whose prose was expanded from an audited source
    /// definition. Content stays editable; the profile owns only layout and
    /// navigation semantics, never a cached copy of the source command.
    ClassPage {
        source_command: String = "source_command" => String::new(),
        profile: String = "profile" => String::new(),
        title: Vec<Inline> = "title" => Vec::new(),
        blocks: Vec<Block> = "blocks" => Vec::new(),
        page_break_before: bool = "page_break_before" => false,
        page_break_after: bool = "page_break_after" => false,
    }
}

impl ClassPage {
    /// Supported source/profile pairs. A familiar command name alone is not
    /// enough evidence to apply a class-specific page definition.
    pub fn has_supported_profile(&self) -> bool {
        matches!(
            (self.source_command.as_str(), self.profile.as_str()),
            ("copyrightpage", "thuthesis-graduate-copyright-v1")
                | ("statement", "thuthesis-graduate-statement-v1")
                | ("committee", "thuthesis-graduate-committee-v1")
                | ("comments", "thuthesis-graduate-comments-zh-v1")
                | ("resolution", "thuthesis-graduate-resolution-zh-v1")
                | (
                    "acknowledgements",
                    "thuthesis-graduate-acknowledgements-zh-v1"
                )
                | ("maketitle", "thuthesis-graduate-cover-zh-academic-v1")
                | ("maketitle", "thuthesis-graduate-cover-en-academic-v1")
        )
    }

    pub fn is_committee(&self) -> bool {
        self.source_command == "committee" && self.profile == "thuthesis-graduate-committee-v1"
    }

    pub fn is_backmatter(&self) -> bool {
        matches!(
            (self.source_command.as_str(), self.profile.as_str()),
            ("comments", "thuthesis-graduate-comments-zh-v1")
                | ("resolution", "thuthesis-graduate-resolution-zh-v1")
                | (
                    "acknowledgements",
                    "thuthesis-graduate-acknowledgements-zh-v1"
                )
        )
    }

    /// Fixed ownership slots keep deleted optional fields from changing the
    /// meaning or presentation of the fields that follow them.
    pub fn cover_roles(&self) -> Option<&'static [&'static str]> {
        if self.source_command != "maketitle" {
            return None;
        }
        match self.profile.as_str() {
            "thuthesis-graduate-cover-zh-academic-v1" => Some(&[
                "degree",
                "department",
                "discipline",
                "author",
                "supervisor",
                "associate-supervisor",
                "co-supervisor",
                "date",
            ]),
            "thuthesis-graduate-cover-en-academic-v1" => Some(&[
                "submitted",
                "university",
                "fulfillment",
                "degree-intro",
                "degree",
                "in",
                "discipline",
                "by",
                "author",
                "supervisor",
                "associate-supervisor",
                "co-supervisor",
                "date",
            ]),
            _ => None,
        }
    }

    /// Native editable approximation of the audited cover typography:
    /// half-point size, exact line twips, before/after twips, default weight.
    /// Source geometry, stretchable vertical glue and font families require
    /// separate layout support and remain explicitly diagnosed by the parser.
    pub fn cover_layout(&self, role: &str) -> Option<(i64, i64, i64, i64, bool)> {
        let roles = self.cover_roles()?;
        if role != "title" && !roles.contains(&role) {
            return None;
        }
        Some(
            if self.profile == "thuthesis-graduate-cover-zh-academic-v1" {
                match role {
                    "title" => (52, 936, 1400, 480, false),
                    "degree" => (32, 440, 0, 0, false),
                    "department" => (32, 624, 1200, 0, false),
                    "date" => (32, 416, 840, 0, false),
                    _ => (32, 624, 0, 0, false),
                }
            } else {
                match role {
                    "title" => (40, 624, 1200, 1600, true),
                    "university" | "degree" => (32, 552, 0, 0, true),
                    "in" => (32, 552, 60, 0, false),
                    "discipline" => (32, 552, 70, 0, true),
                    "by" => (32, 552, 1000, 0, false),
                    "author" => (32, 552, 136, 0, true),
                    "supervisor" => (30, 630, 102, 0, false),
                    "associate-supervisor" | "co-supervisor" => (30, 630, 0, 0, false),
                    "date" => (32, 416, 440, 0, true),
                    _ => (32, 552, 0, 0, false),
                }
            },
        )
    }

    /// Committee bodies are authored content, not the fixed signature rows of
    /// legal pages. Limit support to structures whose native edits we can read.
    pub fn has_supported_blocks(&self) -> bool {
        if let Some(roles) = self.cover_roles() {
            return self.blocks.len() == roles.len()
                && self.blocks.iter().all(|block| matches!(block, Block::Paragraph(paragraph) if paragraph.indent.is_none()));
        }
        self.blocks.iter().all(|block| match block {
            Block::Paragraph(_) | Block::PageBreak(_) => true,
            Block::Heading(heading) if self.is_committee() => {
                heading.level == 2
                    && !heading.numbered
                    && !heading.part
                    && !heading.appendix
                    && heading.source_command.is_none()
                    && !heading.page_break_before
            }
            Block::Table(table) if self.is_committee() => {
                table.caption.is_none()
                    && table.label.is_none()
                    && !table.layout
                    && !table.spanning
                    && table.rows.iter().all(|row| {
                        row.cells.iter().all(|cell| {
                            cell.blocks
                                .iter()
                                .all(|block| matches!(block, Block::Paragraph(_)))
                        })
                    })
            }
            _ => false,
        })
    }

    /// Source signature groups are the trailing explicitly sized paragraphs.
    /// Their text is deliberately not used as a role discriminator.
    pub fn signature_start(&self) -> usize {
        if self.is_committee() || self.is_backmatter() || self.cover_roles().is_some() {
            return self.blocks.len();
        }
        let size = if self.source_command == "copyrightpage" {
            24
        } else {
            26
        };
        self.blocks
            .iter()
            .rposition(|block| {
                !matches!(
                    block, Block::Paragraph(paragraph) if !paragraph.inlines.is_empty()
                        && paragraph.inlines.iter().all(|inline| matches!(
                            inline, Inline::FontSize(font) if font.half_points == size
                        ))
                )
            })
            .map_or(0, |index| index + 1)
    }
}

node! {
    /// A scoped layout request. Initially only body-level `widetext` with one
    /// column is supported; the blocks retain their ordinary document meaning.
    LayoutRegion {
        blocks: Vec<Block> = "blocks" => Vec::new(),
        source_environment: String = "source_environment" => String::new(),
        columns: i64 = "columns" => 1,
    }
}

node! {
    /// An amsmath subequations scope: one parent number and lettered children.
    EquationGroup {
        label: Option<String> = "label" => None,
        blocks: Vec<Block> = "blocks" => Vec::new(),
    }
}

node! {
    /// Display math; `env` is the originating environment name.
    MathBlock {
        latex: String = "latex" => String::new(),
        numbered: bool = "numbered" => false,
        label: Option<String> = "label" => None,
        env: String = "env" => "displaymath".into(),
        /// Per rendered line, that line's `\label` (or `None`), aligned with the
        /// numbered lines of a multi-line `align`/`eqnarray`. Empty for a
        /// single equation (`label` carries it).
        line_labels: Vec<Option<String>> = "line_labels" => Vec::new(),
    }
}

node! {
    /// One list item.
    ListItem {
        blocks: Vec<Block> = "blocks" => Vec::new(),
        /// the `\item[term]` of a description list
        term: Option<Vec<Inline>> = "term" => None,
        /// `\item\label{…}` -> referenceable list number
        label: Option<String> = "label" => None,
    }
}

node! {
    /// An `itemize`/`enumerate`/`description` list.
    ItemList {
        ordered: bool = "ordered" => false,
        items: Vec<ListItem> = "items" => Vec::new(),
        description: bool = "description" => false,
        /// first number of an ordered list (enumitem `start=`, `\setcounter{enumi}`)
        start: i64 = "start" => 1,
    }
}

node! {
    /// A table cell. `align` is `left`/`center`/`right`.
    TableCell {
        blocks: Vec<Block> = "blocks" => Vec::new(),
        colspan: i64 = "colspan" => 1,
        rowspan: i64 = "rowspan" => 1,
        align: String = "align" => "left".into(),
        /// Proven source/native cell position: top/center/bottom.
        /// Absent on ordinary legacy cells; not inferred from horizontal align.
        vertical_align: Option<String> = "vertical_align" => None; omit_none = true,
        /// `\cellcolor`/`\rowcolor` background as `RRGGBB`
        shade: Option<String> = "shade" => None,
        /// partial `\cmidrule`/`\cline` under this cell
        border_bottom: bool = "border_bottom" => false,
    }
}

node! {
    /// A table row.
    TableRow {
        cells: Vec<TableCell> = "cells" => Vec::new(),
        is_header: bool = "is_header" => false,
        rule_above: bool = "rule_above" => false,
        rule_below: bool = "rule_below" => false,
    }
}

node! {
    /// A table (`tabular` & friends, optionally inside a `table` float).
    Table {
        rows: Vec<TableRow> = "rows" => Vec::new(),
        /// per-column alignment: `left`/`center`/`right`
        colspec: Vec<String> = "colspec" => Vec::new(),
        booktabs: bool = "booktabs" => false,
        caption: Option<Vec<Inline>> = "caption" => None,
        label: Option<String> = "label" => None,
        /// per-column width in EMU (`p{}` columns), `None` = auto
        colwidths: Vec<Option<f64>> = "colwidths" => Vec::new(),
        /// false for `\caption*` (unnumbered caption)
        caption_numbered: bool = "caption_numbered" => true,
        /// `table*` -> span the full page width in a multi-column body
        spanning: bool = "spanning" => false,
        /// A retained root-float placement request. The initial-page writer
        /// currently schedules only a narrowly proven `table[t]` case.
        float_placement: Option<String> = "float_placement" => None; omit_none = true,
        /// Explicit horizontal placement of the native table inside its
        /// containing column, independent of each cell's text alignment.
        align: Option<String> = "align" => None; omit_none = true,
        /// a borderless, full-width layout grid (side-by-side minipages), not
        /// a data table: no rules, equal-width columns across the text column
        layout: bool = "layout" => false,
    }
}

node! {
    /// A sub-figure of a figure (`subfigure`/`\subfloat`).
    SubFigure {
        image: Option<Image> = "image" => None,
        caption: Option<Vec<Inline>> = "caption" => None,
        label: Option<String> = "label" => None,
    }
}

node! {
    /// A figure float.
    Figure {
        image: Option<Image> = "image" => None,
        caption: Option<Vec<Inline>> = "caption" => None,
        label: Option<String> = "label" => None,
        source: String = "source" => String::new(),
        /// Generation-bound source location for native drawing reconciliation.
        /// Ordinary IR and legacy manifests omit this implementation field.
        roundtrip_owner: Option<String> = "roundtrip_owner" => None; omit_none = true,
        subfigures: Vec<SubFigure> = "subfigures" => Vec::new(),
        /// false for `\caption*` (unnumbered caption)
        caption_numbered: bool = "caption_numbered" => true,
        /// `figure*` -> span the full page width in a multi-column body
        spanning: bool = "spanning" => false,
        /// non-graphic body content (boxes, text, tabulars, …) for a figure with
        /// no `\includegraphics` and no drawing environment; rendered above the
        /// caption
        blocks: Vec<Block> = "blocks" => Vec::new(),
    }
}

node! {
    /// Verbatim code.
    CodeBlock {
        text: String = "text" => String::new(),
        lang: Option<String> = "lang" => None,
        /// Source uses unshaded, compact verbatim rather than a listing panel.
        plain_verbatim: Option<bool> = "plain_verbatim" => None; omit_none = true,
        /// a listing's caption (lstlisting `caption=`, a listing float) and label
        caption: Option<Vec<Inline>> = "caption" => None,
        label: Option<String> = "label" => None,
        caption_numbered: bool = "caption_numbered" => true,
    }
}

node! {
    /// One line of pseudocode: an indentation depth + inline content.
    AlgLine {
        indent: i64 = "indent" => 0,
        inlines: Vec<Inline> = "inlines" => Vec::new(),
        /// whether the line gets a line number
        number: bool = "number" => true,
    }
}

node! {
    /// An `algorithm`/`algorithmic` block.
    Algorithm {
        lines: Vec<AlgLine> = "lines" => Vec::new(),
        caption: Option<Vec<Inline>> = "caption" => None,
        label: Option<String> = "label" => None,
        numbered: bool = "numbered" => true,
    }
}

node! {
    /// A set-off quote, or a coloured callout box when shaded/titled.
    Quote {
        blocks: Vec<Block> = "blocks" => Vec::new(),
        /// background fill (6-hex) for a callout box, or `None` for a plain quote
        shade: Option<String> = "shade" => None,
        /// border colour (6-hex) for a callout box
        border: Option<String> = "border" => None,
        /// a callout's title bar (tcolorbox `title=`)
        title: Option<Vec<Inline>> = "title" => None,
        title_shade: Option<String> = "title_shade" => None,
    }
}

node! {
    /// A theorem-like environment. `kind` is the display name ("Theorem",
    /// "Proof", …); `counter` the `SEQ` counter name (`None` = unnumbered).
    Theorem {
        kind: String = "kind" => String::new(),
        blocks: Vec<Block> = "blocks" => Vec::new(),
        title: Option<Vec<Inline>> = "title" => None,
        label: Option<String> = "label" => None,
        counter: Option<String> = "counter" => None,
        /// the counter resets within this division
        /// (`\newtheorem{thm}{Theorem}[section]`) -> numbered "section.n"
        within: Option<String> = "within" => None,
    }
}

node! {
    /// `\tableofcontents`/`\listoffigures`/`\listoftables` -> a Word TOC
    /// field; `kind` is `contents`, `figures` or `tables`.
    TableOfContents {
        kind: String = "kind" => "contents".into(),
        /// None preserves legacy class behavior; Some owns a native page boundary.
        page_break_before: Option<bool> = "page_break_before" => None; omit_none = true,
    }
}

node! {
    /// `\printindex` -> a Word `INDEX` field built from the `XE` entries.
    Index {}
}

node! {
    /// One bibliography entry as CSL-JSON (`type` is the CSL item type).
    CSLItem {
        id: String = "id" => String::new(),
        item_type: String = "type" => String::new(),
        csl_fields: Dict<Value> = "csl_fields" => Dict::new(),
        /// Source-authored presentation of a formatted entry, when its text
        /// agrees exactly with the authoritative CSL note.
        formatted_inlines: Option<Vec<Inline>> = "formatted_inlines" => None; omit_none = true,
    }
}

node! {
    /// The reference list; `style` is `numeric` or `author-year`.
    Bibliography {
        entries: Vec<CSLItem> = "entries" => Vec::new(),
        style: String = "style" => "numeric".into(),
        /// Character size active at the source bibliography command.
        font_size_half_points: Option<i64> = "font_size_half_points" => None; omit_none = true,
    }
}

node! {
    /// Graceful-degradation escape hatch for block constructs we can't model.
    RawPassthrough {
        latex: String = "latex" => String::new(),
        reason: String = "reason" => "unsupported".into(),
    }
}

/// Block-level content (`Block` in `ir.py`).
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(Heading),
    Paragraph(Paragraph),
    PageBreak(PageBreak),
    ColumnChange(ColumnChange),
    AbstractSection(AbstractSection),
    ClassPage(ClassPage),
    LayoutRegion(LayoutRegion),
    EquationGroup(EquationGroup),
    MathBlock(MathBlock),
    ItemList(ItemList),
    Table(Table),
    Figure(Figure),
    CodeBlock(CodeBlock),
    Quote(Quote),
    Theorem(Theorem),
    Algorithm(Algorithm),
    Bibliography(Bibliography),
    TableOfContents(TableOfContents),
    Index(Index),
    RawPassthrough(RawPassthrough),
}

impl Block {
    /// The node's `@type` discriminator.
    pub fn type_name(&self) -> &'static str {
        match self {
            Block::Heading(_) => Heading::TYPE,
            Block::Paragraph(_) => Paragraph::TYPE,
            Block::PageBreak(_) => PageBreak::TYPE,
            Block::ColumnChange(_) => ColumnChange::TYPE,
            Block::AbstractSection(_) => AbstractSection::TYPE,
            Block::ClassPage(_) => ClassPage::TYPE,
            Block::LayoutRegion(_) => LayoutRegion::TYPE,
            Block::EquationGroup(_) => EquationGroup::TYPE,
            Block::MathBlock(_) => MathBlock::TYPE,
            Block::ItemList(_) => ItemList::TYPE,
            Block::Table(_) => Table::TYPE,
            Block::Figure(_) => Figure::TYPE,
            Block::CodeBlock(_) => CodeBlock::TYPE,
            Block::Quote(_) => Quote::TYPE,
            Block::Theorem(_) => Theorem::TYPE,
            Block::Algorithm(_) => Algorithm::TYPE,
            Block::Bibliography(_) => Bibliography::TYPE,
            Block::TableOfContents(_) => TableOfContents::TYPE,
            Block::Index(_) => Index::TYPE,
            Block::RawPassthrough(_) => RawPassthrough::TYPE,
        }
    }

    /// The block's `label` attribute, for the kinds that carry one (Python's
    /// `getattr(block, "label", None)`).
    pub fn label(&self) -> Option<&str> {
        match self {
            Block::Heading(b) => b.label.as_deref(),
            Block::MathBlock(b) => b.label.as_deref(),
            Block::EquationGroup(b) => b.label.as_deref(),
            Block::Table(b) => b.label.as_deref(),
            Block::Figure(b) => b.label.as_deref(),
            Block::Theorem(b) => b.label.as_deref(),
            Block::Algorithm(b) => b.label.as_deref(),
            Block::CodeBlock(b) => b.label.as_deref(),
            _ => None,
        }
    }
}

impl ToJson for Block {
    fn to_json(&self) -> Value {
        match self {
            Block::Heading(n) => n.to_json(),
            Block::Paragraph(n) => n.to_json(),
            Block::PageBreak(n) => n.to_json(),
            Block::ColumnChange(n) => n.to_json(),
            Block::AbstractSection(n) => n.to_json(),
            Block::ClassPage(n) => n.to_json(),
            Block::LayoutRegion(n) => n.to_json(),
            Block::EquationGroup(n) => n.to_json(),
            Block::MathBlock(n) => n.to_json(),
            Block::ItemList(n) => n.to_json(),
            Block::Table(n) => n.to_json(),
            Block::Figure(n) => n.to_json(),
            Block::CodeBlock(n) => n.to_json(),
            Block::Quote(n) => n.to_json(),
            Block::Theorem(n) => n.to_json(),
            Block::Algorithm(n) => n.to_json(),
            Block::Bibliography(n) => n.to_json(),
            Block::TableOfContents(n) => n.to_json(),
            Block::Index(n) => n.to_json(),
            Block::RawPassthrough(n) => n.to_json(),
        }
    }
}

impl FromJson for Block {
    fn from_json(v: &Value) -> Result<Self, JsonError> {
        let ty = v
            .get("@type")
            .and_then(Value::as_str)
            .ok_or_else(|| JsonError::new("block node without @type"))?;
        Ok(match ty {
            "Heading" => Block::Heading(FromJson::from_json(v)?),
            "Paragraph" => Block::Paragraph(FromJson::from_json(v)?),
            "PageBreak" => Block::PageBreak(FromJson::from_json(v)?),
            "ColumnChange" => Block::ColumnChange(FromJson::from_json(v)?),
            "AbstractSection" => Block::AbstractSection(FromJson::from_json(v)?),
            "ClassPage" => Block::ClassPage(FromJson::from_json(v)?),
            "LayoutRegion" => Block::LayoutRegion(FromJson::from_json(v)?),
            "EquationGroup" => Block::EquationGroup(FromJson::from_json(v)?),
            "MathBlock" => Block::MathBlock(FromJson::from_json(v)?),
            "ItemList" => Block::ItemList(FromJson::from_json(v)?),
            "Table" => Block::Table(FromJson::from_json(v)?),
            "Figure" => Block::Figure(FromJson::from_json(v)?),
            "CodeBlock" => Block::CodeBlock(FromJson::from_json(v)?),
            "Quote" => Block::Quote(FromJson::from_json(v)?),
            "Theorem" => Block::Theorem(FromJson::from_json(v)?),
            "Algorithm" => Block::Algorithm(FromJson::from_json(v)?),
            "Bibliography" => Block::Bibliography(FromJson::from_json(v)?),
            "TableOfContents" => Block::TableOfContents(FromJson::from_json(v)?),
            "Index" => Block::Index(FromJson::from_json(v)?),
            "RawPassthrough" => Block::RawPassthrough(FromJson::from_json(v)?),
            other => return Err(JsonError::new(format!("unknown block type {other:?}"))),
        })
    }
}

// --------------------------------------------------------------------------- //
// Document + metadata
// --------------------------------------------------------------------------- //

node! {
    /// Title-block and preamble metadata.
    DocumentMeta {
        title: Option<Vec<Inline>> = "title" => None,
        authors: Vec<Vec<Inline>> = "authors" => Vec::new(),
        /// When set, each author entry is one editable title grid cell.
        author_grid_columns: Option<i64> = "author_grid_columns" => None; omit_none = true,
        date: Option<Vec<Inline>> = "date" => None,
        abstract_: Option<Vec<Block>> = "abstract" => None,
        keywords: Option<Vec<Inline>> = "keywords" => None,
        affiliations: Vec<Vec<Inline>> = "affiliations" => Vec::new(),
        /// a subtitle (KOMA `\subtitle`, beamer, a CV's job title)
        subtitle: Option<Vec<Inline>> = "subtitle" => None,
        /// further title-page lines: dedications, corresponding-author notes,
        /// KOMA `\subject`/`\publishers`, contact details
        front_notes: Vec<Vec<Inline>> = "front_notes" => Vec::new(),
        /// BCP-47 document language (from babel/polyglossia)
        language: Option<String> = "language" => None,
        /// `\markboth`/`\markright`/`\title[short]` running head
        running_head: Option<String> = "running_head" => None,
        /// body column count (`\documentclass[twocolumn]`/`\twocolumn`)
        columns: i64 = "columns" => 1,
        /// `\setmainfont` -> Latin ascii/hAnsi default
        main_font: Option<String> = "main_font" => None,
        /// `\setCJKmainfont` -> East-Asian default (`eastAsia`)
        cjk_main_font: Option<String> = "cjk_main_font" => None,
        /// `\setCJKsansfont` -> East-Asian font for headings
        cjk_sans_font: Option<String> = "cjk_sans_font" => None,
        /// `\setCJKmonofont` -> East-Asian font for code
        cjk_mono_font: Option<String> = "cjk_mono_font" => None,
    }
}

node! {
    /// A resolved `\label`: its bookmark, counter series and display name.
    LabelInfo {
        kind: String = "kind" => String::new(),
        counter_name: String = "counter_name" => String::new(),
        bookmark: String = "bookmark" => String::new(),
        number: Option<String> = "number" => None,
        /// the target's title/caption text (for `\nameref`)
        name: Option<String> = "name" => None,
        /// a sub-figure's letter ("a"): `\subref` prints "(a)", `\ref` "1a"
        sub: Option<String> = "sub" => None,
    }
}

node! {
    /// A whole document.
    Document {
        blocks: Vec<Block> = "blocks" => Vec::new(),
        meta: DocumentMeta = "meta" => DocumentMeta::default(),
        labels: Dict<LabelInfo> = "labels" => Dict::new(),
        /// book/report class with `\chapter` (top level is the chapter)
        book: bool = "book" => false,
        /// extra `\label`s on an already-labelled target -> the label it kept
        /// (`\label{sec:a}\label{sec:b}` makes `sec:b` an alias of `sec:a`)
        label_aliases: Dict<String> = "label_aliases" => Dict::new(),
    }
}

impl Document {
    /// `Document.to_dict()`.
    pub fn to_dict(&self) -> Value {
        self.to_json()
    }

    /// `Document.from_dict(data)`.
    pub fn from_dict(v: &Value) -> Result<Document, JsonError> {
        Document::from_json(v)
    }
}
