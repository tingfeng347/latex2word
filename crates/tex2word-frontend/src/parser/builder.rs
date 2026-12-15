//! The LaTeX node -> IR builder (port of `_Builder` in `frontend/parser.py`).
//!
//! Python mutates some IR nodes after they were appended: a later `\label`
//! sets the label of the current target (`_labelable`), and `\footnotetext`
//! fills the content of an earlier `\footnotemark`. Rust values can't be
//! aliased that way, so those nodes carry a placeholder (a *slot*) that
//! [`Builder::resolve_slots`] replaces once parsing is done -- before anything
//! downstream reads the document, as in Python.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tex2word_ir::pystr;
use tex2word_ir::{
    AbstractSection, AlgLine, Algorithm, Bibliography, Block, CSLItem, Cite, CodeBlock, Colored,
    Comment, ConversionReport, Dict, DocumentMeta, Emphasis, Endnote, EquationGroup, Figure,
    FontSize, Footnote, Heading, Image, Index, IndexEntry, Inline, ItemList, LayoutRegion,
    LineBreak, Link, ListItem, Math, MathBlock, Paragraph, Quote, RawInline, RawPassthrough, Ref,
    SubFigure, Table, TableCell, TableOfContents, TableRow, Theorem, Value,
};
use tex2word_latexwalker::{ContextDb, LatexWalker, Node, NodeKind, ParsingState, Stop};

use super::frontmatter::is_front_matter;
use super::helpers::*;
use crate::colors::ColorTable;
use crate::siunitx;

static BUILDER_IDS: AtomicUsize = AtomicUsize::new(0);
const LABEL_SLOT: &str = "\u{0}t2w-label:";
const FOOT_SLOT: &str = "\u{0}t2w-foot:";

fn uppercase_first_inline(inlines: &mut [Inline]) -> bool {
    for inline in inlines {
        let changed = match inline {
            Inline::Text(text) => {
                if let Some((pos, first)) =
                    text.value.char_indices().find(|(_, c)| c.is_alphabetic())
                {
                    let end = pos + first.len_utf8();
                    text.value
                        .replace_range(pos..end, &first.to_uppercase().collect::<String>());
                    true
                } else {
                    false
                }
            }
            Inline::Emphasis(value) => uppercase_first_inline(&mut value.inlines),
            Inline::FontSize(value) => uppercase_first_inline(&mut value.inlines),
            Inline::Colored(value) => uppercase_first_inline(&mut value.inlines),
            Inline::Link(value) => uppercase_first_inline(&mut value.inlines),
            _ => false,
        };
        if changed {
            return true;
        }
    }
    false
}

/// A block-level declaration scope (`\color{c}` / `{\bfseries}` unbraced).
#[derive(Clone)]
enum Mark {
    Color(Option<String>),
    Emph(&'static str),
    FontSize(i64),
    NormalFont,
    MediumSeries,
    UprightShape,
    RomanFamily,
}

fn typewriter_scope(initial: bool, marks: &[(usize, Mark)]) -> bool {
    marks.iter().fold(initial, |current, (_, mark)| match mark {
        Mark::Emph("typewriter") => true,
        Mark::NormalFont | Mark::RomanFamily => false,
        _ => current,
    })
}

fn italic_scope(initial: bool, marks: &[(usize, Mark)]) -> bool {
    marks.iter().fold(initial, |current, (_, mark)| match mark {
        Mark::Emph("italic") => true,
        Mark::Emph("upright" | "smallcaps") | Mark::NormalFont | Mark::UprightShape => false,
        _ => current,
    })
}

fn resolved_emphasis(kind: &'static str, italic: bool) -> &'static str {
    match (kind, italic) {
        ("emph", true) => "upright",
        ("emph", false) => "italic",
        _ => kind,
    }
}

fn font_size_scope(marks: &[(usize, Mark)]) -> Option<i64> {
    marks.iter().rev().find_map(|(_, mark)| match mark {
        Mark::FontSize(size) => Some(*size),
        _ => None,
    })
}

// A reset inside a short bare group must be evaluated against the enclosing
// declarations, rather than wrapped inside them after inline conversion.
fn has_scoped_font_reset(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match &node.kind {
        NodeKind::Macro { macroname, .. } => matches!(
            macroname.as_str(),
            "normalcolor"
                | "normalfont"
                | "mdseries"
                | "upshape"
                | "rmfamily"
                | "sffamily"
                | "rm"
                | "sf"
                | "bf"
                | "it"
                | "sl"
                | "sc"
                | "tt"
        ),
        NodeKind::Group { nodelist, .. } => has_scoped_font_reset(nodelist),
        _ => false,
    })
}

/// One `\includegraphics` panel of a figure: image, caption, label, numbered.
struct Panel {
    image: Option<Image>,
    caption: Option<Vec<Inline>>,
    label: Option<String>,
    numbered: bool,
}

pub(crate) struct Builder {
    pub(crate) heading_owners: HashSet<String>,
    pending_heading_owner: Option<String>,
    pub report: ConversionReport,
    pub meta: DocumentMeta,
    pub bib_files: Vec<String>,
    pub bib_style: String,
    /// an explicit \bibliographystyle was seen
    pub bibstyle_set: bool,
    pub thebib_items: Dict<CSLItem>,
    pub(crate) bib_scopes: Vec<super::bibliography::Scope>,
    pub(crate) active_bib_scope: Option<usize>,
    pub(crate) appendix_bibunits: bool,
    pub(crate) appendix_bib_prefix: bool,
    appendix_bib_count: usize,
    explicit_bib_count: usize,
    pub colors: ColorTable,
    /// glossaries/acronyms: label -> (short, long)
    pub acronyms: Dict<(String, String)>,
    /// plain glossary terms (\newglossaryentry): label -> name
    pub glossary: super::glossary::Glossary,
    /// units: \unit[quantity]{unit}; siunitx uses options in those brackets.
    pub units_quantity_syntax: bool,
    pub(super) siunitx_ranges: super::siunitx_ranges::RangeState,
    /// No explicit font/encoding/catcode override invalidates the default
    /// texttt font-slot proof. This is deliberately not a Unicode encoding.
    pub(crate) char_default_fonts: bool,
    char_typewriter: bool,
    /// Effective shape while parsing nested commands and block containers.
    char_italic: bool,
    acr_seen: HashSet<String>,
    /// \nocite{key} / \nocite{*}
    pub nocite_keys: Vec<String>,
    /// book/report class: \chapter is the top level
    pub book_mode: bool,
    /// amsart `\subjclass[X]` labels declared via `\@namedef{subjclassname@X}`
    pub subjclass_names: HashMap<String, String>,
    /// seen \appendix -> later sections use letters
    pub in_appendix: bool,
    /// \footnotemark slots awaiting their \footnotetext{...} content
    pending_footmarks: VecDeque<usize>,
    /// theorem-like environment name -> display title
    pub theorem_envs: HashMap<String, String>,
    /// \newtheorem*-defined names
    pub unnumbered_theorems: HashSet<String>,
    /// env name -> counter display title (shared counters resolve here)
    pub theorem_counters: HashMap<String, String>,
    /// user \newtcolorbox / \newmdenv callout environments -> Quote blocks
    pub box_envs: HashSet<String>,
    pub tcb_envs: Dict<TcbEnv>,
    pub tcb_styles: HashMap<String, String>,
    pub drawing_sources: HashMap<String, String>,
    pub conditional_sources: HashMap<String, String>,
    pub input_listings: HashMap<String, CodeBlock>,
    /// the walker context (for parsing option fragments such as a title)
    pub ctx: Option<Arc<ContextDb>>,
    /// True while parsing a graphic-less figure body (its \caption is the
    /// figure's, already collected -> suppress it there).
    in_figure_body: bool,
    /// env name -> (backgroundcolor, linecolor) names for coloured callouts
    pub box_styles: HashMap<String, (Option<String>, Option<String>)>,
    /// the current `\label` target (a label slot)
    labelable: Option<usize>,
    id: usize,
    labels: Vec<Option<String>>,
    /// extra \label -> the label its target already carries
    pub label_aliases: Dict<String>,
    footmarks: Vec<Option<Vec<Inline>>>,
    /// Pure title marks may have no note text (shared affiliations).
    footmark_fallbacks: Vec<Option<String>>,
    author_context: bool,
    title_mark_counter: usize,
    pub(crate) title_style: super::title_style::SourceTitleStyle,
    /// the document class (`article`, `letter`, `moderncv`, …)
    pub doc_class: String,
    pub(super) acm_sigconf: Option<super::frontmatter::AcmSigconf>,
    pub(super) acm_teasers: Vec<Block>,
    pub(crate) article_twocolumn_abstract: bool,
    pub(crate) article_columns: i64,
    pub(crate) thuthesis_abstract_semantics: bool,
    pub(crate) thuthesis_abstract_warning: Option<String>,
    pub(crate) thuthesis_pages: Option<super::thuthesis::pages::Pages>,
    pub(crate) thuthesis_pages_warning: Option<String>,
    pub(super) thuthesis_cover: Option<super::thuthesis::cover::CoverData>,
    pub(super) thuthesis_cover_warning: Option<String>,
    pub(super) thuthesis_committee_calls: HashMap<String, super::thuthesis::committee::Call>,
    pub(super) thuthesis_backmatter_calls: HashMap<String, super::thuthesis::backmatter::Call>,
    in_thuthesis_committee: bool,
    pub(crate) chapter_page_break_before: bool,
    pub(crate) chapter_pagination_warning: Option<String>,
    pub(crate) chapter_heading_style: Option<super::chapter_pagination::ChapterStyle>,
    chapter_count: usize,
    pub(crate) contents_page_break_before: Option<bool>,
    pub(crate) contents_pagination_warning: Option<String>,
    pub(crate) list_page_break_before: Option<bool>,
    pub(crate) list_pagination_warning: Option<String>,
    /// (label, caption, numbered) of an lstlisting, for the next code block
    pending_listing: Option<(Option<String>, Option<Vec<Inline>>, bool)>,
    /// past \maketitle: a \thanks is a plain footnote
    title_done: bool,
    /// env -> division its counter resets in
    pub theorem_within: HashMap<String, String>,
    /// front matter: elsarticle \fnref labels -> marks
    pub(crate) fn_marks: Dict<String>,
    /// front matter: ICML affiliation keys, in author order
    pub(crate) icml_keys: Vec<String>,
    pub(crate) cas_frontmatter: super::frontmatter::CasFrontMatter,
    pub(crate) letter_from: Option<Vec<Inline>>,
    pub(crate) letter_signature: Option<Vec<Inline>>,
    /// Recursive `blocks()` depth; only floats in the document body root flow
    /// can opt into the bounded top-table scheduler.
    block_nesting: usize,
}

impl Builder {
    pub fn new(report: ConversionReport) -> Self {
        Builder {
            heading_owners: HashSet::new(),
            pending_heading_owner: None,
            report,
            meta: DocumentMeta::default(),
            bib_files: Vec::new(),
            bib_style: "plain".into(),
            bibstyle_set: false,
            thebib_items: Dict::new(),
            bib_scopes: Vec::new(),
            active_bib_scope: None,
            appendix_bibunits: false,
            appendix_bib_prefix: false,
            appendix_bib_count: 0,
            explicit_bib_count: 0,
            colors: ColorTable::new(),
            acronyms: Dict::new(),
            glossary: super::glossary::Glossary::default(),
            units_quantity_syntax: false,
            siunitx_ranges: super::siunitx_ranges::RangeState::default(),
            char_default_fonts: false,
            char_typewriter: false,
            char_italic: false,
            acr_seen: HashSet::new(),
            nocite_keys: Vec::new(),
            book_mode: false,
            in_appendix: false,
            pending_footmarks: VecDeque::new(),
            theorem_envs: THEOREM_ENVS
                .iter()
                .map(|&(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            unnumbered_theorems: HashSet::new(),
            theorem_counters: HashMap::new(),
            box_envs: HashSet::new(),
            tcb_envs: Dict::new(),
            tcb_styles: HashMap::new(),
            drawing_sources: HashMap::new(),
            conditional_sources: HashMap::new(),
            input_listings: HashMap::new(),
            ctx: None,
            in_figure_body: false,
            box_styles: HashMap::new(),
            labelable: None,
            id: BUILDER_IDS.fetch_add(1, Ordering::Relaxed),
            labels: Vec::new(),
            label_aliases: Dict::new(),
            subjclass_names: HashMap::new(),
            footmarks: Vec::new(),
            footmark_fallbacks: Vec::new(),
            author_context: false,
            title_mark_counter: 0,
            title_style: super::title_style::SourceTitleStyle::default(),
            doc_class: "article".into(),
            acm_sigconf: None,
            acm_teasers: Vec::new(),
            article_twocolumn_abstract: false,
            article_columns: 1,
            thuthesis_abstract_semantics: false,
            thuthesis_abstract_warning: None,
            thuthesis_pages: None,
            thuthesis_pages_warning: None,
            thuthesis_cover: None,
            thuthesis_cover_warning: None,
            thuthesis_committee_calls: HashMap::new(),
            thuthesis_backmatter_calls: HashMap::new(),
            in_thuthesis_committee: false,
            chapter_page_break_before: false,
            chapter_pagination_warning: None,
            chapter_heading_style: None,
            chapter_count: 0,
            contents_page_break_before: None,
            contents_pagination_warning: None,
            list_page_break_before: None,
            list_pagination_warning: None,
            pending_listing: None,
            title_done: false,
            theorem_within: HashMap::new(),
            fn_marks: Dict::new(),
            icml_keys: Vec::new(),
            cas_frontmatter: super::frontmatter::CasFrontMatter::default(),
            letter_from: None,
            letter_signature: None,
            block_nesting: 0,
        }
    }

    fn begin_bib_scope(&mut self, id: String, prefix: Option<String>) {
        self.active_bib_scope = Some(self.bib_scopes.len());
        self.bib_scopes.push(super::bibliography::Scope {
            id,
            label_prefix: prefix,
            style: String::new(),
            ..Default::default()
        });
    }

    fn bib_key(&self, key: &str) -> String {
        self.active_bib_scope.map_or_else(
            || key.to_string(),
            |index| tex2word_bib::render::scoped_key(&self.bib_scopes[index].id, key),
        )
    }

    fn add_bib_file(&mut self, name: &str) {
        if let Some(index) = self.active_bib_scope {
            self.bib_scopes[index].files.push(name.to_string());
        } else {
            self.bib_files.push(name.to_string());
        }
    }

    fn bibliography_placeholder(&self, font_size_half_points: Option<i64>) -> Block {
        match self.active_bib_scope {
            Some(index) => Block::Bibliography(Bibliography {
                entries: Vec::new(),
                style: tex2word_bib::render::scope_marker(&self.bib_scopes[index].id),
                font_size_half_points,
            }),
            None => {
                let Block::Bibliography(mut bibliography) = numeric_bibliography() else {
                    unreachable!()
                };
                bibliography.font_size_half_points = font_size_half_points;
                Block::Bibliography(bibliography)
            }
        }
    }

    // -- slots ------------------------------------------------------------ //

    /// Make a new label target (Python's `self._labelable = node`); returns
    /// the placeholder to store in the node's `label` field.
    fn label_target(&mut self, initial: Option<String>) -> Option<String> {
        let n = self.labels.len();
        self.labels.push(initial);
        self.labelable = Some(n);
        Some(format!("{LABEL_SLOT}{}:{n}", self.id))
    }

    /// Attach `\label{label}` to the current target (`_set_label`).
    ///
    /// A target keeps its first label; any further one (`\label{a}\label{b}`,
    /// or a stray `\label` after `\end{figure}`) becomes an alias, so `\ref`
    /// to either resolves to the same number, as in LaTeX.
    pub(crate) fn set_label(&mut self, label: &str) {
        let Some(n) = self.labelable else {
            return;
        };
        if label.is_empty() {
            return;
        }
        match self.labels[n].clone() {
            None => self.labels[n] = Some(label.to_string()),
            Some(cur) if cur != label => {
                self.label_aliases.set_default(label, cur);
            }
            Some(_) => {}
        }
    }

    /// A footnote; lists, quotes, tables or paragraph breaks inside it make it
    /// a block note (inline parsing would drop the environments) (`_note`).
    pub(crate) fn note(&mut self, nodes: &[Node]) -> Footnote {
        if !has_block_content(nodes) {
            return Footnote {
                inlines: self.inlines(nodes),
                blocks: Vec::new(),
            };
        }
        let saved = self.labelable;
        let blocks = self.range_scoped_blocks(nodes);
        self.labelable = saved;
        Footnote {
            inlines: Vec::new(),
            blocks,
        }
    }

    /// amsart `\subjclass[scheme]{codes}` -> "<label>: codes" (`_subjclass`).
    ///
    /// The label comes from `\@namedef{subjclassname@scheme}{...}` when the
    /// document declares one, else amsart's default for a year scheme.
    pub(crate) fn subjclass(&mut self, node: &Node) -> Paragraph {
        let mut scheme = String::new();
        for a in argnlist(node).iter().flatten() {
            if is_bracket_group(a) {
                scheme = pystr::strip(&chars_of(a.nodelist().unwrap_or(&[]))).to_string();
            }
        }
        let label = match self.subjclass_names.get(&scheme) {
            Some(l) => l.clone(),
            None if scheme == "JEL" => "JEL classification".to_string(),
            None if !scheme.is_empty() && scheme.chars().all(pystr::is_digit) => {
                format!("{scheme} Mathematics Subject Classification")
            }
            None => "Mathematics Subject Classification".to_string(),
        };
        let groups = brace_groups(node);
        let codes = match groups.last() {
            Some(g) => self.inlines(g),
            None => Vec::new(),
        };
        let mut inlines = vec![Inline::Emphasis(Emphasis {
            inlines: vec![Inline::text(format!("{label}: "))],
            kind: "bold".into(),
        })];
        inlines.extend(codes);
        Paragraph {
            inlines,
            ..Default::default()
        }
    }

    fn slot_index(&self, s: &str, prefix: &str) -> Option<usize> {
        let rest = s.strip_prefix(prefix)?;
        let (id, n) = rest.split_once(':')?;
        (id.parse::<usize>().ok()? == self.id).then(|| n.parse().ok())?
    }

    fn footmark_slot(&self, f: &Footnote) -> Option<usize> {
        match f.inlines.as_slice() {
            [Inline::RawInline(r)] => self.slot_index(&r.latex, FOOT_SLOT),
            _ => None,
        }
    }

    /// The content a `\footnotemark` slot holds so far.
    fn footmark_content(&self, first: &Inline) -> Option<Vec<Inline>> {
        let Inline::RawInline(r) = first else {
            return None;
        };
        let n = self.slot_index(&r.latex, FOOT_SLOT)?;
        Some(self.footmarks[n].clone().unwrap_or_default())
    }

    fn resolve_label(&self, label: &mut Option<String>) {
        if let Some(n) = label
            .as_deref()
            .and_then(|l| self.slot_index(l, LABEL_SLOT))
        {
            *label = self.labels[n].clone();
        }
    }

    /// Replace this builder's slots in a document's blocks and metadata.
    pub fn resolve_slots(&self, blocks: &mut [Block], meta: &mut DocumentMeta) {
        self.resolve_blocks(blocks);
        let opt = |b: &Self, x: &mut Option<Vec<Inline>>| {
            if let Some(v) = x {
                b.resolve_inlines(v);
            }
        };
        opt(self, &mut meta.title);
        opt(self, &mut meta.date);
        opt(self, &mut meta.keywords);
        opt(self, &mut meta.subtitle);
        for a in meta
            .authors
            .iter_mut()
            .chain(meta.affiliations.iter_mut())
            .chain(meta.front_notes.iter_mut())
        {
            self.resolve_inlines(a);
        }
        if let Some(a) = &mut meta.abstract_ {
            self.resolve_blocks(a);
        }
    }

    pub fn resolve_inlines(&self, inlines: &mut [Inline]) {
        for node in inlines.iter_mut() {
            if let Inline::Footnote(f) = node {
                if let Some(n) = self.footmark_slot(f) {
                    match (&self.footmarks[n], &self.footmark_fallbacks[n]) {
                        (None, Some(marker)) => {
                            *node = Inline::Emphasis(Emphasis {
                                inlines: vec![Inline::text(marker)],
                                kind: "superscript".into(),
                            });
                        }
                        (content, _) => f.inlines = content.clone().unwrap_or_default(),
                    }
                }
            }
            if let Inline::Footnote(f) = node {
                self.resolve_blocks(&mut f.blocks);
            }
            if let Some(children) = node.inlines_mut() {
                self.resolve_inlines(children);
            }
        }
    }

    fn resolve_opt_inlines(&self, x: &mut Option<Vec<Inline>>) {
        if let Some(v) = x {
            self.resolve_inlines(v);
        }
    }

    pub fn resolve_blocks(&self, blocks: &mut [Block]) {
        for b in blocks.iter_mut() {
            match b {
                Block::Heading(h) => {
                    self.resolve_label(&mut h.label);
                    self.resolve_inlines(&mut h.inlines);
                }
                Block::Paragraph(p) => self.resolve_inlines(&mut p.inlines),
                Block::LayoutRegion(region) => self.resolve_blocks(&mut region.blocks),
                Block::AbstractSection(section) => {
                    self.resolve_opt_inlines(&mut section.title);
                    self.resolve_blocks(&mut section.blocks);
                }
                Block::ClassPage(page) => {
                    self.resolve_inlines(&mut page.title);
                    self.resolve_blocks(&mut page.blocks);
                }
                Block::EquationGroup(group) => {
                    self.resolve_label(&mut group.label);
                    self.resolve_blocks(&mut group.blocks);
                }
                Block::MathBlock(m) => self.resolve_label(&mut m.label),
                Block::ItemList(l) => {
                    for item in l.items.iter_mut() {
                        self.resolve_label(&mut item.label);
                        self.resolve_opt_inlines(&mut item.term);
                        self.resolve_blocks(&mut item.blocks);
                    }
                }
                Block::Table(t) => {
                    self.resolve_label(&mut t.label);
                    self.resolve_opt_inlines(&mut t.caption);
                    for row in t.rows.iter_mut() {
                        for cell in row.cells.iter_mut() {
                            self.resolve_blocks(&mut cell.blocks);
                        }
                    }
                }
                Block::Figure(f) => {
                    self.resolve_label(&mut f.label);
                    self.resolve_opt_inlines(&mut f.caption);
                    for s in f.subfigures.iter_mut() {
                        self.resolve_label(&mut s.label);
                        self.resolve_opt_inlines(&mut s.caption);
                    }
                    self.resolve_blocks(&mut f.blocks);
                }
                Block::Quote(q) => {
                    self.resolve_opt_inlines(&mut q.title);
                    self.resolve_blocks(&mut q.blocks);
                }
                Block::Theorem(t) => {
                    self.resolve_label(&mut t.label);
                    self.resolve_opt_inlines(&mut t.title);
                    self.resolve_blocks(&mut t.blocks);
                }
                Block::CodeBlock(c) => {
                    self.resolve_label(&mut c.label);
                    self.resolve_opt_inlines(&mut c.caption);
                }
                Block::Algorithm(a) => {
                    self.resolve_label(&mut a.label);
                    self.resolve_opt_inlines(&mut a.caption);
                    for line in a.lines.iter_mut() {
                        self.resolve_inlines(&mut line.inlines);
                    }
                }
                _ => {}
            }
        }
    }

    // -- inline ----------------------------------------------------------- //

    pub fn inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let range_scope = self.siunitx_ranges.clone();
        let out = self.scoped_inlines(nodes);
        self.siunitx_ranges = range_scope;
        clean_inlines(out, false)
    }

    pub(crate) fn author_inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let previous = self.author_context;
        self.author_context = true;
        let inlines = clean_inlines(self.inlines(nodes), true);
        self.author_context = previous;
        inlines
    }

    /// Build inlines, honouring `\color` (and font-size/emphasis
    /// declarations) as a scope switch over the following siblings.
    fn scoped_inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        self.scoped_inlines_with_paragraph_start(nodes, None)
    }

    /// Bare groups share paragraph-start state with their enclosing body,
    /// while macro arguments parsed through `inlines` have their own scope.
    fn scoped_inlines_with_paragraph_start(
        &mut self,
        nodes: &[Node],
        mut paragraph_start: Option<&mut ParagraphStart>,
    ) -> Vec<Inline> {
        let mut out = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            if let Some(name) = node.macroname() {
                if matches!(name, "indent" | "noindent") {
                    if let Some(start) = paragraph_start.as_deref_mut() {
                        start.command(name);
                    }
                    continue;
                }
                if name == "color" || name == "normalcolor" {
                    let rest = self.scoped_inlines_with_paragraph_start(
                        &nodes[i + 1..],
                        paragraph_start.as_deref_mut(),
                    );
                    let fg = if name == "color" {
                        self.color_of(node)
                    } else {
                        None
                    };
                    match fg.filter(|f| !f.is_empty()) {
                        Some(fg) => out.push(Inline::Colored(Colored {
                            inlines: rest,
                            fg: Some(fg),
                            bg: None,
                        })),
                        // unresolved colour or \normalcolor reset -- untinted
                        None => out.extend(rest),
                    }
                    return out;
                }
                if let Some(hp) = font_size_hp(name) {
                    let rest = self.scoped_inlines_with_paragraph_start(
                        &nodes[i + 1..],
                        paragraph_start.as_deref_mut(),
                    );
                    if hp == 20 {
                        out.extend(rest); // \normalsize -- no span needed
                    } else {
                        out.push(Inline::FontSize(FontSize {
                            inlines: rest,
                            half_points: hp,
                        }));
                    }
                    return out;
                }
                if let Some(kind) = emphasis_decl(name) {
                    let kind = resolved_emphasis(kind, self.char_italic);
                    // The legacy declarations use normalfont before their
                    // shape/series switch; unlike bfseries/itshape they can
                    // leave an enclosing typewriter family.
                    let previous = self.char_typewriter;
                    let previous_italic = self.char_italic;
                    self.char_italic = italic_scope(self.char_italic, &[(0, Mark::Emph(kind))]);
                    if matches!(name, "bf" | "it" | "sl" | "sc") {
                        self.char_typewriter = false;
                    }
                    let rest = self.scoped_inlines_with_paragraph_start(
                        &nodes[i + 1..],
                        paragraph_start.as_deref_mut(),
                    ); // {\bfseries ...}
                    self.char_typewriter = previous;
                    self.char_italic = previous_italic;
                    out.push(Inline::Emphasis(Emphasis {
                        inlines: rest,
                        kind: kind.into(),
                    }));
                    return out;
                }
                if matches!(
                    name,
                    "rmfamily" | "sffamily" | "normalfont" | "rm" | "sf" | "upshape"
                ) {
                    let previous = self.char_typewriter;
                    let previous_italic = self.char_italic;
                    let upright = matches!(name, "normalfont" | "rm" | "sf" | "upshape");
                    if name != "upshape" {
                        self.char_typewriter = false;
                    }
                    if upright {
                        self.char_italic = false;
                    }
                    let rest = self.scoped_inlines_with_paragraph_start(
                        &nodes[i + 1..],
                        paragraph_start.as_deref_mut(),
                    );
                    self.char_typewriter = previous;
                    self.char_italic = previous_italic;
                    if upright && previous_italic {
                        out.push(Inline::Emphasis(Emphasis {
                            inlines: rest,
                            kind: "upright".into(),
                        }));
                    } else {
                        out.extend(rest);
                    }
                    return out;
                }
            }
            if let NodeKind::Group { nodelist, .. } = &node.kind {
                let range_scope = self.siunitx_ranges.clone();
                out.extend(
                    self.scoped_inlines_with_paragraph_start(
                        nodelist,
                        paragraph_start.as_deref_mut(),
                    ),
                );
                self.siunitx_ranges = range_scope;
            } else {
                self.inline_node(node, &mut out);
            }
            if let Some(start) = paragraph_start.as_deref_mut() {
                start.observe(&out);
            }
        }
        out
    }

    /// Resolve the colour of a `\color`/`\textcolor`-style macro argument.
    fn color_of(&self, node: &Node) -> Option<String> {
        let mut model: Option<String> = None;
        let mut color: Option<String> = None;
        for a in argnlist(node).iter().flatten() {
            if is_bracket_group(a) {
                model = Some(chars_of(a.nodelist().unwrap_or(&[])));
            } else if color.is_none() {
                color = Some(match a.nodelist() {
                    Some(list) if a.is_group() => chars_of(list),
                    _ => chars_of(std::slice::from_ref(a)),
                });
            }
        }
        let color = color.filter(|c| !c.is_empty())?;
        self.colors
            .resolve(&color, model.as_deref().filter(|m| !m.is_empty()))
    }

    fn inline_node(&mut self, node: &Node, out: &mut Vec<Inline>) {
        match &node.kind {
            NodeKind::Chars { chars } => {
                let text = text_chars(chars, self.char_typewriter);
                if !text.is_empty() {
                    out.push(Inline::text(text));
                }
            }
            NodeKind::Comment { .. } => {}
            NodeKind::Math { displaytype, .. } => {
                let (verbatim, opaque) =
                    self.restore_math_conditional_sources(node.latex_verbatim());
                let latex = strip_math_delims(&verbatim, "math");
                let latex = if opaque {
                    latex
                } else {
                    self.glossary.math(&latex, &mut self.report)
                };
                let marker = if !opaque && displaytype == "inline" {
                    script_marker(&latex)
                } else {
                    None
                };
                if let Some((kind, text)) = marker {
                    // $^{*1}$ / $^\dagger$ / 1$^{st}$: a base-less script is a
                    // text marker, not math
                    if kind == "plain" {
                        out.push(Inline::text(text));
                    } else {
                        out.push(Inline::Emphasis(Emphasis {
                            inlines: vec![Inline::text(text)],
                            kind: kind.into(),
                        }));
                    }
                    return;
                }
                out.push(Inline::Math(Math { latex }));
            }
            NodeKind::Group { nodelist, .. } => {
                let range_scope = self.siunitx_ranges.clone();
                let inner = self.scoped_inlines(nodelist); // contain \color scope
                self.siunitx_ranges = range_scope;
                out.extend(inner);
            }
            NodeKind::Specials { specials_chars, .. } => inline_special(specials_chars, out),
            NodeKind::Macro { .. } => self.inline_macro(node, out),
            NodeKind::Environment { .. } => self.inline_env(node, out),
        }
    }

    /// An environment inside a macro argument (a caption, a heading, \fbox,
    /// \textbf, ...). Word cannot put a table inside a run, so a tabular keeps
    /// its text: rows on separate lines, cells separated by spaces. Any other
    /// environment contributes its content.
    fn inline_env(&mut self, node: &Node, out: &mut Vec<Inline>) {
        let range_scope = self.siunitx_ranges.clone();
        self.siunitx_ranges.enter_environment(node);
        self.inline_env_in_scope(node, out);
        self.siunitx_ranges = range_scope;
    }

    fn inline_env_in_scope(&mut self, node: &Node, out: &mut Vec<Inline>) {
        let name = node.environmentname().unwrap_or("");
        let base = name.trim_end_matches('*');
        if name == "widetext" {
            self.report.warn(
                "layout-region",
                "widetext layout degraded in inline context: section changes are supported only at document body level; inline content is retained",
            );
        }
        if is_tabular_env(base) {
            let Block::Table(table) = self.tabular(node) else {
                return;
            };
            for (ri, row) in table.rows.iter().enumerate() {
                if ri > 0 {
                    out.push(Inline::LineBreak(LineBreak {}));
                }
                for (ci, cell) in row.cells.iter().enumerate() {
                    if ci > 0 {
                        out.push(Inline::text("  "));
                    }
                    for b in &cell.blocks {
                        if let Block::Paragraph(p) = b {
                            out.extend(p.inlines.iter().cloned());
                        }
                    }
                }
            }
            return;
        }
        if OPAQUE_ENVS.contains(&base) || is_dropped_env(base) {
            return;
        }
        if name == "em" {
            let previous = self.char_italic;
            self.char_italic = !previous;
            let inner = self.scoped_inlines(node.nodelist().unwrap_or(&[]));
            self.char_italic = previous;
            out.push(Inline::Emphasis(Emphasis {
                inlines: inner,
                kind: resolved_emphasis("emph", previous).into(),
            }));
            return;
        }
        let inner = self.scoped_inlines(node.nodelist().unwrap_or(&[]));
        out.extend(inner);
    }

    fn inline_macro(&mut self, node: &Node, out: &mut Vec<Inline>) {
        let name = node.macroname().unwrap_or("");
        self.siunitx_ranges.class_command(node);
        if self.siunitx_ranges.observe(node) {
            return;
        }
        if name == crate::conditionals::CONDITIONAL_SOURCE_MACRO {
            let (latex, reason) = self.conditional_raw(node);
            out.push(Inline::RawInline(RawInline {
                latex,
                reason,
                ..Default::default()
            }));
            return;
        }
        if self.doc_class == "thuthesis" && name == super::thuthesis::committee::SOURCE_MACRO {
            let (latex, reason) = self.committee_raw(node);
            self.report.warn("committee", reason.clone());
            out.push(Inline::RawInline(RawInline {
                latex,
                reason,
                ..Default::default()
            }));
            return;
        }
        if self.doc_class == "thuthesis" && name == super::thuthesis::backmatter::SOURCE_MACRO {
            if let Some((latex, reason)) = self.backmatter_raw(node) {
                self.report.warn("thuthesis-backmatter", reason.clone());
                out.push(Inline::RawInline(RawInline {
                    latex,
                    reason,
                    ..Default::default()
                }));
            }
            return;
        }
        if self.front_inline(node, out) {
            return;
        }
        if is_font_reset(name) {
            // \textrm/\textnormal/... -> upright passthrough
            let previous = self.char_typewriter;
            let previous_italic = self.char_italic;
            let upright = matches!(name, "textup" | "textnormal" | "text");
            if upright {
                self.char_italic = false;
            }
            if matches!(name, "textrm" | "textsf" | "textnormal" | "text") {
                self.char_typewriter = false;
            }
            let inner = self.inlines(&group_nodes(node));
            self.char_typewriter = previous;
            self.char_italic = previous_italic;
            if upright && previous_italic {
                out.push(Inline::Emphasis(Emphasis {
                    inlines: inner,
                    kind: "upright".into(),
                }));
            } else {
                out.extend(inner);
            }
            return;
        }
        if let Some(kind) = emphasis_kind(name) {
            let kind = resolved_emphasis(kind, self.char_italic);
            let previous = self.char_typewriter;
            let previous_italic = self.char_italic;
            self.char_italic = italic_scope(self.char_italic, &[(0, Mark::Emph(kind))]);
            if name == "texttt" {
                self.char_typewriter = true;
            }
            let inner = self.inlines(&group_nodes(node));
            self.char_typewriter = previous;
            self.char_italic = previous_italic;
            out.push(Inline::Emphasis(Emphasis {
                inlines: inner,
                kind: kind.into(),
            }));
            return;
        }
        if name == "string" {
            if let Some(text) = node
                .nodeargd()
                .and_then(|args| args.verbatim_text.as_deref())
            {
                if self.doc_class == "thuthesis" && text == "\\maketitle" {
                    let reason = "cover token is an operand of a TeX primitive";
                    self.report.warn("thuthesis-cover", reason);
                    out.push(Inline::RawInline(RawInline {
                        latex: node.latex_verbatim().into(),
                        reason: reason.into(),
                        display_fallback: Some(text.into()),
                    }));
                } else {
                    out.push(Inline::text(text));
                }
                return;
            }
        }
        if name == "char" {
            // XeLaTeX TU and the standard OT1/T1 typewriter fonts agree on
            // slot 92. No other slot or font context is inferred here.
            if self.char_default_fonts
                && self.char_typewriter
                && node.nodeargd().and_then(|a| a.char_code) == Some(92)
            {
                out.push(Inline::text("\\"));
            } else {
                let reason = "char operand or current font slot is not proven; preserving source";
                self.report.warn("\\char", reason);
                out.push(Inline::RawInline(RawInline {
                    latex: node.latex_verbatim().to_string(),
                    reason: reason.into(),
                    // Readability only: the warning and exact source remain
                    // because the effective font slot is still unproven.
                    display_fallback: (self.char_typewriter
                        && node.nodeargd().and_then(|a| a.char_code) == Some(92))
                    .then(|| "\\".into()),
                }));
            }
            return;
        }
        if matches!(name, "textcolor" | "colorbox" | "fcolorbox") {
            self.inline_color(node, name, out);
            return;
        }
        if name == "\\" || name == "newline" {
            out.push(Inline::LineBreak(LineBreak {}));
            return;
        }
        if matches!(name, "linebreak" | "nolinebreak") {
            let priority = optional_group(node)
                .map(chars_of)
                .and_then(|value| value.trim().parse::<u8>().ok())
                .unwrap_or(4);
            if name == "linebreak" {
                if priority >= 4 {
                    out.push(Inline::LineBreak(LineBreak {}));
                } else {
                    // A discretionary TeX break is an opportunity, not a
                    // forced Word line break. A zero-width space retains it.
                    out.push(Inline::text("\u{200b}"));
                }
            } else if priority > 0 {
                // Keep an explicit no-break boundary without printing TeX's
                // command or its numeric priority in the document.
                out.push(Inline::text("\u{2060}"));
            }
            return;
        }
        if matches!(name, "MakeShortVerb" | "DeleteShortVerb") {
            // Preprocessing has already applied these declarations in source
            // order. They have no visible content of their own.
            return;
        }
        if matches!(name, "verb" | "Verb") {
            if let Some(text) = node.nodeargd().and_then(|a| a.verbatim_text.clone()) {
                out.push(typewriter(text));
                return;
            }
        }
        if name == "lstinline" || name == "mintinline" {
            // The brace form is literal code, including control sequences
            // and nested braces (\mintinline{lang}{code}: last group).
            let groups = brace_groups(node);
            if let Some(last) = groups.last() {
                let text: String = last.iter().map(Node::latex_verbatim).collect();
                out.push(typewriter(text));
            }
            return;
        }
        if name == "crefrange" || name == "Crefrange" {
            // \crefrange{a}{b} -> "secs. 1 to 3"
            let groups = brace_groups(node);
            let kind = ref_kind(name).unwrap();
            let style = ref_style(name);
            if groups.len() >= 2 {
                out.push(make_ref(pystr::strip(&chars_of(groups[0])), kind, style));
                out.push(Inline::text(" to "));
                out.push(make_ref(pystr::strip(&chars_of(groups[1])), kind, "plain"));
            } else if let Some(last) = groups.last() {
                out.push(make_ref(pystr::strip(&chars_of(last)), kind, style));
            }
            return;
        }
        if let Some(kind) = ref_kind(name) {
            let style = ref_style(name);
            let chars = chars_of(&group_nodes(node));
            let keys: Vec<&str> = chars
                .split(',')
                .map(pystr::strip)
                .filter(|k| !k.is_empty())
                .collect();
            for (idx, key) in keys.iter().enumerate() {
                if idx > 0 {
                    // cleveref joins multi-labels with ", " / " and "
                    out.push(Inline::text(if idx == keys.len() - 1 {
                        " and "
                    } else {
                        ", "
                    }));
                }
                // only the first reference carries the cleveref type prefix
                out.push(make_ref(key, kind, if idx == 0 { style } else { "plain" }));
            }
            if keys.is_empty() {
                out.push(make_ref("", kind, style));
            }
            return;
        }
        if let Some(mode) = cite_mode(name) {
            let key = chars_of(&group_nodes(node));
            let keys: Vec<String> = key
                .split(',')
                .map(pystr::strip)
                .filter(|k| !k.is_empty())
                .map(|key| self.bib_key(key))
                .collect();
            let (prefix, suffix) = self.cite_locators(node);
            out.push(Inline::Cite(Cite {
                keys,
                mode: mode.into(),
                prefix,
                suffix,
                rendered: None,
            }));
            return;
        }
        if name == "label" {
            self.set_label(&chars_of(&group_nodes(node)));
            return;
        }
        if self.in_figure_body && (name == "caption" || name == "captionof") {
            return; // the enclosing figure's caption, collected separately
        }
        if name == "href" || name == "url" {
            self.inline_link(node, out);
            return;
        }
        if name == "path" || name == "nolinkurl" {
            // url-style path, not a link: monospace
            let text: String = brace_groups(node)
                .last()
                .map(|g| g.iter().map(Node::latex_verbatim).collect())
                .unwrap_or_default();
            if !text.is_empty() {
                out.push(Inline::Emphasis(Emphasis {
                    inlines: vec![Inline::text(text)],
                    kind: "typewriter".into(),
                }));
            }
            return;
        }
        if name == "hyperref" {
            // \hyperref[label]{text} -> internal link to label
            let opt = optional_group(node);
            let groups = brace_groups(node);
            let text = match groups.last() {
                Some(g) => self.inlines(g),
                None => Vec::new(),
            };
            match opt {
                Some(opt) => {
                    let anchor = pystr::strip(&chars_of(opt)).to_string();
                    let inlines = if text.is_empty() {
                        vec![Inline::text(anchor.clone())]
                    } else {
                        text
                    };
                    out.push(Inline::Link(Link {
                        inlines,
                        url: String::new(),
                        anchor: Some(anchor),
                    }));
                }
                None => out.extend(text), // \hyperref{url}{cat}{name}{text}
            }
            return;
        }
        if matches!(
            name,
            "footnote" | "thanks" | "marginpar" | "sidenote" | "marginnote"
        ) {
            // \thanks (title/author note), \marginpar/\sidenote (margin asides)
            // all degrade to a Word footnote -- the closest aside Word offers.
            if matches!(name, "marginpar" | "sidenote" | "marginnote") {
                self.report.warn(
                    &format!("\\{name}"),
                    "margin note placement degraded to a page-bottom footnote; note text is preserved",
                );
            }
            let note = self.note(&group_nodes(node));
            out.push(Inline::Footnote(note));
            return;
        }
        if name == "footnotemark" {
            // split footnote: a mark here, its text supplied by \footnotetext
            let n = self.footmarks.len();
            self.footmarks.push(None);
            let fallback = if self.author_context {
                let explicit = optional_group(node)
                    .and_then(|nodes| chars_of(nodes).trim().parse::<usize>().ok());
                let number = explicit.unwrap_or_else(|| {
                    self.title_mark_counter += 1;
                    self.title_mark_counter
                });
                let symbols = ["", "∗", "†", "‡", "§", "¶", "‖", "∗∗", "††", "‡‡"];
                if self.title_style.footnote_symbols {
                    symbols.get(number).map(|s| s.to_string())
                } else {
                    Some(number.to_string())
                }
            } else {
                None
            };
            self.footmark_fallbacks.push(fallback);
            self.pending_footmarks.push_back(n);
            out.push(Inline::Footnote(Footnote {
                inlines: vec![Inline::RawInline(RawInline {
                    latex: format!("{FOOT_SLOT}{}:{n}", self.id),
                    reason: String::new(),
                    ..Default::default()
                })],
                ..Default::default()
            }));
            return;
        }
        if name == "footnotetext" {
            // fill the oldest pending \footnotemark; if none, emit inline
            let content = self.inlines(&group_nodes(node));
            match self.pending_footmarks.pop_front() {
                Some(n) => self.footmarks[n] = Some(content),
                None => out.push(Inline::Footnote(Footnote {
                    inlines: content,
                    ..Default::default()
                })),
            }
            return;
        }
        if matches!(
            name,
            "enquote" | "textquote" | "foreignquote" | "hyphenquote"
        ) {
            // csquotes inline quotes -> curly quotes around the quoted group
            let inner = self.inlines(&group_nodes(node));
            let (lq, rq) = if has_star(node) {
                ("‘", "’")
            } else {
                ("“", "”")
            };
            out.push(Inline::text(lq));
            out.extend(inner);
            out.push(Inline::text(rq));
            return;
        }
        if name == "endnote" {
            let inner = self.inlines(&group_nodes(node));
            out.push(Inline::Endnote(Endnote { inlines: inner }));
            return;
        }
        if name == "theendnotes" {
            return; // endnotes render natively at the doc end
        }
        if name == "index" {
            // -> a hidden Word XE index-entry field
            let term = pystr::strip(&chars_of(&group_nodes(node))).replace('"', "'");
            if !term.is_empty() {
                out.push(Inline::IndexEntry(IndexEntry { term }));
            }
            return;
        }
        if matches!(name, "todo" | "comment" | "note") {
            // review annotations -> Word comment
            let text = pystr::strip(&chars_of(&group_nodes(node))).to_string();
            if !text.is_empty() {
                out.push(Inline::Comment(Comment {
                    text,
                    author: String::new(),
                }));
            }
            return;
        }
        if name == "nicefrac" || name == "sfrac" {
            let groups = brace_groups(node);
            if groups.len() >= 2 {
                let numerator = chars_of(groups[0]);
                let denominator = chars_of(groups[1]);
                if numerator.chars().all(|c| c.is_ascii_digit())
                    && denominator.chars().all(|c| c.is_ascii_digit())
                    && out.last().is_some_and(|inline| matches!(
                        inline, Inline::Text(text) if text.value.chars().last().is_some_and(|c| c.is_ascii_digit())
                    ))
                {
                    // Keep 8 + 1/2 distinguishable from the fraction 81/2.
                    out.push(Inline::text(" "));
                }
                out.push(Inline::text(numerator));
                out.push(Inline::text("/"));
                out.push(Inline::text(denominator));
            }
            return;
        }
        if name == "si" || name == "unit" {
            // Preserve the actual quantity in units syntax without printing
            // siunitx's formatting options as document content.
            if name == "unit" && self.units_quantity_syntax {
                if let Some(value) = optional_group(node) {
                    out.extend(self.inlines(value));
                    out.push(Inline::text(" "));
                }
            }
            let units = group_nodes(node);
            let text = if name == "unit" && self.units_quantity_syntax {
                siunitx::free_text_units_to_text(&units)
            } else {
                siunitx::units_to_text(&units)
            };
            out.push(Inline::text(text));
            return;
        }
        if name == "SI" || name == "qty" {
            let groups = brace_groups(node);
            let num = groups
                .first()
                .map_or(String::new(), |g| siunitx::num_to_text(&chars_of(g)));
            let unit = groups
                .get(1)
                .map_or(String::new(), |g| siunitx::units_to_text(g));
            let text = format!("{num}{}{unit}", siunitx::THIN);
            out.push(Inline::text(pystr::strip(&text)));
            return;
        }
        if name == "num" {
            out.push(Inline::text(siunitx::num_to_text(&chars_of(&group_nodes(
                node,
            )))));
            return;
        }
        if name == "ang" {
            out.push(Inline::text(siunitx::ang_to_text(&chars_of(&group_nodes(
                node,
            )))));
            return;
        }
        if matches!(name, "numrange" | "SIrange" | "qtyrange") {
            match self.siunitx_ranges.render(node) {
                Ok(text) => out.push(Inline::text(text)),
                Err(reason) => {
                    self.report.warn("siunitx-range", reason.clone());
                    out.push(Inline::RawInline(RawInline {
                        latex: node.latex_verbatim().to_string(),
                        reason,
                        ..Default::default()
                    }));
                }
            }
            return;
        }
        if matches!(name, "numlist" | "SIlist" | "qtylist") {
            // a, b and c [unit]
            let groups = brace_groups(node);
            if let Some(first) = groups.first() {
                let items: Vec<String> = chars_of(first)
                    .split(';')
                    .filter(|x| !pystr::strip(x).is_empty())
                    .map(|x| siunitx::num_to_text(pystr::strip(x)))
                    .collect();
                let unit = groups
                    .get(1)
                    .map_or(String::new(), |g| siunitx::units_to_text(g));
                let tail = if unit.is_empty() {
                    String::new()
                } else {
                    format!("{}{unit}", siunitx::THIN)
                };
                out.push(Inline::text(format!("{}{tail}", join_and(&items))));
            }
            return;
        }
        if name == "includegraphics" {
            out.push(Inline::Image(make_image(node))); // an inline image (icon/logo)
            return;
        }
        if is_drop_macro(name) {
            return; // phantom/rule: reserve space, print nothing
        }
        if name == "IEEEPARstart" {
            // \IEEEPARstart{T}{he} -> "The" (IEEE drop cap)
            for g in brace_groups(node) {
                let inner = self.inlines(g);
                out.extend(inner);
            }
            return;
        }
        if name == "ensuremath" {
            out.push(Inline::Math(Math {
                latex: self
                    .glossary
                    .math(&latex_of(&group_nodes(node)), &mut self.report),
            }));
            return;
        }
        if name == "texorpdfstring" {
            // \texorpdfstring{TeX}{PDF} -> the TeX form
            if let Some(first) = brace_groups(node).first() {
                let inner = self.inlines(first);
                out.extend(inner);
            }
            return;
        }
        if is_transparent_box(name) || is_author_block(name) {
            if let Some(last) = brace_groups(node).last() {
                let inner = self.inlines(last);
                out.extend(inner);
            }
            return;
        }
        if matches!(name, "inst" | "IEEEauthorrefmark" | "tnote") {
            // markers -> superscript
            let inner = self.inlines(&group_nodes(node));
            out.push(Inline::Emphasis(Emphasis {
                inlines: inner,
                kind: "superscript".into(),
            }));
            return;
        }
        if matches!(
            name,
            "newacronym" | "newglossaryentry" | "newterm" | "acro" | "acrodef"
        ) {
            return; // definitions are collected separately
        }
        let lower = pystr::lower(name);
        if let Some(tname) = ac_to_gls(&lower) {
            // acronym package: \ac/\acs/\acl/\acf/...
            let label = pystr::strip(&chars_of(&group_nodes(node))).to_string();
            let tname = if starts_upper(name) {
                upper_first(tname)
            } else {
                tname.to_string()
            };
            let text = self.acronym_text(&tname, &label);
            out.push(Inline::text(text));
            return;
        }
        if is_gls_macro(&lower) {
            let label = pystr::strip(&chars_of(&group_nodes(node))).to_string();
            if self.glossary.contains(&label) {
                match self.glossary.reference(name, &label) {
                    Ok(latex) => {
                        let mut inlines = self.fragment_inlines(&latex);
                        if starts_upper(name) {
                            uppercase_first_inline(&mut inlines);
                        }
                        out.extend(inlines);
                    }
                    Err(reason) => {
                        self.report.warn(&format!("\\{name}"), reason.clone());
                        out.push(Inline::RawInline(RawInline {
                            latex: node.latex_verbatim().to_string(),
                            reason,
                            ..Default::default()
                        }));
                    }
                }
                return;
            }
            if !self.acronyms.contains_key(&label) {
                let reason = format!("undefined glossary or acronym entry {label}");
                self.report.warn(&format!("\\{name}"), reason.clone());
                out.push(Inline::RawInline(RawInline {
                    latex: node.latex_verbatim().to_string(),
                    reason,
                    ..Default::default()
                }));
                return;
            }
            let text = self.acronym_text(name, &label);
            out.push(Inline::text(text));
            return;
        }
        if name == "ding" {
            out.push(Inline::text(ding_char(&chars_of(&group_nodes(node)))));
            return;
        }
        if matches!(name, "shortstack" | "stackanchor" | "Shortstack") {
            // stacked lines -> the content with \\ kept as line breaks
            let inner = self.inlines(&group_nodes(node));
            out.extend(inner);
            return;
        }
        if name == "today" {
            out.push(Inline::text(today_text()));
            return;
        }
        if name == "xspace" {
            out.push(Inline::text(xspace_text(node)));
            return;
        }
        if let Some(sym) = TEXT_SYMBOLS.get(name) {
            out.push(Inline::text(*sym));
            return;
        }
        if is_ignore_macro(name) {
            return;
        }
        if accent_char(name).is_some() {
            // render the base: \"{\i} has a macro (dotless i) as its base
            let rendered = self.inlines(&group_nodes(node));
            let base = flat_text(&rendered);
            out.push(Inline::text(apply_text_accent(name, &base)));
            return;
        }
        if matches!(
            name,
            "MakeUppercase"
                | "MakeLowercase"
                | "uppercase"
                | "lowercase"
                | "MakeTextUppercase"
                | "MakeTextLowercase"
        ) {
            let mut inner = self.inlines(&group_nodes(node));
            change_case(&mut inner, name.contains("pper"));
            out.extend(inner);
            return;
        }
        // graceful degradation
        self.report.warn(
            &format!("\\{name}"),
            format!("unsupported inline macro \\{name}"),
        );
        out.push(Inline::RawInline(RawInline {
            latex: node.latex_verbatim().to_string(),
            reason: format!("unsupported macro \\{name}"),
            ..Default::default()
        }));
    }

    /// Expand a glossaries/acronym reference (\gls/\acrshort/…) to text.
    fn acronym_text(&mut self, name: &str, label: &str) -> String {
        let Some((short, long)) = self.acronyms.get(label).cloned() else {
            // a plain \newglossaryentry term: \gls/\glspl print its name
            if let Some(term) = self.glossary.entries.get(label) {
                let low = pystr::lower(name);
                let mut text = if low.ends_with("pl") {
                    term.plural.clone()
                } else {
                    term.text.clone()
                };
                if starts_upper(name) && !text.is_empty() {
                    text = upper_first(&text);
                }
                return text;
            }
            return label.to_string(); // undefined acronym -> emit the key
        };
        let low = pystr::lower(name);
        let plural = low.ends_with("pl");
        let key = if plural {
            &low[..low.len() - 2]
        } else {
            low.as_str()
        };
        let s = format!("{short}{}", if plural { "s" } else { "" });
        let lg = format!("{long}{}", if plural { "s" } else { "" });
        let full = format!("{lg} ({s})");
        let mut text = match key {
            "gls" => {
                let t = if self.acr_seen.contains(label) {
                    s
                } else {
                    full
                };
                self.acr_seen.insert(label.to_string());
                t
            }
            "acrshort" | "glsentryshort" => s,
            "acrlong" | "glsentrylong" => lg,
            "acrfull" => full,
            _ => s,
        };
        if starts_upper(name) && !text.is_empty() {
            // \Gls/\Acrlong/... capitalise
            text = upper_first(&text);
        }
        text
    }

    /// \printglossaries/\printacronyms -> a description list of the entries.
    fn glossary_list(&mut self, kind: Option<&str>) -> Option<Block> {
        let mut items = Vec::new();
        let item = |term: &str, body: &str| ListItem {
            blocks: vec![Block::Paragraph(Paragraph {
                inlines: vec![Inline::text(body)],
                align: None,
                indent: None,
            })],
            term: Some(vec![Inline::text(term)]),
            label: None,
        };
        if kind.is_none_or(|kind| matches!(kind, "acronym" | "abbreviations")) {
            for (short, long) in self.acronyms.values() {
                items.push(item(short, long));
            }
        }
        let entries: Vec<_> = self
            .glossary
            .entries
            .values()
            .filter(|entry| kind.is_none_or(|kind| entry.kind == kind))
            .cloned()
            .collect();
        for entry in entries {
            let name = self.fragment_inlines(&entry.name);
            let description = self.fragment_inlines(&entry.description);
            items.push(ListItem {
                term: Some(name),
                blocks: vec![Block::Paragraph(Paragraph {
                    inlines: description,
                    align: None,
                    indent: None,
                })],
                label: None,
            });
        }
        if items.is_empty() {
            return None;
        }
        Some(Block::ItemList(ItemList {
            ordered: false,
            items,
            description: true,
            ..Default::default()
        }))
    }

    fn inline_color(&mut self, node: &Node, name: &str, out: &mut Vec<Inline>) {
        let mut model: Option<String> = None;
        let mut groups: Vec<&[Node]> = Vec::new();
        for a in argnlist(node).iter().flatten() {
            if is_bracket_group(a) {
                model = Some(chars_of(a.nodelist().unwrap_or(&[])));
            } else if let Some((list, _)) = group_parts(a) {
                groups.push(list);
            }
        }
        let Some(last) = groups.last() else {
            return;
        };
        // The last mandatory group is the content.
        let inner = self.inlines(last);
        // \textcolor{C}{t} / \colorbox{C}{t} -> groups[0]; \fcolorbox{frame}{C}{t}
        // -> groups[-2] (the background colour)
        let color_group = if groups.len() >= 2 {
            Some(groups[groups.len() - 2])
        } else {
            None
        };
        let hexval = match color_group {
            Some(g) if !g.is_empty() => self
                .colors
                .resolve(&chars_of(g), model.as_deref().filter(|m| !m.is_empty())),
            _ => None,
        };
        match hexval {
            None => out.extend(inner),
            Some(h) if name == "textcolor" => out.push(Inline::Colored(Colored {
                inlines: inner,
                fg: Some(h),
                bg: None,
            })),
            Some(h) => out.push(Inline::Colored(Colored {
                inlines: inner,
                fg: None,
                bg: Some(h),
            })),
        }
    }

    fn inline_link(&mut self, node: &Node, out: &mut Vec<Inline>) {
        let groups: Vec<&[Node]> = argnlist(node)
            .iter()
            .flatten()
            .filter_map(group_parts)
            .map(|(n, _)| n)
            .collect();
        if node.macroname() == Some("url") && !groups.is_empty() {
            let url = url_text(groups[0]);
            out.push(Inline::Link(Link {
                inlines: vec![Inline::text(url.clone())],
                url,
                anchor: None,
            }));
        } else if groups.len() >= 2 {
            let url = url_text(groups[0]);
            let inner = self.inlines(groups[1]);
            out.push(Inline::Link(Link {
                inlines: inner,
                url,
                anchor: None,
            }));
        } else if let Some(g) = groups.first() {
            let url = url_text(g);
            out.push(Inline::Link(Link {
                inlines: vec![Inline::text(url.clone())],
                url,
                anchor: None,
            }));
        }
    }

    // -- blocks ----------------------------------------------------------- //

    pub fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        // A leading optional title adapter needs an explicit body state when
        // this same flow later uses persistent declarations. Keep standalone
        // optional-header documents on their established legacy path.
        fn has_column_declaration(nodes: &[Node]) -> bool {
            nodes.iter().any(|node| {
                if node.macroname() == Some("onecolumn")
                    || (node.macroname() == Some("twocolumn")
                        && argnlist(node).iter().flatten().next().is_none())
                {
                    return true;
                }
                match &node.kind {
                    // Only these bare groups are flattened into this flow.
                    // Environments and argument groups keep their own entry.
                    NodeKind::Group { nodelist, .. }
                        if has_block_content(nodelist)
                            || nodelist.iter().any(is_bib_block_macro) =>
                    {
                        has_column_declaration(nodelist)
                    }
                    _ => false,
                }
            })
        }
        self.block_nesting += 1;
        let blocks = self.blocks_in_flow(nodes, has_column_declaration(nodes), true);
        self.block_nesting -= 1;
        blocks
    }

    /// Schedule root-flow figure* / table* blocks at explicit clearpage
    /// boundaries. TeX's precise top/bottom placement and single-column float
    /// queues remain outside this bounded scheduling rule.
    pub(crate) fn flush_root_spanning_floats(&mut self, blocks: Vec<Block>) -> Vec<Block> {
        fn is_spanning_float(block: &Block) -> bool {
            matches!(block, Block::Figure(figure) if figure.spanning)
                || matches!(block, Block::Table(table) if table.spanning)
        }

        // Only defer a float when this root flow has a later explicit flush
        // boundary. With no such boundary, retain the established source
        // order rather than guessing where a trailing float should paginate.
        let mut clearpage_follows = vec![false; blocks.len()];
        let mut has_clearpage = false;
        for (index, block) in blocks.iter().enumerate().rev() {
            clearpage_follows[index] = has_clearpage;
            if matches!(block, Block::PageBreak(page) if page.kind == "clearpage") {
                has_clearpage = true;
            }
        }

        let mut out = Vec::with_capacity(blocks.len());
        let mut pending = VecDeque::new();
        for (index, block) in blocks.into_iter().enumerate() {
            if clearpage_follows[index] && is_spanning_float(&block) {
                pending.push_back(block);
                continue;
            }
            if matches!(&block, Block::PageBreak(page) if page.kind == "clearpage")
                && !pending.is_empty()
            {
                // Native page-break-before on the first float gives WPS a
                // distinct page for the deferred full-width float queue.
                out.push(Block::PageBreak(tex2word_ir::PageBreak {
                    kind: "floatpage".into(),
                }));
                out.extend(pending.drain(..));
            }
            out.push(block);
        }
        debug_assert!(
            pending.is_empty(),
            "a deferred float must have a later clearpage"
        );
        out
    }

    pub(crate) fn range_scoped_blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let previous = self.siunitx_ranges.clone();
        let blocks = self.blocks(nodes);
        self.siunitx_ranges = previous;
        blocks
    }

    fn blocks_in_flow(
        &mut self,
        nodes: &[Node],
        has_column_declaration: bool,
        leading_flow: bool,
    ) -> Vec<Block> {
        let mut out = Vec::new();
        let mut inline_buf = Vec::new();
        let mut paragraph_start = ParagraphStart::default();
        let mut scope_marks = Vec::new();
        if self.char_italic {
            scope_marks.push((0, Mark::Emph("italic")));
        }
        self.blocks_in_flow_into(
            nodes,
            FlowMode {
                has_column_declaration,
                leading_flow,
            },
            &mut out,
            &mut inline_buf,
            &mut paragraph_start,
            &mut scope_marks,
        );
        flush(
            &mut inline_buf,
            &mut scope_marks,
            &mut paragraph_start,
            &mut out,
        );
        out
    }

    /// Bare groups participate in the surrounding paragraph stream. Only
    /// actual paragraph/block boundaries flush it; braces delimit declarations.
    fn blocks_in_flow_into(
        &mut self,
        nodes: &[Node],
        mode: FlowMode,
        out: &mut Vec<Block>,
        inline_buf: &mut Vec<Inline>,
        paragraph_start: &mut ParagraphStart,
        scope_marks: &mut Vec<(usize, Mark)>,
    ) {
        let FlowMode {
            has_column_declaration,
            leading_flow,
        } = mode;
        for node in nodes {
            self.siunitx_ranges.class_command(node);
            let macroname = node.macroname();
            match &node.kind {
                NodeKind::Chars { chars } => {
                    // split on blank lines (paragraph breaks)
                    for (idx, part) in PAR_BREAK_RE.split_str(chars).into_iter().enumerate() {
                        if idx > 0 {
                            flush(inline_buf, scope_marks, paragraph_start, out);
                        }
                        let text =
                            text_chars(part, typewriter_scope(self.char_typewriter, scope_marks));
                        if !text.is_empty() {
                            inline_buf.push(Inline::text(text));
                            paragraph_start.observe(inline_buf);
                        }
                    }
                    continue;
                }
                NodeKind::Comment { .. } => continue,
                NodeKind::Math { .. } if is_display(node) => {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let b = self.math_block(node.latex_verbatim(), "displaymath", false);
                    out.push(b);
                    paragraph_start.continue_after_display();
                    continue;
                }
                NodeKind::Environment {
                    environmentname,
                    nodelist,
                    ..
                } if environmentname == "em" => {
                    // Like a bare {\em ...} group: preserve the surrounding
                    // paragraph stream and scope through nested block content.
                    let range_scope = self.siunitx_ranges.clone();
                    let scope_base = scope_marks.len();
                    let kind =
                        resolved_emphasis("emph", italic_scope(self.char_italic, scope_marks));
                    scope_marks.push((inline_buf.len(), Mark::Emph(kind)));
                    self.blocks_in_flow_into(
                        nodelist,
                        mode,
                        out,
                        inline_buf,
                        paragraph_start,
                        scope_marks,
                    );
                    self.siunitx_ranges = range_scope;
                    apply_marks(inline_buf, scope_marks);
                    scope_marks.truncate(scope_base);
                    for (start, _) in scope_marks.iter_mut() {
                        *start = inline_buf.len();
                    }
                    continue;
                }
                NodeKind::Environment { .. } => {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let start = out.len();
                    let previous_italic = self.char_italic;
                    self.char_italic = italic_scope(previous_italic, scope_marks);
                    self.environment(node, out);
                    self.char_italic = previous_italic;
                    let base = node.environmentname().unwrap_or("").trim_end_matches('*');
                    if base == "thebibliography" {
                        for block in &mut out[start..] {
                            if let Block::Bibliography(bibliography) = block {
                                bibliography.font_size_half_points = font_size_scope(scope_marks);
                            }
                        }
                    }
                    if base != "math" && is_math_env(base) {
                        paragraph_start.continue_after_display();
                    }
                    continue;
                }
                // a bare {...} group wrapping a block environment -> descend
                NodeKind::Group { nodelist, .. }
                    if has_block_content(nodelist)
                        || nodelist.iter().any(is_bib_block_macro)
                        || has_scoped_font_reset(nodelist) =>
                {
                    let range_scope = self.siunitx_ranges.clone();
                    let scope_base = scope_marks.len();
                    self.blocks_in_flow_into(
                        nodelist,
                        mode,
                        out,
                        inline_buf,
                        paragraph_start,
                        scope_marks,
                    );
                    self.siunitx_ranges = range_scope;
                    // Resolve declarations introduced by this group on its
                    // still-buffered tail, then resume the enclosing scope.
                    apply_marks(inline_buf, scope_marks);
                    scope_marks.truncate(scope_base);
                    // The existing tail has its complete style. Resume the
                    // enclosing declarations only on subsequently added text.
                    for (start, _) in scope_marks.iter_mut() {
                        *start = inline_buf.len();
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(name) = macroname {
                if name == crate::conditionals::CONDITIONAL_SOURCE_MACRO {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let (latex, reason) = self.conditional_raw(node);
                    out.push(Block::RawPassthrough(RawPassthrough { latex, reason }));
                    continue;
                }
                if self.doc_class == "thuthesis"
                    && name == super::thuthesis::committee::SOURCE_MACRO
                {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let (latex, reason) = self.committee_raw(node);
                    self.report.warn("committee", reason.clone());
                    out.push(Block::RawPassthrough(RawPassthrough { latex, reason }));
                    continue;
                }
                if self.doc_class == "thuthesis"
                    && name == super::thuthesis::backmatter::SOURCE_MACRO
                {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if let Some((latex, reason)) = self.backmatter_raw(node) {
                        self.report.warn("thuthesis-backmatter", reason.clone());
                        out.push(Block::RawPassthrough(RawPassthrough { latex, reason }));
                    }
                    continue;
                }
                if self.doc_class == "thuthesis" && matches!(name, "copyrightpage" | "statement") {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let optional = optional_group(node).map(latex_of);
                    let page = self
                        .thuthesis_pages
                        .as_ref()
                        .ok_or_else(|| {
                            self.thuthesis_pages_warning.clone().unwrap_or_else(|| {
                                "the local class-page definitions are unproven".into()
                            })
                        })
                        .and_then(|pages| pages.page(name, optional.as_deref()));
                    match page {
                        Ok(page) => out.push(Block::ClassPage(page)),
                        Err(reason) => {
                            self.report.warn(name, reason.clone());
                            out.push(Block::Paragraph(Paragraph {
                                inlines: vec![Inline::RawInline(RawInline {
                                    latex: node.latex_verbatim().to_string(),
                                    reason,
                                    ..Default::default()
                                })],
                                ..Default::default()
                            }));
                        }
                    }
                    continue;
                }
                if name == "par" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    continue;
                }
                if name == crate::heading_layout::MARKER {
                    let owner = chars_of(&group_nodes(node));
                    if self.heading_owners.remove(&owner) {
                        self.pending_heading_owner = Some(owner);
                    } else {
                        self.pending_heading_owner = None;
                        self.report.warn(
                            "source-heading-layout",
                            "unvalidated or repeated private source heading marker was ignored",
                        );
                    }
                    continue;
                }
                if matches!(name, "newpage" | "clearpage") {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if name == "clearpage" {
                        self.report.warn("clearpage", "native page break retained; root-flow spanning figures and tables are queued for explicit clearpage, while other TeX float scheduling is not evaluated");
                    }
                    out.push(Block::PageBreak(tex2word_ir::PageBreak {
                        kind: name.into(),
                    }));
                    continue;
                }
                if matches!(name, "indent" | "noindent") {
                    paragraph_start.command(name);
                    continue;
                }
                if name == "label" {
                    self.set_label(&chars_of(&group_nodes(node)));
                    continue;
                }
                if name == "backmatter" && self.appendix_bibunits {
                    self.active_bib_scope = None;
                }
                if name == "appendix" || name == "beginappendix" {
                    self.in_appendix = true;
                    self.chapter_count = 0;
                    continue;
                }
                if section_level(name.trim_end_matches('*'), false).is_some() {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    self.heading(node, out);
                    continue;
                }
                if let Some(kind) = toc_kind(name) {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if kind == "contents" {
                        if let Some(warning) = self.contents_pagination_warning.take() {
                            self.report.warn("toc-pagination", warning);
                        }
                    } else if matches!(kind, "figures" | "tables") {
                        if let Some(warning) = self.list_pagination_warning.take() {
                            self.report.warn("toc-pagination", warning);
                        }
                    }
                    out.push(Block::TableOfContents(TableOfContents {
                        kind: kind.into(),
                        page_break_before: match kind {
                            "contents" => self.contents_page_break_before,
                            "figures" | "tables" => self.list_page_break_before,
                            _ => None,
                        },
                    }));
                    continue;
                }
                if !self.title_done && self.revtex_note(node, name) {
                    continue;
                }
                if is_front_matter(name) {
                    if let Some(fm) = self.front_matter(node) {
                        if !fm.is_empty() {
                            flush(inline_buf, scope_marks, paragraph_start, out);
                            out.extend(fm);
                        }
                        continue;
                    }
                }
                if matches!(
                    name,
                    "title"
                        | "date"
                        | "IEEEkeywords"
                        | "markboth"
                        | "markright"
                        | "runninghead"
                        | "shorttitle"
                ) {
                    self.meta_macro(node);
                    continue;
                }
                if name == "thanks"
                    && self.meta.title.as_ref().is_some_and(|t| !t.is_empty())
                    && !self.title_done
                {
                    // amsart-style \thanks between \author and \maketitle: a
                    // first-page note on the title, not a mark on a line of its own
                    let inner = self.inlines(&group_nodes(node));
                    if let Some(title) = self.meta.title.as_mut() {
                        title.push(Inline::Footnote(Footnote {
                            inlines: inner,
                            ..Default::default()
                        }));
                    }
                    continue;
                }
                if name == "maketitle" {
                    if self.acm_sigconf.is_some() && !self.title_done {
                        flush(inline_buf, scope_marks, paragraph_start, out);
                        out.append(&mut self.acm_teasers);
                        if let Some(blocks) = self
                            .meta
                            .abstract_
                            .take()
                            .filter(|blocks| !blocks.is_empty())
                        {
                            out.push(Block::AbstractSection(AbstractSection {
                                source_environment: "abstract".into(),
                                title: Some(vec![Inline::text("Abstract")]),
                                blocks,
                                page_break_before: false,
                            }));
                        }
                        self.finish_acm_ccs(out);
                        if let Some(keywords) = self
                            .meta
                            .keywords
                            .take()
                            .filter(|keywords| !keywords.is_empty())
                        {
                            let mut inlines = vec![Inline::Emphasis(Emphasis {
                                kind: "bold".into(),
                                inlines: vec![Inline::text("Keywords: ")],
                            })];
                            inlines.extend(keywords);
                            out.push(Block::Paragraph(Paragraph {
                                inlines,
                                ..Default::default()
                            }));
                        }
                        // A native footnote in the full-width title section
                        // makes WPS start the continuous two-column section on
                        // the next page. Keep numbered author notes with the
                        // editable first-column front matter.
                        if let Some(acm) = self.acm_sigconf.as_mut() {
                            out.extend(acm.notes.drain(..).map(|inlines| {
                                Block::Paragraph(Paragraph {
                                    inlines,
                                    ..Default::default()
                                })
                            }));
                        }
                    }
                    self.title_done = true;
                    if self.doc_class == "thuthesis" {
                        flush(inline_buf, scope_marks, paragraph_start, out);
                        let print_parity = self.thuthesis_cover.as_ref().is_some_and(
                            super::thuthesis::cover::CoverData::print_parity_unimplemented,
                        );
                        let pages = self
                            .thuthesis_cover
                            .clone()
                            .ok_or_else(|| {
                                self.thuthesis_cover_warning.clone().unwrap_or_else(|| {
                                    "the local cover definitions or call state are unproven".into()
                                })
                            })
                            .and_then(|cover| cover.pages(self));
                        match pages {
                            Ok(pages) => {
                                out.extend(pages.into_iter().map(Block::ClassPage));
                                self.report.warn("thuthesis-cover-layout", "native cover text is editable; source-specific cover geometry, vertical filling and font-family layout are not yet fully represented");
                                if print_parity {
                                    self.report.warn("thuthesis-cover-parity", "native cover content is restored; print-mode right-page placement and parity-dependent blank pages are not implemented");
                                }
                            }
                            Err(reason) => {
                                self.report.warn("thuthesis-cover", reason.clone());
                                out.push(Block::RawPassthrough(RawPassthrough {
                                    latex: node.latex_verbatim().to_string(),
                                    reason,
                                }));
                            }
                        }
                    }
                    continue;
                }
                if name == "twlistingcaption" {
                    // lstlisting caption=/label= (see preprocess): for the next code block
                    let g = brace_groups(node);
                    if g.len() == 3 {
                        let label = pystr::strip(&chars_of(g[0])).to_string();
                        let caption = self.inlines(g[1]);
                        self.pending_listing = Some((
                            Some(label).filter(|l| !l.is_empty()),
                            Some(caption).filter(|c| !c.is_empty()),
                            pystr::strip(&chars_of(g[2])) != "0",
                        ));
                    }
                    continue;
                }
                if name == "twinputlisting" {
                    let groups = brace_groups(node);
                    if groups.len() == 2 {
                        let id = chars_of(groups[1]);
                        if let Some(mut code) = self.input_listings.get(id.trim()).cloned() {
                            flush(inline_buf, scope_marks, paragraph_start, out);
                            let caption = self.inlines(groups[0]);
                            code.caption = Some(caption).filter(|c| !c.is_empty());
                            out.push(Block::CodeBlock(code));
                            continue;
                        }
                    }
                }
                if name == "onecolumn"
                    || (name == "twocolumn" && argnlist(node).iter().flatten().next().is_none())
                {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if self.article_twocolumn_abstract {
                        self.article_columns = if name == "onecolumn" { 1 } else { 2 };
                    }
                    out.push(Block::ColumnChange(tex2word_ir::ColumnChange {
                        columns: if name == "onecolumn" { 1 } else { 2 },
                    }));
                    continue;
                }
                if name == "twocolumn" {
                    // \twocolumn[full-width header]: the optional argument is content
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let leading = leading_flow && out.is_empty();
                    if leading && has_column_declaration {
                        if self.article_twocolumn_abstract {
                            self.article_columns = 2;
                        }
                        out.push(Block::ColumnChange(tex2word_ir::ColumnChange {
                            columns: 2,
                        }));
                    }
                    if !leading {
                        self.report.warn("twocolumn", "optional header after body content or a column declaration is not fully supported; legacy header content is retained without a guessed persistent section boundary");
                    }
                    for arg in argnlist(node).iter().flatten() {
                        if let NodeKind::Group { nodelist, .. } = &arg.kind {
                            let inner = self.range_scoped_blocks(nodelist);
                            out.extend(inner);
                        }
                    }
                    continue;
                }
                if name == "subjclass" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let p = self.subjclass(node);
                    out.push(Block::Paragraph(p));
                    continue;
                }
                if name == "parbox" {
                    let groups = brace_groups(node);
                    if let Some(last) = groups.last().filter(|g| has_block_content(g)) {
                        flush(inline_buf, scope_marks, paragraph_start, out);
                        let inner = self.range_scoped_blocks(last);
                        out.extend(inner);
                        continue;
                    }
                }
                if is_box_wrapper(name) {
                    // box-scaling wrappers are transparent: process their content as
                    // blocks so nested tabulars/minipages survive (\resizebox{w}{h}{X}).
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if let Some(last) = brace_groups(node).last() {
                        let inner = self.range_scoped_blocks(last);
                        out.extend(inner);
                    }
                    continue;
                }
                if name == "includegraphics" {
                    // mid-paragraph -> inline image; otherwise a bare Figure
                    if has_visible(inline_buf) {
                        self.inline_node(node, inline_buf);
                    } else {
                        flush(inline_buf, scope_marks, paragraph_start, out);
                        out.push(Block::Figure(Figure {
                            image: Some(make_image(node)),
                            source: node.latex_verbatim().to_string(),
                            ..Figure::default()
                        }));
                    }
                    continue;
                }
                if name == "bibliographystyle" {
                    let style = chars_of(&group_nodes(node));
                    if !style.is_empty() {
                        if let Some(index) = self.active_bib_scope {
                            self.bib_scopes[index].style = style;
                        } else {
                            self.bib_style = style;
                            self.bibstyle_set = true;
                        }
                    }
                    continue;
                }
                if name == "nocite" {
                    for key in chars_of(&group_nodes(node)).split(',') {
                        if !pystr::strip(key).is_empty() {
                            let key = pystr::strip(key).to_string();
                            if let Some(index) = self.active_bib_scope {
                                self.bib_scopes[index].nocite_keys.push(key);
                            } else {
                                self.nocite_keys.push(key);
                            }
                        }
                    }
                    continue;
                }
                if name == "bibliography" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    for n in chars_of(&group_nodes(node)).split(',') {
                        if !pystr::strip(n).is_empty() {
                            self.add_bib_file(pystr::strip(n));
                        }
                    }
                    out.push(self.bibliography_placeholder(font_size_scope(scope_marks)));
                    continue;
                }
                if name == "addbibresource" {
                    for n in chars_of(&group_nodes(node)).split(',') {
                        if !pystr::strip(n).is_empty() {
                            self.add_bib_file(pystr::strip(n));
                        }
                    }
                    continue;
                }
                if name == "putbib" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    if let Some(names) = optional_group(node) {
                        for name in chars_of(names)
                            .split(',')
                            .filter(|name| !name.trim().is_empty())
                        {
                            self.add_bib_file(name.trim());
                        }
                    }
                    out.push(self.bibliography_placeholder(font_size_scope(scope_marks)));
                    continue;
                }
                if name == "printbibliography" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    out.push(self.bibliography_placeholder(font_size_scope(scope_marks)));
                    continue;
                }
                if name == "printindex" {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    out.push(Block::Index(Index {}));
                    continue;
                }
                if PRINTGLOSSARY_MACROS.contains(&name) {
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let options = optional_group(node).map(latex_of).unwrap_or_default();
                    let fields = super::glossary::fields(&options);
                    let default_kind = match name {
                        "printglossary" | "printnoidxglossary" => Some("main"),
                        "printacronyms" => Some("acronym"),
                        "printabbreviations" => Some("abbreviations"),
                        _ => None,
                    };
                    let kind = fields.get("type").map(String::as_str).or(default_kind);
                    self.report.warn(name, "glossary layout is simplified; custom styles, sorting and location lists are not preserved");
                    if let Some(g) = self.glossary_list(kind) {
                        out.push(g);
                    }
                    continue;
                }
                if matches!(name, "blockquote" | "blockcquote" | "foreignblockquote") {
                    // csquotes block quote -> a Quote block (last {} group)
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let body = match brace_groups(node).last() {
                        Some(g) => self.range_scoped_blocks(g),
                        None => Vec::new(),
                    };
                    let body = if body.is_empty() {
                        vec![Block::Paragraph(Paragraph::default())]
                    } else {
                        body
                    };
                    out.push(Block::Quote(Quote {
                        blocks: body,
                        ..Quote::default()
                    }));
                    continue;
                }
                if name == "epigraph" {
                    // \epigraph{quote}{source} -> a Quote with a right-aligned
                    // italic attribution line underneath
                    flush(inline_buf, scope_marks, paragraph_start, out);
                    let groups = brace_groups(node);
                    let quote = match groups.first() {
                        Some(g) => self.inlines(g),
                        None => Vec::new(),
                    };
                    let mut blocks = vec![Block::Paragraph(Paragraph {
                        inlines: quote,
                        align: None,
                        indent: None,
                    })];
                    if groups.len() > 1 {
                        let src = self.inlines(groups[1]);
                        let src = clean_inlines(src, true);
                        if !src.is_empty() {
                            blocks.push(Block::Paragraph(Paragraph {
                                inlines: vec![Inline::Emphasis(Emphasis {
                                    inlines: src,
                                    kind: "italic".into(),
                                })],
                                align: Some("right".into()),
                                indent: None,
                            }));
                        }
                    }
                    out.push(Block::Quote(Quote {
                        blocks,
                        ..Quote::default()
                    }));
                    continue;
                }
                // block-level declaration scopes used unbraced
                if name == "color" || name == "normalcolor" {
                    let fg = if name == "color" {
                        self.color_of(node)
                    } else {
                        None
                    };
                    scope_marks.push((inline_buf.len(), Mark::Color(fg)));
                    continue;
                }
                if let Some(kind) = emphasis_decl(name) {
                    let kind = resolved_emphasis(kind, italic_scope(self.char_italic, scope_marks));
                    // Legacy LaTeX font commands select normalfont before
                    // their requested axis, unlike the NFSS declarations.
                    if matches!(name, "bf" | "it" | "sl" | "sc" | "tt") {
                        scope_marks.push((inline_buf.len(), Mark::NormalFont));
                    }
                    scope_marks.push((inline_buf.len(), Mark::Emph(kind)));
                    continue;
                }
                if let Some(half_points) = font_size_hp(name) {
                    scope_marks.push((inline_buf.len(), Mark::FontSize(half_points)));
                    continue;
                }
                let reset = match name {
                    "normalfont" | "rm" | "sf" => Some(Mark::NormalFont),
                    "mdseries" => Some(Mark::MediumSeries),
                    "upshape" => Some(Mark::UprightShape),
                    "rmfamily" | "sffamily" => Some(Mark::RomanFamily),
                    _ => None,
                };
                if let Some(reset) = reset {
                    scope_marks.push((inline_buf.len(), reset));
                    continue;
                }
            }
            // otherwise inline content
            let previous_typewriter = self.char_typewriter;
            let previous_italic = self.char_italic;
            self.char_italic = italic_scope(previous_italic, scope_marks);
            self.char_typewriter = typewriter_scope(previous_typewriter, scope_marks);
            if let NodeKind::Group { nodelist, .. } = &node.kind {
                let range_scope = self.siunitx_ranges.clone();
                inline_buf.extend(
                    self.scoped_inlines_with_paragraph_start(nodelist, Some(&mut *paragraph_start)),
                );
                self.siunitx_ranges = range_scope;
            } else {
                self.inline_node(node, inline_buf);
                paragraph_start.observe(inline_buf);
            }
            self.char_typewriter = previous_typewriter;
            self.char_italic = previous_italic;
        }
    }

    pub(crate) fn meta_macro(&mut self, node: &Node) {
        let name = node.macroname().unwrap_or("");
        if name == "author" {
            // one \author may list several authors separated by \and
            for seg in split_on_and(&group_nodes(node)) {
                let inner = self.author_inlines(&seg);
                let inner = clean_inlines(inner, true);
                if !inner.is_empty() {
                    self.meta.authors.push(inner);
                }
            }
            return;
        }
        if matches!(name, "institute" | "affiliation" | "affil" | "address") {
            for seg in split_on_and(&group_nodes(node)) {
                let inner = self.inlines(&seg);
                let inner = clean_inlines(inner, true);
                if !inner.is_empty() {
                    self.meta.affiliations.push(inner);
                }
            }
            return;
        }
        if matches!(
            name,
            "markboth" | "markright" | "runninghead" | "shorttitle"
        ) {
            // \markboth{even}{odd} -> the odd (recto) head
            let groups = brace_groups(node);
            let head_nodes: std::borrow::Cow<[Node]> = match groups.last() {
                Some(g) => std::borrow::Cow::Borrowed(*g),
                None => group_nodes(node),
            };
            let head = pystr::strip(&normalize_ws(&chars_of(&head_nodes))).to_string();
            if !head.is_empty() && self.meta.running_head.as_deref().unwrap_or("").is_empty() {
                self.meta.running_head = Some(head);
            }
            return;
        }
        let inner = self.inlines(&group_nodes(node));
        let inner = clean_inlines(inner, true);
        match name {
            "title" => {
                self.meta.title = Some(inner);
                // \title[running head]{full title}
                if let Some(opt) = optional_group(node) {
                    if self.meta.running_head.as_deref().unwrap_or("").is_empty() {
                        let head = pystr::strip(&normalize_ws(&chars_of(opt))).to_string();
                        if !head.is_empty() {
                            self.meta.running_head = Some(head);
                        }
                    }
                }
            }
            "date" => self.meta.date = Some(inner),
            "keywords" | "IEEEkeywords" => self.meta.keywords = Some(inner),
            "email" if !inner.is_empty() => {
                let mut v = vec![Inline::text("Email: ")];
                v.extend(inner);
                self.meta.affiliations.push(v);
            }
            "orcid" => {
                let oid = pystr::strip(&chars_of(&group_nodes(node))).to_string();
                if !oid.is_empty() {
                    let url = if oid.starts_with("http") {
                        oid.clone()
                    } else {
                        format!("https://orcid.org/{oid}")
                    };
                    self.meta.affiliations.push(vec![Inline::Link(Link {
                        inlines: vec![Inline::text(format!("ORCID: {oid}"))],
                        url,
                        anchor: None,
                    })]);
                }
            }
            _ => {}
        }
    }

    fn heading(&mut self, node: &Node, out: &mut Vec<Block>) {
        let name = node.macroname().unwrap_or("").trim_end_matches('*');
        if name == "chapter" {
            if let Some(warning) = self.chapter_pagination_warning.take() {
                self.report.warn("chapter-pagination", warning);
            }
        }
        if self.appendix_bibunits && self.in_appendix && name == "chapter" && !has_star(node) {
            self.appendix_bib_count += 1;
            let letter = super::bibliography::appendix_letter(self.appendix_bib_count);
            let prefix = self
                .appendix_bib_prefix
                .then(|| format!("{}.", letter.to_uppercase()));
            self.begin_bib_scope(format!("appendix-{letter}"), prefix);
        }
        let committee_section = self.in_thuthesis_committee && name == "section";
        let level = if committee_section {
            2
        } else {
            section_level(name, self.book_mode).unwrap_or(1)
        };
        // A label in the heading argument belongs to this heading, not the
        // previously emitted target. Establish its slot before reading it.
        let label = self.label_target(None);
        let inner = self.inlines(&group_nodes(node));
        let inner = clean_inlines(inner, true);
        // \chapter..\subsubsection are numbered by default; starred forms and
        // the run-in \paragraph/\subparagraph are not; \part has its own flag
        let is_part = name == "part";
        let numbered =
            !committee_section && !has_star(node) && (is_numbered_section(name) || is_part);
        let chapter_style = (name == "chapter")
            .then_some(self.chapter_heading_style)
            .flatten();
        let chapter_label = if numbered && chapter_style.is_some() {
            self.chapter_count += 1;
            let number = if self.in_appendix {
                super::bibliography::appendix_letter(self.chapter_count).to_ascii_uppercase()
            } else {
                self.chapter_count.to_string()
            };
            Some(if self.in_appendix {
                format!("Appendix {number}")
            } else {
                format!("Chapter {number}")
            })
        } else {
            None
        };
        let (chapter_profile, chapter_class_size) = chapter_style.map_or((None, None), |style| {
            (
                Some(super::chapter_pagination::NATIVE_CHAPTER_PROFILE.to_string()),
                Some(style.class_size),
            )
        });
        out.push(Block::Heading(Heading {
            level,
            inlines: inner,
            label,
            numbered,
            appendix: self.in_appendix && numbered && !is_part,
            part: is_part,
            source_command: (name == "chapter").then(|| "chapter".to_string()),
            page_break_before: name == "chapter" && self.chapter_page_break_before,
            chapter_profile,
            chapter_label,
            chapter_class_size,
            source_layout: self.pending_heading_owner.take().map(|owner_id| {
                tex2word_ir::SourceHeadingLayout {
                    owner_id,
                    ..Default::default()
                }
            }),
        }));
    }

    fn math_block(&mut self, verbatim: &str, env: &str, numbered: bool) -> Block {
        let (verbatim, opaque) = self.restore_math_conditional_sources(verbatim);
        let latex = strip_math_delims(&verbatim, env);
        if opaque {
            let label = self.label_target(None);
            return Block::MathBlock(MathBlock {
                latex,
                numbered,
                label,
                env: env.into(),
                line_labels: Vec::new(),
            });
        }
        let latex = self.glossary.math(&latex, &mut self.report);
        // Per-line labels, aligned with the lines the math engine renders
        let mut line_labels: Vec<Option<String>> = Vec::new();
        if latex.contains("\\label") {
            for seg in tex2word_math::omml::split_top_level(&latex, "\\\\") {
                let lab = if seg.contains("\\label") {
                    extract_label(&seg)
                } else {
                    None
                };
                if !pystr::strip(&LABEL_TAG_RE.sub("", &seg)).is_empty() {
                    line_labels.push(lab);
                }
            }
        }
        let label = line_labels
            .iter()
            .flatten()
            .find(|l| !l.is_empty())
            .cloned();
        let latex = pystr::strip(&LABEL_TAG_RE.sub("", &latex)).to_string();
        let label = self.label_target(label);
        Block::MathBlock(MathBlock {
            latex,
            numbered,
            label,
            env: env.into(),
            line_labels,
        })
    }

    fn restore_math_conditional_sources(&mut self, source: &str) -> (String, bool) {
        // Math nodes retain verbatim text instead of visiting their child
        // macros. Restore generated islands here, before the math cascade,
        // without scanning replacement source for another canonical marker.
        let bytes = source.as_bytes();
        let (mut pos, mut copied) = (0usize, 0usize);
        let mut output = String::new();
        let mut restored = false;
        while pos < source.len() {
            match bytes[pos] {
                b'%' => {
                    pos = source[pos..]
                        .find('\n')
                        .map_or(source.len(), |offset| pos + offset + 1);
                }
                b'\\' => {
                    let start = pos;
                    pos += 1;
                    let name_start = pos;
                    while bytes
                        .get(pos)
                        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
                    {
                        pos += 1;
                    }
                    if pos == name_start {
                        if let Some(symbol) = source[pos..].chars().next() {
                            pos += symbol.len_utf8();
                        }
                        continue;
                    }
                    if &source[name_start..pos] != crate::conditionals::CONDITIONAL_SOURCE_MACRO
                        || bytes.get(pos) != Some(&b'{')
                    {
                        continue;
                    }
                    let id_start = pos + 1;
                    let Some(close) = source[id_start..].find('}') else {
                        continue;
                    };
                    let end = id_start + close + 1;
                    let Some(raw) = self.conditional_sources.get(&source[id_start..end - 1]) else {
                        continue;
                    };
                    output.push_str(&source[copied..start]);
                    output.push_str(raw);
                    copied = end;
                    pos = end;
                    restored = true;
                }
                _ => {
                    pos += source[pos..].chars().next().unwrap().len_utf8();
                }
            }
        }
        output.push_str(&source[copied..]);
        let latex =
            crate::conditionals::restore_conditional_sources(&output, &self.conditional_sources);
        let opaque = restored || latex != output;
        if opaque {
            self.report.warn(
                "conditional-definition-unknown",
                "command-definition query in math depends on unproven external class or package semantics; preserving the complete original conditional without selecting either branch",
            );
        }
        (latex, opaque)
    }

    fn conditional_raw(&mut self, node: &Node) -> (String, String) {
        // Only a literal generated ID may acquire a source binding. Flattening
        // nested groups or macros here could make a forged marker alias it.
        let id = match argnlist(node) {
            [Some(argument)] => group_parts(argument).and_then(|(children, delimiters)| {
                (delimiters.0 == "{"
                    && delimiters.1 == "}"
                    && children
                        .iter()
                        .all(|child| matches!(&child.kind, NodeKind::Chars { .. })))
                .then(|| {
                    children
                        .iter()
                        .map(Node::latex_verbatim)
                        .collect::<String>()
                })
            }),
            _ => None,
        };
        let (latex, reason) = match id.as_deref().and_then(|id| self.conditional_sources.get(id)) {
            Some(source) => (crate::conditionals::restore_conditional_sources(source, &self.conditional_sources),
                "command-definition query depends on unproven external class or package semantics; preserving the complete original conditional without selecting either branch".to_string()),
            None => (node.latex_verbatim().to_string(),
                "unbound or malformed conditional source marker; preserving literal source without interpreting it".to_string()),
        };
        self.report
            .warn("conditional-definition-unknown", reason.clone());
        (latex, reason)
    }

    fn backmatter_raw(&mut self, node: &Node) -> Option<(String, String)> {
        let id = chars_of(&group_nodes(node));
        match self.thuthesis_backmatter_calls.get(&id) {
            Some(call) if matches!(call.title, Ok(None)) => {
                if self.appendix_bibunits {
                    self.active_bib_scope = None;
                }
                None
            }
            Some(call) => Some((
                call.original.clone(),
                call.title.as_ref().err().cloned().unwrap_or_else(|| {
                    "backmatter environment is not supported in this context".into()
                }),
            )),
            None => Some((
                node.latex_verbatim().into(),
                "unbound backmatter source marker".into(),
            )),
        }
    }

    fn backmatter(&mut self, node: &Node, out: &mut Vec<Block>) {
        let options = optional_group(node).map(latex_of).unwrap_or_default();
        let call = super::thuthesis::backmatter::source_id(&options)
            .and_then(|id| self.thuthesis_backmatter_calls.get(id))
            .cloned();
        let Some(call) = call else {
            let reason = "backmatter environment lost its audited source binding";
            self.report.warn("thuthesis-backmatter", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: node.latex_verbatim().into(),
                reason: reason.into(),
            }));
            return;
        };
        let spec = call.native_spec();
        let title = match call.title {
            Ok(Some(title)) => title,
            Ok(None) => return,
            Err(reason) => {
                self.report.warn("thuthesis-backmatter", reason.clone());
                out.push(Block::RawPassthrough(RawPassthrough {
                    latex: call.original,
                    reason,
                }));
                return;
            }
        };
        let Some(spec) = spec else {
            let reason = "backmatter source command has no exact native profile";
            self.report.warn("thuthesis-backmatter", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: call.original,
                reason: reason.into(),
            }));
            return;
        };
        // Audited backmatter helpers end the appendix reference unit before
        // body parsing (and comments/resolution before graduate filtering).
        if self.appendix_bibunits {
            self.active_bib_scope = None;
        }
        if !super::thuthesis::backmatter::supported_nodes(node.nodelist().unwrap_or(&[])) {
            let reason = "backmatter body contains unsupported nodes or state changes";
            self.report.warn("thuthesis-backmatter", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: call.original,
                reason: reason.into(),
            }));
            return;
        }
        let warnings = self.report.warnings().len();
        let blocks = self.blocks(node.nodelist().unwrap_or(&[]));
        if !super::thuthesis::backmatter::supported_blocks(&blocks)
            || self.report.warnings().len() != warnings
        {
            let reason = "backmatter body contains unsupported or unproven native constructs";
            self.report.warn("thuthesis-backmatter", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: call.original,
                reason: reason.into(),
            }));
            return;
        }
        self.report.warn("thuthesis-backmatter-pagination", "audited backmatter page boundaries retained; TeX float-queue flushing is not reproduced");
        if call.command == super::thuthesis::acknowledgements::COMMAND {
            self.report.warn("thuthesis-acknowledgements-spacing", "the audited title gap is editable EM SPACE; exact TeX quad width in WPS remains unverified");
        }
        out.push(Block::ClassPage(tex2word_ir::ClassPage {
            profile: spec.profile.into(),
            source_command: call.command,
            title: vec![Inline::text(title)],
            blocks,
            page_break_before: spec.page_break_before,
            page_break_after: spec.page_break_after,
        }));
    }

    fn committee_raw(&self, node: &Node) -> (String, String) {
        let id = chars_of(&group_nodes(node));
        self.thuthesis_committee_calls.get(&id).map_or_else(
            || (node.latex_verbatim().into(), "unbound committee source marker; retaining source".into()),
            |call| (call.original.clone(), call.title.as_ref().err().cloned()
                .unwrap_or_else(|| "committee source cannot be rendered in this context; retaining the whole environment".into())),
        )
    }

    fn committee(&mut self, node: &Node, out: &mut Vec<Block>) {
        let options = optional_group(node).map(latex_of).unwrap_or_default();
        let call = super::thuthesis::committee::source_id(&options)
            .and_then(|id| self.thuthesis_committee_calls.get(id))
            .cloned();
        let Some(call) = call else {
            let reason =
                "committee use has no audited source binding; retaining the whole environment";
            self.report.warn("committee", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: node.latex_verbatim().into(),
                reason: reason.into(),
            }));
            return;
        };
        let title = match call.title {
            Ok(ref title) => title.clone(),
            Err(ref reason) => {
                self.report.warn("committee", reason.clone());
                out.push(Block::RawPassthrough(RawPassthrough {
                    latex: call.original,
                    reason: reason.clone(),
                }));
                return;
            }
        };
        let was_committee = self.in_thuthesis_committee;
        self.in_thuthesis_committee = true;
        let warnings = self.report.warnings().len();
        let mut blocks = self.blocks(node.nodelist().unwrap_or(&[]));
        self.in_thuthesis_committee = was_committee;
        let checked =
            super::thuthesis::committee_tables::apply(&call.body, &mut blocks).and_then(|_| {
                if super::thuthesis::committee::supported_blocks(&blocks)
                    && self.report.warnings().len() == warnings
                {
                    Ok(())
                } else {
                    Err("committee body contains unsupported or unproven native constructs".into())
                }
            });
        if let Err(reason) = checked {
            self.report.warn("committee", reason.clone());
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: call.original,
                reason,
            }));
            return;
        }
        self.report.warn("committee-pagination", "audited committee page boundaries retained; parity-dependent blank pages and TeX float-queue flushing are not reproduced");
        out.push(Block::ClassPage(tex2word_ir::ClassPage {
            source_command: "committee".into(),
            profile: "thuthesis-graduate-committee-v1".into(),
            title: vec![Inline::text(title)],
            blocks,
            page_break_before: true,
            page_break_after: true,
        }));
    }

    fn environment(&mut self, node: &Node, out: &mut Vec<Block>) {
        let range_scope = self.siunitx_ranges.clone();
        self.siunitx_ranges.enter_environment(node);
        self.environment_in_scope(node, out);
        self.siunitx_ranges = range_scope;
    }

    fn environment_in_scope(&mut self, node: &Node, out: &mut Vec<Block>) {
        if super::siunitx_ranges::bibliography_configuration(node) {
            let reason = "range configuration across bibliography items is unproven; preserving the complete environment".to_string();
            self.report.warn("siunitx-range", reason.clone());
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: node.latex_verbatim().to_string(),
                reason,
            }));
            return;
        }
        if node.environmentname() == Some("committee") && self.doc_class == "thuthesis" {
            self.committee(node, out);
            return;
        }
        if node.environmentname() == Some(super::thuthesis::backmatter::NATIVE_ENV)
            && self.doc_class == "thuthesis"
        {
            self.backmatter(node, out);
            return;
        }
        if self.doc_class == "thuthesis"
            && matches!(node.environmentname(), Some("comments" | "resolution"))
        {
            let reason = "generated backmatter environment has no audited source binding; retaining the complete environment";
            self.report.warn("thuthesis-backmatter", reason);
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: node.latex_verbatim().into(),
                reason: reason.into(),
            }));
            return;
        }
        if self.front_env(node, out) {
            return;
        }
        let name = node.environmentname().unwrap_or("");
        let base = name.trim_end_matches('*');
        let starred = name.ends_with('*');
        let nodelist = node.nodelist().unwrap_or(&[]);
        if base == "bibunit" {
            if !super::bibliography::unit_is_started(nodelist) {
                out.extend(self.blocks(nodelist));
                return;
            }
            let previous = self.active_bib_scope;
            if previous.is_some() {
                self.report
                    .warn("bibunit", "nested bibunit environments are unsupported");
            }
            self.explicit_bib_count += 1;
            self.begin_bib_scope(format!("bu{}", self.explicit_bib_count), None);
            if let Some(style) = optional_group(node) {
                let style = chars_of(style);
                if !style.trim().is_empty() {
                    self.bib_scopes[self.active_bib_scope.unwrap()].style = style;
                }
            }
            out.extend(self.blocks(nodelist));
            self.active_bib_scope = previous;
            return;
        }
        if base == "subequations" {
            // An initial label belongs to the parent; labels following a
            // display belong to that display, exactly as outside the group.
            let label = self.label_target(None);
            let parent_target = self.labelable;
            let blocks = self.blocks(nodelist);
            self.labelable = parent_target;
            out.push(Block::EquationGroup(EquationGroup { label, blocks }));
            return;
        }
        if name == "widetext" {
            out.push(Block::LayoutRegion(LayoutRegion {
                blocks: self.blocks(nodelist),
                source_environment: name.into(),
                columns: 1,
            }));
            return;
        }
        if is_math_env(base) {
            let numbered = !is_unnumbered_math_env(base) && !starred;
            let b = self.math_block(&verbatim_inner(node), base, numbered);
            out.push(b);
            return;
        }
        if matches!(base, "itemize" | "enumerate" | "description") {
            let l = self.list(node, base == "enumerate", base == "description");
            out.push(l);
            return;
        }
        if matches!(
            base,
            "figure" | "wrapfigure" | "sidewaysfigure" | "marginfigure" | "teaserfigure"
        ) {
            if base == "marginfigure" {
                self.report.warn(
                    name,
                    "margin figure placement degraded to a body figure; side-margin positioning and optional vertical offset are not preserved",
                );
            }
            if base == "teaserfigure" && self.acm_sigconf.is_some() && !self.title_done {
                let mut figures = Vec::new();
                self.figure(node, &mut figures, true);
                self.acm_teasers.extend(figures);
            } else {
                self.figure(node, out, starred || base == "teaserfigure");
            }
            return;
        }
        if matches!(
            base,
            "table" | "wraptable" | "sidewaystable" | "threeparttable" | "margintable"
        ) {
            if base == "margintable" {
                self.report.warn(
                    name,
                    "margin table placement degraded to a body table; side-margin positioning and optional vertical offset are not preserved",
                );
            }
            self.table_float(node, out, starred || base == "sidewaystable");
            return;
        }
        if is_tabular_env(base) {
            let t = self.tabular(node);
            out.push(t);
            return;
        }
        if base == "tcolorbox" || self.tcb_envs.contains_key(base) {
            let q = self.tcolorbox_quote(node, base);
            out.push(q);
            return;
        }
        if matches!(
            base,
            "quote"
                | "quotation"
                | "verse"
                | "displayquote"
                | "displaycquote"
                | "framed"
                | "shaded"
                | "mdframed"
                | "tcolorbox"
                | "boxedminipage"
                | "leftbar"
        ) || self.box_envs.contains(base)
        {
            let (bg, line) = self.box_styles.get(base).cloned().unwrap_or((None, None));
            let shade = bg
                .filter(|s| !s.is_empty())
                .and_then(|b| self.colors.resolve(&b, None));
            let border = line
                .filter(|s| !s.is_empty())
                .and_then(|l| self.colors.resolve(&l, None));
            let blocks = self.blocks(nodelist);
            out.push(Block::Quote(Quote {
                blocks,
                shade,
                border,
                title: None,
                title_shade: None,
            }));
            return;
        }
        if matches!(base, "verbatim" | "lstlisting" | "minted") {
            let mut block = CodeBlock {
                text: verbatim_inner(node),
                lang: None,
                plain_verbatim: (base == "verbatim" && self.acm_sigconf.is_some()).then_some(true),
                ..Default::default()
            };
            if let Some((label, caption, numbered)) = self.pending_listing.take() {
                block.label = label;
                block.caption = caption;
                block.caption_numbered = numbered;
            }
            out.push(Block::CodeBlock(block));
            return;
        }
        if base == "listing" {
            // minted's float: code + \caption + \label
            self.listing_float(node, out);
            return;
        }
        if base == "abstract" {
            if self.doc_class == "thuthesis" {
                if let Some(reason) = self.thuthesis_abstract_warning.take() {
                    self.report.warn("thuthesis-abstract-semantics", format!(
                        "{reason}; preserving each source abstract block without guessing its title or pagination"
                    ));
                }
                let blocks = self.thuthesis_abstract_blocks(nodelist, starred);
                out.push(Block::AbstractSection(AbstractSection {
                    source_environment: if starred { "abstract*" } else { "abstract" }.into(),
                    title: self
                        .thuthesis_abstract_semantics
                        .then(|| vec![Inline::text(if starred { "Abstract" } else { "摘 要" })]),
                    blocks,
                    page_break_before: self.thuthesis_abstract_semantics,
                }));
            } else if name == "abstract"
                && self.article_twocolumn_abstract
                && self.article_columns == 2
            {
                let blocks = self.blocks(nodelist);
                out.push(Block::AbstractSection(AbstractSection {
                    source_environment: "abstract".into(),
                    title: Some(vec![Inline::text("Abstract")]),
                    blocks,
                    page_break_before: false,
                }));
            } else {
                let blocks = self.blocks(nodelist);
                self.meta
                    .abstract_
                    .get_or_insert_with(Vec::new)
                    .extend(blocks);
            }
            return;
        }
        if matches!(base, "center" | "flushleft" | "flushright" | "minipage")
            && has_captionof(nodelist, "figure")
        {
            // a non-floating figure: \includegraphics + \captionof{figure}{…}
            self.figure(node, out, false);
            return;
        }
        if matches!(base, "center" | "flushleft" | "flushright") {
            let align = match base {
                "center" => "center",
                "flushleft" => "left",
                _ => "right",
            };
            for mut blk in self.blocks(nodelist) {
                if let Block::Paragraph(p) = &mut blk {
                    if p.align.is_none() {
                        p.align = Some(align.into());
                    }
                }
                out.push(blk);
            }
            return;
        }
        if matches!(base, "document" | "minipage" | "tcbraster") {
            let blocks = self.blocks(nodelist);
            out.extend(blocks);
            return;
        }
        if base == "thebibliography" {
            let b = self.thebibliography(node);
            out.push(b);
            return;
        }
        if self.theorem_envs.contains_key(base) || base == "proof" {
            let t = self.theorem(node, base, starred);
            out.push(t);
            return;
        }
        if base == "algorithm" || base == "algorithm2e" {
            let a = self.algorithm(node);
            out.push(a);
            return;
        }
        if OPAQUE_ENVS.contains(&base) {
            // graphics we cannot translate -> placeholder + warning
            self.report
                .warn(name, format!("{name} kept as a graphics placeholder"));
            out.push(Block::Figure(Figure {
                image: None,
                source: node.latex_verbatim().to_string(),
                ..Figure::default()
            }));
            return;
        }
        // A custom wrapper that contains \item is a list
        if nodelist.iter().any(|c| c.macroname() == Some("item")) {
            let ordered =
                base.contains("enum") || base.contains("ordered") || base.contains("number");
            self.report.info(
                name,
                format!("custom list environment {name}: rendered as a list"),
            );
            let l = self.list(node, ordered, false);
            out.push(l);
            return;
        }
        if is_transparent_env(base) {
            let blocks = self.blocks(nodelist);
            out.extend(blocks);
            return;
        }
        if is_dropped_env(base) {
            return;
        }
        if matches!(base, "IEEEbiography" | "IEEEbiographynophoto") {
            // \begin{IEEEbiography}[photo]{Name} text -> a bold run-in name
            let name_group: Option<Vec<Node>> = argnlist(node)
                .iter()
                .flatten()
                .rfind(|a| matches!(group_parts(a), Some((_, d)) if d.0 == "{"))
                .map(|a| a.nodelist().unwrap_or(&[]).to_vec());
            let mut body = self.blocks(nodelist);
            if let Some(g) = name_group {
                let lead = vec![
                    Inline::Emphasis(Emphasis {
                        inlines: self.inlines(&g),
                        kind: "bold".into(),
                    }),
                    Inline::text(" "),
                ];
                match body.first_mut() {
                    Some(Block::Paragraph(p)) => {
                        p.inlines.splice(0..0, lead);
                    }
                    _ => body.insert(
                        0,
                        Block::Paragraph(Paragraph {
                            inlines: lead,
                            align: None,
                            indent: None,
                        }),
                    ),
                }
            }
            out.extend(body);
            return;
        }
        if let Some(title) = ack_heading(base) {
            out.push(Block::Heading(Heading {
                level: 1,
                inlines: vec![Inline::text(title)],
                numbered: false,
                ..Default::default()
            }));
            let blocks = self.blocks(nodelist);
            out.extend(blocks);
            return;
        }
        if matches!(base, "IEEEkeywords" | "keyword" | "keywords") {
            // IEEEtran / elsarticle keyword blocks (elsarticle separates with \sep)
            let mut parts: Vec<Vec<Node>> = vec![Vec::new()];
            for n in nodelist {
                if n.macroname() == Some("sep") {
                    parts.push(Vec::new());
                } else if let Some(last) = parts.last_mut() {
                    last.push(n.clone());
                }
            }
            let mut keywords = Vec::new();
            for part in &parts {
                let inl = clean_inlines(self.inlines(part), true);
                if inl.is_empty() {
                    continue;
                }
                if !keywords.is_empty() {
                    keywords.push(Inline::text("; "));
                }
                keywords.extend(inl);
            }
            self.meta.keywords = Some(clean_inlines(keywords, true)).filter(|k| !k.is_empty());
            return;
        }
        // Otherwise treat the unknown environment as a transparent wrapper
        if name == "resume" && self.doc_class == "thuthesis" && self.thuthesis_pages.is_some() {
            // The complete audited class starts resume with \thu@chapter*.
            // Its break belongs here, not to the preceding statement command.
            out.push(Block::PageBreak(tex2word_ir::PageBreak {
                kind: "newpage".into(),
            }));
            self.report.warn(name,
                "audited thuthesis resume starts on a new page; its class-generated heading and formatting remain unsupported, and its body is treated as transparent");
        } else {
            self.report.warn(
                name,
                format!("unknown environment {name}: treated as transparent"),
            );
        }
        let blocks = self.blocks(nodelist);
        out.extend(blocks);
    }

    fn theorem(&mut self, node: &Node, base: &str, starred: bool) -> Block {
        let is_proof = base == "proof";
        let display = if is_proof {
            "Proof".to_string()
        } else {
            self.theorem_envs
                .get(base)
                .cloned()
                .unwrap_or_else(|| pystr::capitalize(base))
        };
        let title = self.env_optional_title(node);
        // proof is unnumbered; so are starred uses and \newtheorem* envs
        let unnumbered = is_proof || starred || self.unnumbered_theorems.contains(base);
        // a shared-counter env numbers against the counter it shares
        let counter = if unnumbered {
            None
        } else {
            Some(
                self.theorem_counters
                    .get(base)
                    .cloned()
                    .unwrap_or_else(|| display.clone()),
            )
        };
        // become the label target *before* parsing the body
        let within = if counter.is_some() {
            self.theorem_within.get(base).cloned()
        } else {
            None
        };
        let label = self.label_target(None);
        let blocks = self.blocks(node.nodelist().unwrap_or(&[]));
        Block::Theorem(Theorem {
            kind: display,
            blocks,
            title,
            label,
            counter,
            within,
        })
    }

    fn algorithm(&mut self, node: &Node) -> Block {
        let nodelist = node.nodelist().unwrap_or(&[]);
        let mut caption: Option<Vec<Inline>> = None;
        let mut label: Option<String> = None;
        for child in walk_macros(nodelist) {
            match child.macroname() {
                Some("caption") => caption = Some(self.inlines(&group_nodes(child))),
                Some("label") => label = Some(chars_of(&group_nodes(child))),
                _ => {}
            }
        }
        let lines: Vec<AlgLine> =
            crate::algorithms::parse_algorithm_body(nodelist, &mut |ns| self.inlines(ns));
        let label = self.label_target(label);
        Block::Algorithm(Algorithm {
            lines,
            caption,
            label,
            numbered: true,
        })
    }

    /// `\citep[pre][post]{key}` locators (`_cite_locators`): one optional
    /// argument is the post-note, two are (pre, post).
    fn cite_locators(&mut self, node: &Node) -> (Option<String>, Option<String>) {
        let groups: Vec<Vec<Node>> = argnlist(node)
            .iter()
            .flatten()
            .filter_map(group_parts)
            .filter(|(_, d)| d.0 == "[" && d.1 == "]")
            .map(|(n, _)| n.to_vec())
            .collect();
        // rendered, not raw: p.~3 -> "p. 3", \S~2 -> "§ 2"
        let opts: Vec<String> = groups
            .iter()
            .map(|g| {
                let inl = self.inlines(g);
                flat_text(&inl)
            })
            .collect();
        let nonempty = |s: &String| (!s.is_empty()).then(|| s.clone());
        match opts.len() {
            0 => (None, None),
            1 => (None, nonempty(&opts[0])),
            _ => (nonempty(&opts[0]), nonempty(&opts[1])),
        }
    }

    fn env_optional_title(&mut self, node: &Node) -> Option<Vec<Inline>> {
        if let Some(Some(opt)) = argnlist(node).first() {
            if let Some((list, _)) = group_parts(opt) {
                if !list.is_empty() {
                    return Some(self.inlines(list));
                }
            }
        }
        None
    }

    /// Parse a `thebibliography` env's `\bibitem` entries into CSL items.
    fn thebibliography(&mut self, node: &Node) -> Block {
        let mut key: Option<String> = None;
        let mut buf: Vec<Node> = Vec::new();
        let mut order: i64 = 0;
        let flush_item = |b: &mut Self,
                          key: &Option<String>,
                          buf: &mut Vec<Node>,
                          order: &mut i64| {
            if let Some(k) = key {
                let inl = b.inlines(buf);
                let text = tex2word_bib::render::formatted_inlines_text(&inl)
                    .map(|text| pystr::collapse_ws(&text))
                    .unwrap_or_else(|| inlines_to_text_with(&inl, &|i| b.footmark_content(i)));
                *order += 1;
                let mut fields = Dict::new();
                fields.insert("note", Value::Str(text));
                fields.insert("_order", Value::Int(*order));
                let mut item = CSLItem {
                    id: k.clone(),
                    item_type: "document".into(),
                    csl_fields: fields,
                    ..CSLItem::default()
                };
                let formatted = super::bibliography::keep_formatted(inl, &item, false);
                if formatted.is_none() {
                    b.report.warn(r"\bibliography", format!(
                            "entry '{k}': native inline formatting could not be preserved safely; the authoritative plain reference was retained",
                        ));
                }
                item.formatted_inlines = formatted.filter(|inlines| {
                    inlines
                        .iter()
                        .any(|inline| !matches!(inline, Inline::Text(_)))
                });
                if let Some(index) = b.active_bib_scope {
                    b.bib_scopes[index].inline_items.insert(k.clone(), item);
                } else {
                    b.thebib_items.insert(k.clone(), item);
                }
            }
            buf.clear();
        };
        for child in node.nodelist().unwrap_or(&[]) {
            if child.macroname() == Some("bibitem") {
                flush_item(self, &key, &mut buf, &mut order);
                key = Some(chars_of(&group_nodes(child)));
            } else if key.is_some() {
                buf.push(child.clone());
            }
        }
        flush_item(self, &key, &mut buf, &mut order);
        self.bibliography_placeholder(None)
    }

    pub(crate) fn list(&mut self, node: &Node, ordered: bool, description: bool) -> Block {
        let mut items: Vec<ListItem> = Vec::new();
        let mut current: Vec<Node> = Vec::new();
        let mut term: Option<Vec<Inline>> = None;
        let mut started = false;
        let flush_item = |b: &mut Self,
                          items: &mut Vec<ListItem>,
                          current: &mut Vec<Node>,
                          term: &mut Option<Vec<Inline>>| {
            // become the label target before parsing the body
            let label = b.label_target(None);
            let blocks = b.blocks(current);
            items.push(ListItem {
                blocks,
                term: term.take(),
                label,
            });
            current.clear();
        };
        for child in node.nodelist().unwrap_or(&[]) {
            if child.macroname() == Some("item") {
                if started {
                    flush_item(self, &mut items, &mut current, &mut term);
                }
                started = true;
                term = self.item_term(child);
            } else if started {
                current.push(child.clone());
            } else {
                // Declarations before the first item belong to the list's
                // environment scope, not to a separate synthetic item.
                self.siunitx_ranges.observe(child);
            }
            // Other content before the first \item is discarded
        }
        if started {
            flush_item(self, &mut items, &mut current, &mut term);
        }
        Block::ItemList(ItemList {
            ordered,
            items,
            description,
            start: if ordered { list_start(node) } else { 1 },
        })
    }

    /// Extract the optional `\item[term]` label (description lists).
    fn item_term(&mut self, node: &Node) -> Option<Vec<Inline>> {
        for arg in argnlist(node).iter().flatten() {
            if let Some((list, d)) = group_parts(arg) {
                if d.0 == "[" && d.1 == "]" {
                    let inl = self.inlines(list);
                    return Some(clean_inlines(inl, true));
                }
            }
        }
        None
    }

    /// An inline native body block does not implement a TeX float queue.
    /// Read the request from the parsed optional argument, rather than
    /// silently treating different placement requests as equivalent layout.
    fn warn_float_placement(&mut self, node: &Node, top_table_candidate: bool) {
        let Some(environment @ ("figure" | "figure*" | "table" | "table*")) =
            node.environmentname()
        else {
            return;
        };
        let request = optional_group(node)
            .map(|nodes| format!("[{}]", latex_of(nodes)))
            .unwrap_or_else(|| " (class/package default placement)".into());
        let handling = if top_table_candidate {
            "a root-flow table[t] request is retained and scheduled only as the first table in a titled two-column document with an abstract and non-section-relative table numbering; other float queue placement is not evaluated"
        } else if environment.ends_with('*') {
            "document-body spanning floats are deferred in source order only when a later root-flow clearpage exists; otherwise they retain source order; exact [t]/[b] placement and nested float scheduling are not evaluated"
        } else {
            "placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated"
        };
        self.report.warn(
            "float-placement",
            format!("{environment}{request}: {handling}"),
        );
    }

    fn figure(&mut self, node: &Node, out: &mut Vec<Block>, spanning: bool) {
        self.warn_float_placement(node, false);
        let nodelist = node.nodelist().unwrap_or(&[]);
        let mut fig = Figure {
            image: None,
            source: node.latex_verbatim().to_string(),
            spanning,
            ..Figure::default()
        };
        // panels: one entry per top-level \includegraphics (plus a possible
        // leading caption-only entry)
        let mut panels: Vec<Panel> = Vec::new();
        self.collect_figure_parts(nodelist, &mut fig, Some(&mut panels));
        // ACM's Description is accessibility metadata for the whole float,
        // not caption prose. Keep it on every represented graphic even when
        // the command precedes includegraphics or the float has panels.
        if let Some(description) = self.figure_description(nodelist) {
            if let Some(image) = &mut fig.image {
                image.alt = description.clone();
            }
            for image in panels.iter_mut().filter_map(|panel| panel.image.as_mut()) {
                image.alt = description.clone();
            }
            for image in fig
                .subfigures
                .iter_mut()
                .filter_map(|sub| sub.image.as_mut())
            {
                // A subfigure's own Description takes precedence.
                if image.alt == image.path {
                    image.alt = description.clone();
                }
            }
            if fig.image.is_none() && fig.subfigures.iter().all(|sub| sub.image.is_none()) {
                self.report.warn(
                    "Description",
                    "figure description has no native image target; preserved in figure source/body instead of image alternative text",
                );
            }
        }
        if has_opaque_env(&fig.source) && fig.subfigures.is_empty() {
            // Saveboxes and local drawing-command definitions may contain
            // includegraphics too. They are inputs to the drawing, not
            // independent figure panels; keep the whole source for TeX.
            fig.image = None;
            panels.clear();
        }
        let img_panels = panels.iter().filter(|p| p.image.is_some()).count();
        if !fig.subfigures.is_empty() || img_panels <= 1 {
            if fig.image.is_none() && fig.subfigures.is_empty() && !has_opaque_env(&fig.source) {
                // no graphic and no drawing env: the figure *is* its body
                fig.blocks = self.figure_body_blocks(nodelist);
            }
            if fig.image.is_none() && fig.subfigures.is_empty() && fig.blocks.is_empty() {
                if has_opaque_env(&fig.source) {
                    // a drawing: the writer compiles it, and warns (with the
                    // reason) only when it cannot
                    self.report.info("figure", "figure drawn with TikZ/PGF");
                } else {
                    self.report
                        .warn("figure", "figure without convertible graphics");
                }
            }
            fig.label = self.label_target(fig.label.take());
            out.push(Block::Figure(fig));
            return;
        }
        // Several \includegraphics in one figure: one numbered figure per
        // image+caption panel (each with its own \label)
        for p in panels {
            if p.image.is_none() && p.caption.is_none() {
                continue;
            }
            out.push(Block::Figure(Figure {
                image: p.image,
                source: String::new(),
                spanning,
                caption: p.caption,
                label: p.label,
                caption_numbered: p.numbered,
                ..Figure::default()
            }));
        }
        self.labelable = None; // a trailing \label would be ambiguous across panels
    }

    /// Parse a graphic-less figure body into blocks (caption suppressed,
    /// label target detached, layout-only paragraphs dropped).
    fn figure_body_blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let (prev_flag, prev_target) = (self.in_figure_body, self.labelable);
        self.in_figure_body = true;
        self.labelable = None;
        let mut blocks: Vec<Block> = Vec::new();
        let mut segment: Vec<Node> = Vec::new();
        let n = nodes.len();
        let mut i = 0;
        while i < n {
            if is_minipage(&nodes[i]) {
                // a run of sibling minipages (joined only by \hfill & co.)
                // sits side by side in LaTeX -> one borderless layout row
                let mut run = vec![&nodes[i]];
                let mut k = i + 1;
                let mut last = i;
                while k < n && (is_minipage(&nodes[k]) || is_layout_glue(&nodes[k])) {
                    if is_minipage(&nodes[k]) {
                        run.push(&nodes[k]);
                        last = k;
                    }
                    k += 1;
                }
                if run.len() >= 2 {
                    let seg_blocks = self.blocks(&segment);
                    blocks.extend(seg_blocks);
                    segment.clear();
                    let row = self.minipage_row(&run);
                    blocks.push(row);
                    i = last + 1;
                    continue;
                }
            }
            segment.push(nodes[i].clone());
            i += 1;
        }
        let seg_blocks = self.blocks(&segment);
        blocks.extend(seg_blocks);
        self.in_figure_body = prev_flag;
        self.labelable = prev_target;
        blocks.retain(|b| !is_blank_paragraph(b));
        blocks
    }

    /// Side-by-side minipages -> a one-row borderless layout table.
    fn minipage_row(&mut self, minipages: &[&Node]) -> Block {
        let mut cells = Vec::new();
        for mp in minipages {
            let mut blocks = self.blocks(mp.nodelist().unwrap_or(&[]));
            blocks.retain(|b| !is_blank_paragraph(b));
            cells.push(TableCell {
                blocks,
                ..TableCell::default()
            });
        }
        let n = cells.len();
        Block::Table(Table {
            rows: vec![TableRow {
                cells,
                ..TableRow::default()
            }],
            colspec: vec!["left".to_string(); n],
            layout: true,
            ..Table::default()
        })
    }

    /// A `tcolorbox` (or a `\newtcolorbox` env) -> a coloured callout.
    fn tcolorbox_quote(&mut self, node: &Node, base: &str) -> Block {
        let mut texts: Vec<String> = Vec::new();
        if let Some(env) = self.tcb_envs.get(base).cloned() {
            let mut opts = env.opts.clone();
            for (k, arg) in env_arg_texts(node, &env).iter().enumerate() {
                opts = opts.replace(&format!("#{}", k + 1), arg);
            }
            texts.push(opts);
        }
        if base == "tcolorbox" {
            texts.push(graphics_option_text(node));
        }
        let eff = self.tcb_resolve(&texts);
        let colour = |b: &Self, key: &str, default: &str| -> Option<String> {
            let spec = eff
                .get(key)
                .filter(|s| !s.is_empty())
                .map_or(default, String::as_str);
            b.colors.resolve(spec, None)
        };
        let shade = colour(self, "colback", "black!5!white");
        let mut border = colour(self, "colframe", "black!75!white");
        if length_to_emu(eff.get("boxrule").map_or("1pt", String::as_str)) == Some(0.0) {
            border = shade.clone(); // boxrule=0pt: no visible frame
        }
        let mut title = None;
        let mut title_shade = None;
        if let Some(t) = eff.get("title").filter(|t| !t.is_empty()).cloned() {
            let mut inl = self.fragment_inlines(&t);
            if eff
                .get("fonttitle")
                .is_some_and(|f| f.contains("\\bfseries"))
            {
                inl = vec![Inline::Emphasis(Emphasis {
                    inlines: inl,
                    kind: "bold".into(),
                })];
            }
            title = Some(vec![Inline::Colored(Colored {
                inlines: inl,
                fg: colour(self, "coltitle", "white"),
                bg: None,
            })]);
            let frame = eff
                .get("colframe")
                .filter(|s| !s.is_empty())
                .map_or("black!75!white", String::as_str);
            title_shade = colour(self, "colbacktitle", frame);
        }
        let blocks = self.blocks(node.nodelist().unwrap_or(&[]));
        Block::Quote(Quote {
            blocks,
            shade,
            border,
            title,
            title_shade,
        })
    }

    fn tcb_resolve(&self, texts: &[String]) -> HashMap<String, String> {
        let mut eff = HashMap::new();
        fn apply(b: &Builder, raw: &str, depth: usize, eff: &mut HashMap<String, String>) {
            if depth > 8 {
                return; // guard against self-referencing styles
            }
            for (key, val) in kv_list(raw) {
                match val {
                    None => {
                        if let Some(style) = b.tcb_styles.get(&key) {
                            apply(b, style, depth + 1, eff);
                        }
                    }
                    Some(v) if is_tcb_key(&key) => {
                        eff.insert(key, strip_braces(&v));
                    }
                    Some(_) => {}
                }
            }
        }
        for t in texts {
            if !t.is_empty() {
                apply(self, t, 0, &mut eff);
            }
        }
        eff
    }

    /// Parse a LaTeX fragment (e.g. a box title) into inlines.
    pub fn fragment_inlines(&mut self, latex: &str) -> Vec<Inline> {
        let ctx = self
            .ctx
            .clone()
            .unwrap_or_else(|| Arc::new(ContextDb::default_db()));
        let walker = LatexWalker::new(latex, ctx);
        match walker.get_latex_nodes(0, &Stop::default(), &ParsingState::default()) {
            Ok((nodes, _, _)) => {
                let inl = self.inlines(&nodes);
                clean_inlines(inl, true)
            }
            // never let a title abort the conversion
            Err(_) => vec![Inline::text(latex)],
        }
    }

    /// A float-wide ACM Description, excluding nested subfigures and drawings.
    fn figure_description(&mut self, nodes: &[Node]) -> Option<String> {
        fn description_text(inlines: &[Inline]) -> String {
            let mut text = String::new();
            for inline in inlines {
                match inline {
                    Inline::Text(node) => text.push_str(&node.value),
                    Inline::Math(node) => text.push_str(&node.latex),
                    Inline::RawInline(node) => text.push_str(&node.latex),
                    Inline::Ref(node) => text.push_str(&format!("\\ref{{{}}}", node.key)),
                    Inline::Cite(node) => text.push_str(
                        &node
                            .rendered
                            .clone()
                            .unwrap_or_else(|| format!("\\cite{{{}}}", node.keys.join(","))),
                    ),
                    Inline::LineBreak(_) => text.push(' '),
                    _ => {
                        if let Some(children) = inline.inlines() {
                            text.push_str(&description_text(children));
                        }
                    }
                }
            }
            pystr::collapse_ws(&text)
        }
        let mut descriptions = Vec::new();
        for node in nodes {
            match &node.kind {
                NodeKind::Macro { macroname, .. } if macroname == "Description" => {
                    let inlines = self.inlines(&group_nodes(node));
                    descriptions.push(description_text(&inlines));
                }
                NodeKind::Group { nodelist, .. } => {
                    if let Some(description) = self.figure_description(nodelist) {
                        descriptions.push(description);
                    }
                }
                NodeKind::Environment {
                    environmentname,
                    nodelist,
                    ..
                } if environmentname.trim_end_matches('*') != "subfigure"
                    && !OPAQUE_ENVS.contains(&environmentname.trim_end_matches('*')) =>
                {
                    if let Some(description) = self.figure_description(nodelist) {
                        descriptions.push(description);
                    }
                }
                _ => {}
            }
        }
        (!descriptions.is_empty())
            .then(|| descriptions.join(" "))
            .filter(|text| !text.is_empty())
    }

    /// Walk a figure body, pulling out the parent image/caption/label and any
    /// subfigures; top-level parts are also recorded into `panels`.
    fn collect_figure_parts(
        &mut self,
        nodes: &[Node],
        fig: &mut Figure,
        mut panels: Option<&mut Vec<Panel>>,
    ) {
        for child in nodes {
            match &child.kind {
                NodeKind::Environment {
                    environmentname,
                    nodelist,
                    ..
                } => {
                    if environmentname.trim_end_matches('*') == "subfigure" {
                        let s = self.subfigure_from_env(child);
                        fig.subfigures.push(s);
                    } else if OPAQUE_ENVS.contains(&environmentname.trim_end_matches('*')) {
                        // a drawing's own macros are not the figure's: TikZ's
                        // \foreach \label/\value in {...} must not become its label
                        continue;
                    } else {
                        self.collect_figure_parts(nodelist, fig, panels.as_deref_mut());
                    }
                }
                NodeKind::Group { nodelist, .. } => {
                    self.collect_figure_parts(nodelist, fig, panels.as_deref_mut());
                }
                NodeKind::Macro { macroname, .. } => match macroname.as_str() {
                    "texTwoWordDrawingSource" => {
                        if let Some(source) =
                            self.drawing_sources.get(&chars_of(&group_nodes(child)))
                        {
                            fig.source = source.clone();
                        }
                    }
                    "subfloat" | "subfigure" => {
                        let s = self.subfigure_from_macro(child);
                        fig.subfigures.push(s);
                    }
                    "subcaptionbox" => {
                        let s = self.subfigure_from_captionbox(child);
                        fig.subfigures.push(s);
                    }
                    "includegraphics" => {
                        let img = make_image(child);
                        fig.image = Some(img.clone());
                        if let Some(p) = panels.as_deref_mut() {
                            p.push(Panel {
                                image: Some(img),
                                caption: None,
                                label: None,
                                numbered: true,
                            });
                        }
                    }
                    "caption" | "captionof" => {
                        let cap = self.inlines(&group_nodes(child));
                        let numbered = !has_star(child);
                        fig.caption = Some(cap.clone());
                        fig.caption_numbered = numbered;
                        if let Some(p) = panels.as_deref_mut() {
                            match p.last_mut() {
                                Some(last) if last.caption.is_none() => {
                                    last.caption = Some(cap);
                                    last.numbered = numbered;
                                }
                                _ => p.push(Panel {
                                    image: None,
                                    caption: Some(cap),
                                    label: None,
                                    numbered,
                                }),
                            }
                        }
                    }
                    "label" => {
                        let lab = chars_of(&group_nodes(child));
                        if fig.label.is_none() {
                            fig.label = Some(lab.clone());
                        }
                        if let Some(last) = panels.as_deref_mut().and_then(|p| p.last_mut()) {
                            last.label = Some(lab);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn subfigure_from_env(&mut self, node: &Node) -> SubFigure {
        let mut sub = SubFigure::default();
        for child in walk_macros(node.nodelist().unwrap_or(&[])) {
            match child.macroname() {
                Some("includegraphics") => sub.image = Some(make_image(child)),
                Some("caption") => sub.caption = Some(self.inlines(&group_nodes(child))),
                Some("label") => sub.label = Some(chars_of(&group_nodes(child))),
                _ => {}
            }
        }
        if let (Some(image), Some(description)) = (
            sub.image.as_mut(),
            self.figure_description(node.nodelist().unwrap_or(&[])),
        ) {
            image.alt = description;
        }
        sub
    }

    fn subfigure_from_macro(&mut self, node: &Node) -> SubFigure {
        // \subfloat[caption]{content}; content holds the \includegraphics
        let groups: Vec<&[Node]> = argnlist(node)
            .iter()
            .flatten()
            .filter_map(group_parts)
            .map(|(n, _)| n)
            .collect();
        let caption = self.env_optional_title(node);
        let mut sub = SubFigure {
            image: None,
            caption,
            label: None,
        };
        // \subfloat[Caption\label{fig:a}]{...}: the label sits in the caption
        for a in argnlist(node).iter().flatten() {
            if is_bracket_group(a) {
                for child in walk_macros(a.nodelist().unwrap_or(&[])) {
                    if child.macroname() == Some("label") {
                        sub.label = Some(chars_of(&group_nodes(child)));
                    }
                }
            }
        }
        if let Some(last) = groups.last() {
            for child in walk_macros(last) {
                match child.macroname() {
                    Some("includegraphics") => sub.image = Some(make_image(child)),
                    Some("label") => sub.label = Some(chars_of(&group_nodes(child))),
                    _ => {}
                }
            }
        }
        sub
    }

    fn subfigure_from_captionbox(&mut self, node: &Node) -> SubFigure {
        // \subcaptionbox[short]{caption}[width][inner-pos]{content}.
        // The two mandatory groups own the caption and image respectively;
        // the optional layout arguments are not part of either caption.
        let mandatory: Vec<&[Node]> = argnlist(node)
            .iter()
            .flatten()
            .filter_map(group_parts)
            .filter(|(_, delimiters)| delimiters.0 == "{")
            .map(|(nodes, _)| nodes)
            .collect();
        let saved_target = self.labelable;
        let mut sub = SubFigure {
            label: self.label_target(None),
            ..SubFigure::default()
        };
        if let Some(caption) = mandatory.first() {
            sub.caption = Some(self.inlines(caption));
        }
        if let Some(content) = mandatory.get(1) {
            for child in walk_macros(content) {
                match child.macroname() {
                    Some("includegraphics") => sub.image = Some(make_image(child)),
                    Some("label") => self.set_label(&chars_of(&group_nodes(child))),
                    _ => {}
                }
            }
            if let (Some(image), Some(description)) =
                (sub.image.as_mut(), self.figure_description(content))
            {
                image.alt = description;
            }
        }
        self.labelable = saved_target;
        if has_star(node) {
            self.report.warn(
                "subcaptionbox*",
                "unnumbered subcaptionbox is rendered with a native lettered subcaption; unnumbered caption formatting is not preserved",
            );
        }
        sub
    }

    fn table_float(&mut self, node: &Node, out: &mut Vec<Block>, spanning: bool) {
        // Pull the float's own caption/label, then process the rest as blocks --
        // which descends \resizebox/\scalebox and minipage so nested tabulars (a
        // grid of sub-tables) survive instead of being dumped as raw LaTeX.
        let panels: Vec<&Node> = node
            .nodelist()
            .unwrap_or(&[])
            .iter()
            .filter(|n| {
                matches!(n.environmentname(), Some("minipage" | "subtable"))
                    && has_caption(n.nodelist().unwrap_or(&[]))
            })
            .collect();
        if panels.len() >= 2 {
            self.warn_float_placement(node, false);
            self.table_panels(node, &panels, out, spanning);
            return;
        }
        let mut caption: Option<Vec<Inline>> = None;
        let mut caption_numbered = true;
        let mut label: Option<String> = None;
        let mut content: Vec<Node> = Vec::new();
        let mut font_size = None;
        let mut table_alignment = None;
        let mut table_alignments = Vec::new();
        for child in &unwrap_table_layout(node.nodelist().unwrap_or(&[])) {
            if let Some(size) = child.macroname().and_then(font_size_hp) {
                font_size = Some(size);
                continue;
            }
            match child.macroname() {
                Some("centering") => table_alignment = Some("center".to_string()),
                Some("raggedright") => table_alignment = Some("left".to_string()),
                Some("raggedleft") => table_alignment = Some("right".to_string()),
                _ => {}
            }
            if child.environmentname().is_some_and(is_tabular_env) {
                table_alignments.push(table_alignment.clone());
            }
            match child.macroname() {
                Some("caption") => {
                    caption = Some(self.inlines(&group_nodes(child)));
                    caption_numbered = !has_star(child);
                }
                // \captionof{table}{...} inside the float (e.g. in a rotated
                // minipage) is the float's caption
                Some("captionof")
                    if caption.is_none() && has_captionof(std::slice::from_ref(child), "table") =>
                {
                    caption = Some(self.inlines(&group_nodes(child)));
                    caption_numbered = !has_star(child);
                }
                Some("label") => {
                    let lab = chars_of(&group_nodes(child));
                    match &label {
                        None => label = Some(lab),
                        Some(cur) if !lab.is_empty() && &lab != cur => {
                            let cur = cur.clone();
                            self.label_aliases.set_default(lab, cur);
                        }
                        Some(_) => {}
                    }
                }
                _ => content.push(child.clone()),
            }
        }
        let mut sub_blocks = self.blocks(&content);
        // Only directly observed tabulars can inherit the float's current
        // declaration. A later centering command must not retroactively move
        // an earlier table, and nested unsupported wrappers are not guessed.
        if sub_blocks
            .iter()
            .filter(|block| matches!(block, Block::Table(_)))
            .count()
            == table_alignments.len()
        {
            let mut alignments = table_alignments.into_iter();
            for block in &mut sub_blocks {
                if let Block::Table(table) = block {
                    table.align = alignments.next().flatten();
                }
            }
        }
        if let Some(half_points) = font_size {
            for block in &mut sub_blocks {
                if let Block::Table(table) = block {
                    apply_table_font_size(table, half_points);
                }
            }
        }
        let requested_top = node.environmentname() == Some("table")
            && optional_group(node).is_some_and(|nodes| latex_of(nodes).trim() == "t");
        let top_table_candidate = self.block_nesting == 1
            && requested_top
            && sub_blocks.len() == 1
            && matches!(sub_blocks.first(), Some(Block::Table(_)));
        self.warn_float_placement(node, top_table_candidate);
        let Some(first) = sub_blocks.iter().position(|b| matches!(b, Block::Table(_))) else {
            self.report.warn("table", "table float without tabular");
            out.push(Block::RawPassthrough(RawPassthrough {
                latex: node.latex_verbatim().to_string(),
                reason: "table without tabular".into(),
            }));
            return;
        };
        // attach the float caption/label to the first table (for \ref)
        let slot = self.label_target(label);
        if let Block::Table(t) = &mut sub_blocks[first] {
            t.caption = caption;
            t.caption_numbered = caption_numbered;
            t.label = slot;
            t.spanning = spanning;
            if top_table_candidate {
                t.float_placement = Some("t".into());
            }
        }
        out.extend(sub_blocks);
    }

    /// minted's `listing` float: its caption and label go to the code.
    fn listing_float(&mut self, node: &Node, out: &mut Vec<Block>) {
        let mut caption: Option<Vec<Inline>> = None;
        let mut numbered = true;
        let mut label: Option<String> = None;
        let mut content: Vec<Node> = Vec::new();
        for child in node.nodelist().unwrap_or(&[]) {
            match child.macroname() {
                Some("caption") => {
                    caption = Some(self.inlines(&group_nodes(child)));
                    numbered = !has_star(child);
                }
                Some("label") => {
                    let lab = chars_of(&group_nodes(child));
                    if label.as_deref().is_none_or(str::is_empty) {
                        label = Some(lab);
                    }
                }
                _ => content.push(child.clone()),
            }
        }
        let mut blocks = self.blocks(&content);
        if let Some(Block::CodeBlock(code)) =
            blocks.iter_mut().find(|b| matches!(b, Block::CodeBlock(_)))
        {
            code.caption = caption;
            code.label = label;
            code.caption_numbered = numbered;
        }
        out.extend(blocks);
    }

    /// The label a (possibly slotted) label field holds right now.
    fn current_label(&self, label: &Option<String>) -> Option<String> {
        match label
            .as_deref()
            .and_then(|l| self.slot_index(l, LABEL_SLOT))
        {
            Some(n) => self.labels[n].clone(),
            None => label.clone(),
        }
    }

    /// Several captioned minipages/subtables in one `table`: each panel is a
    /// table with its own caption and label. With an overall caption too
    /// (subtables), that caption numbers the first panel and the panels' own
    /// captions become "(a) ..." lines (`_table_panels`).
    fn table_panels(
        &mut self,
        node: &Node,
        panels: &[&Node],
        out: &mut Vec<Block>,
        spanning: bool,
    ) {
        let mut outer_caption: Option<Vec<Inline>> = None;
        let mut outer_label: Option<String> = None;
        for child in node.nodelist().unwrap_or(&[]) {
            match child.macroname() {
                Some("caption") => outer_caption = Some(self.inlines(&group_nodes(child))),
                Some("label") if outer_label.as_deref().is_none_or(str::is_empty) => {
                    outer_label = Some(chars_of(&group_nodes(child)));
                }
                _ => {}
            }
        }
        // (index into `out`) of the first panel's table
        let mut first_table: Option<usize> = None;
        for (i, panel) in panels.iter().enumerate() {
            let mut sub: Vec<Block> = Vec::new();
            self.table_float(panel, &mut sub, spanning);
            let first = sub.iter().position(|b| matches!(b, Block::Table(_)));
            if let (Some(_), Some(ti)) = (&outer_caption, first) {
                let Block::Table(t) = &mut sub[ti] else {
                    unreachable!()
                };
                let cap = t.caption.take().filter(|c| !c.is_empty());
                let t_label = t.label.take();
                if let Some(cap) = cap {
                    let letter = char::from(b'a' + (i % 26) as u8);
                    let mut inl = vec![Inline::text(format!("({letter}) "))];
                    inl.extend(cap);
                    sub.insert(
                        ti,
                        Block::Paragraph(Paragraph {
                            inlines: inl,
                            align: Some("center".into()),
                            indent: None,
                        }),
                    );
                }
                let t_label = self.current_label(&t_label).filter(|l| !l.is_empty());
                if let (Some(tl), Some(ol)) =
                    (t_label, outer_label.as_ref().filter(|l| !l.is_empty()))
                {
                    // \ref{sub-label} -> the table's number
                    self.label_aliases.set_default(tl, ol.clone());
                }
            }
            if first_table.is_none() {
                if let Some(ti) = sub.iter().position(|b| matches!(b, Block::Table(_))) {
                    first_table = Some(out.len() + ti);
                }
            }
            out.extend(sub);
        }
        if let (Some(cap), Some(fi)) = (outer_caption, first_table) {
            let slot = self.label_target(outer_label);
            if let Block::Table(t) = &mut out[fi] {
                t.caption = Some(cap);
                t.label = slot;
            }
        }
    }

    fn tabular(&mut self, node: &Node) -> Block {
        // column spec is the env's last mandatory group argument
        let (colspec, colwidths) = parse_colspec(&env_colspec(node));
        let verb = node.latex_verbatim();
        let booktabs = verb.contains("\\toprule")
            || verb.contains("\\midrule")
            || verb.contains("\\bottomrule");
        let mut nodes: Vec<Node> = node.nodelist().unwrap_or(&[]).to_vec();
        let mut caption = None;
        let mut label = None;
        if node.environmentname() == Some("longtable") {
            let (n, c, l) = self.longtable_prep(&nodes);
            nodes = n;
            caption = c;
            label = l;
        }
        let rows = self.tabular_rows(&nodes, &colspec);
        Block::Table(Table {
            rows,
            colspec,
            booktabs,
            caption,
            label,
            colwidths,
            ..Table::default()
        })
    }

    /// Prepare a `longtable` body for the generic row parser: pull out the
    /// caption/label and keep a single header block plus the body rows.
    fn longtable_prep(
        &mut self,
        nodes: &[Node],
    ) -> (Vec<Node>, Option<Vec<Inline>>, Option<String>) {
        let marker = |m: &str| -> Option<&'static str> {
            Some(match m {
                "endfirsthead" => "firsthead",
                "endhead" => "head",
                "endfoot" => "foot",
                "endlastfoot" => "lastfoot",
                _ => return None,
            })
        };
        let mut sections: HashMap<&'static str, Vec<Node>> = HashMap::new();
        let mut markers: HashMap<&'static str, Node> = HashMap::new();
        let mut caption: Option<Vec<Inline>> = None;
        let mut label: Option<String> = None;
        let mut buf: Vec<Node> = Vec::new();
        for child in nodes {
            if let Some(m) = child.macroname().and_then(marker) {
                sections.insert(m, std::mem::take(&mut buf));
                markers.insert(m, child.clone());
                continue;
            }
            match child.macroname() {
                Some("caption") => {
                    if caption.is_none() {
                        caption = Some(self.inlines(&group_nodes(child)));
                    }
                    continue; // never keep the caption node among the rows
                }
                Some("label") => {
                    if label.is_none() {
                        label = Some(pystr::strip(&chars_of(&group_nodes(child))).to_string());
                    }
                    continue;
                }
                _ => {}
            }
            buf.push(child.clone());
        }
        let src = if sections.contains_key("head") {
            "head"
        } else if sections.contains_key("firsthead") {
            "firsthead"
        } else {
            return (buf, caption, label);
        };
        // re-append the section's delimiter so the row parser marks the
        // header rows
        let mut out = sections.remove(src).unwrap();
        out.push(markers.remove(src).unwrap());
        out.extend(buf);
        (out, caption, label)
    }

    fn tabular_rows(&mut self, nodes: &[Node], colspec: &[String]) -> Vec<TableRow> {
        let mut rows: Vec<TableRow> = Vec::new();
        let mut cur_cells: Vec<Vec<Node>> = vec![Vec::new()];
        let mut row_started = false;
        let mut row_shade: Option<String> = None; // \rowcolor
        let mut pending_rule_above = false;
        // number of leading rows that form the (repeatable) header
        let mut header_end: Option<usize> = None;

        let end_row = |b: &mut Self,
                       rows: &mut Vec<TableRow>,
                       cur_cells: &mut Vec<Vec<Node>>,
                       row_started: &mut bool,
                       row_shade: &mut Option<String>,
                       pending_rule_above: &mut bool| {
            if *row_started {
                let mut cells = Vec::new();
                for (ci, cell_nodes) in cur_cells.iter().enumerate() {
                    let align = colspec.get(ci).map_or("left", String::as_str);
                    let mut cell = b.make_cell(cell_nodes, align);
                    if cell.shade.is_none() {
                        // \cellcolor overrides the row colour
                        cell.shade = row_shade.clone();
                    }
                    cells.push(cell);
                }
                rows.push(TableRow {
                    cells,
                    rule_above: std::mem::take(pending_rule_above),
                    ..TableRow::default()
                });
            }
            cur_cells.clear();
            cur_cells.push(Vec::new());
            *row_started = false;
            *row_shade = None;
        };

        for child in nodes {
            if matches!(&child.kind, NodeKind::Specials { specials_chars, .. } if specials_chars == "&")
            {
                cur_cells.push(Vec::new());
                row_started = true;
                continue;
            }
            if let Some(name) = child.macroname() {
                match name {
                    "rowcolor" => {
                        row_shade = self.color_of(child);
                        continue;
                    }
                    "\\" | "tabularnewline" => {
                        end_row(
                            self,
                            &mut rows,
                            &mut cur_cells,
                            &mut row_started,
                            &mut row_shade,
                            &mut pending_rule_above,
                        );
                        continue;
                    }
                    "midrule" | "endhead" | "endfirsthead" => {
                        end_row(
                            self,
                            &mut rows,
                            &mut cur_cells,
                            &mut row_started,
                            &mut row_shade,
                            &mut pending_rule_above,
                        );
                        if name == "midrule" {
                            if let Some(last) = rows.last_mut() {
                                last.rule_below = true;
                            }
                        }
                        if header_end.is_none() {
                            header_end = Some(rows.len());
                        }
                        continue;
                    }
                    "toprule" => {
                        pending_rule_above = true;
                        continue;
                    }
                    "bottomrule" => {
                        end_row(
                            self,
                            &mut rows,
                            &mut cur_cells,
                            &mut row_started,
                            &mut row_shade,
                            &mut pending_rule_above,
                        );
                        if let Some(last) = rows.last_mut() {
                            last.rule_below = true;
                        }
                        continue;
                    }
                    "cline" | "cmidrule" => {
                        if let (Some(rng), Some(last)) = (cmidrule_range(child), rows.last_mut()) {
                            apply_partial_rule(last, rng);
                        }
                        continue;
                    }
                    "hline" | "endfoot" | "endlastfoot" | "morecmidrules" | "addlinespace" => {
                        continue;
                    }
                    _ => {}
                }
            }
            if matches!(&child.kind, NodeKind::Chars { chars } if pystr::strip(chars).is_empty()) {
                cur_cells.last_mut().unwrap().push(child.clone());
                continue;
            }
            cur_cells.last_mut().unwrap().push(child.clone());
            row_started = true;
        }
        end_row(
            self,
            &mut rows,
            &mut cur_cells,
            &mut row_started,
            &mut row_shade,
            &mut pending_rule_above,
        );

        if let Some(h) = header_end.filter(|&h| h > 0) {
            for row in rows.iter_mut().take(h) {
                row.is_header = true;
            }
        }
        rows
    }

    /// Pull any `\cellcolor[model]{c}` out of a node list; (shade, rest).
    fn strip_cellcolor(&self, nodes: &[Node]) -> (Option<String>, Vec<Node>) {
        let mut shade = None;
        let mut content = Vec::new();
        for n in nodes {
            if n.macroname() == Some("cellcolor") {
                shade = self.color_of(n).filter(|s| !s.is_empty()).or(shade);
            } else {
                content.push(n.clone());
            }
        }
        (shade, content)
    }

    fn make_cell(&mut self, cell_nodes: &[Node], align: &str) -> TableCell {
        let (mut shade, mut cell_nodes) = self.strip_cellcolor(cell_nodes);
        let mut align = align.to_string();
        let (mut colspan, mut rowspan) = (1, 1);
        let mut vertical_align = None;
        let mut preamble_marks = Vec::new();
        // Peel \multicolumn / \multirow wrappers (they nest in either order)
        let mut peeled = true;
        while peeled {
            peeled = false;
            let mut next: Option<Vec<Node>> = None;
            for m in &cell_nodes {
                let Some(name) = m.macroname() else {
                    continue;
                };
                let groups: Vec<&[Node]> = argnlist(m)
                    .iter()
                    .flatten()
                    .filter_map(group_parts)
                    .map(|(n, _)| n)
                    .collect();
                if name == "multicolumn" && groups.len() >= 3 {
                    colspan = int_or_default(&chars_of(groups[0]), 1);
                    let column_layout = latex_of(groups[1]);
                    let (cspec, _) = parse_colspec(&column_layout);
                    for (command, kind) in [
                        ("\\boldmath", "bold"),
                        ("\\bfseries", "bold"),
                        ("\\underline", "underline"),
                    ] {
                        if column_layout.contains(command) && !preamble_marks.contains(&kind) {
                            preamble_marks.push(kind);
                        }
                    }
                    align = cspec.first().cloned().unwrap_or_else(|| "center".into());
                    let (inner_shade, rest) = self.strip_cellcolor(groups[2]);
                    shade = shade.filter(|s| !s.is_empty()).or(inner_shade);
                    next = Some(rest);
                    break;
                }
                if name == "multirow" {
                    // A wrapper cannot discard neighbouring authored cell text.
                    let isolated = cell_nodes.iter().all(|other| std::ptr::eq(other, m)
                        || matches!(&other.kind, NodeKind::Chars { chars } if chars.trim().is_empty())
                        || matches!(other.kind, NodeKind::Comment { .. }));
                    if isolated {
                        if let Ok((span, position, content)) = multirow_parts(m) {
                            rowspan = span;
                            vertical_align = Some(position.into());
                            let (inner_shade, rest) = self.strip_cellcolor(content);
                            shade = shade.filter(|s| !s.is_empty()).or(inner_shade);
                            next = Some(rest);
                        }
                    }
                    // The normal inline fallback retains the complete parsed
                    // macro and diagnoses it if the native subset is unproven.
                    break;
                }
            }
            if let Some(rest) = next {
                cell_nodes = rest;
                peeled = true;
            }
        }
        let mut blocks = self.range_scoped_blocks(&cell_nodes);
        for block in &mut blocks {
            if let Block::Paragraph(paragraph) = block {
                for kind in preamble_marks.iter().rev() {
                    paragraph.inlines = vec![Inline::Emphasis(Emphasis {
                        inlines: std::mem::take(&mut paragraph.inlines),
                        kind: (*kind).into(),
                    })];
                }
            }
        }
        TableCell {
            blocks: flatten_stacked_tables(blocks),
            colspan,
            rowspan,
            align,
            vertical_align,
            shade,
            border_bottom: false,
        }
    }
}

/// A font declaration before a tabular belongs to every cell. Parsing each
/// cell separately would otherwise lose that enclosing TeX scope.
fn apply_table_font_size(table: &mut Table, half_points: i64) {
    for row in &mut table.rows {
        for cell in &mut row.cells {
            for block in &mut cell.blocks {
                match block {
                    Block::Paragraph(paragraph) => {
                        paragraph.inlines = vec![Inline::FontSize(FontSize {
                            inlines: std::mem::take(&mut paragraph.inlines),
                            half_points,
                        })];
                    }
                    Block::Table(nested) => apply_table_font_size(nested, half_points),
                    _ => {}
                }
            }
        }
    }
}

/// Apply declarations without ending their TeX scope. Used by paragraph
/// flush and by a bare group's closing boundary on its buffered tail.
fn apply_marks(inline_buf: &mut Vec<Inline>, scope_marks: &[(usize, Mark)]) {
    if scope_marks.is_empty() {
        return;
    }
    #[derive(Default)]
    struct Style {
        color: Option<String>,
        bold: bool,
        shape: Option<&'static str>,
        typewriter: bool,
        size: Option<i64>,
    }
    impl Style {
        fn change(&mut self, mark: &Mark) {
            match mark {
                Mark::Color(color) => self.color = color.clone().filter(|color| !color.is_empty()),
                Mark::Emph("bold") => self.bold = true,
                Mark::Emph("typewriter") => self.typewriter = true,
                Mark::Emph(kind) => self.shape = Some(kind),
                Mark::FontSize(size) => self.size = (*size != 20).then_some(*size),
                Mark::NormalFont => {
                    self.bold = false;
                    self.shape = None;
                    self.typewriter = false;
                }
                Mark::MediumSeries => self.bold = false,
                Mark::UprightShape => self.shape = None,
                Mark::RomanFamily => self.typewriter = false,
            }
        }

        fn append(&self, segment: &[Inline], out: &mut Vec<Inline>) {
            if segment.is_empty() {
                return;
            }
            let mut inlines = segment.to_vec();
            for kind in [
                self.typewriter.then_some("typewriter"),
                self.shape,
                self.bold.then_some("bold"),
            ]
            .into_iter()
            .flatten()
            {
                inlines = vec![Inline::Emphasis(Emphasis {
                    inlines,
                    kind: kind.into(),
                })];
            }
            if let Some(half_points) = self.size {
                inlines = vec![Inline::FontSize(FontSize {
                    inlines,
                    half_points,
                })];
            }
            if let Some(fg) = &self.color {
                inlines = vec![Inline::Colored(Colored {
                    inlines,
                    fg: Some(fg.clone()),
                    bg: None,
                })];
            }
            out.extend(inlines);
        }
    }

    // Materialize disjoint runs in source order. Nesting the complete suffix
    // for every declaration would make a later font/color reset inherit the
    // earlier wrapper, including after a paragraph boundary.
    let original = std::mem::take(inline_buf);
    let mut style = Style::default();
    let mut cursor = 0;
    for (start, mark) in scope_marks {
        let start = (*start).min(original.len());
        style.append(&original[cursor..start], inline_buf);
        style.change(mark);
        cursor = start;
    }
    style.append(&original[cursor..], inline_buf);
}

/// Flush the buffered inline run into a paragraph, applying any block-level
/// declaration scopes (`\color{c}` / `\bfseries` used unbraced).
fn flush(
    inline_buf: &mut Vec<Inline>,
    scope_marks: &mut [(usize, Mark)],
    paragraph_start: &mut ParagraphStart,
    out: &mut Vec<Block>,
) {
    let indent = std::mem::take(paragraph_start).indent;
    apply_marks(inline_buf, scope_marks);
    // A paragraph ends here; declarations remain active until group exit.
    for (start, _) in scope_marks.iter_mut() {
        *start = 0;
    }
    if has_visible(inline_buf) {
        let cleaned = clean_inlines(inline_buf.clone(), true);
        if !cleaned.is_empty() {
            out.push(Block::Paragraph(Paragraph {
                inlines: cleaned,
                align: None,
                indent,
            }));
        }
    }
    inline_buf.clear();
}

/// State belongs to one buffered paragraph, never to the document builder.
#[derive(Clone, Copy)]
struct FlowMode {
    has_column_declaration: bool,
    leading_flow: bool,
}

#[derive(Default)]
struct ParagraphStart {
    indent: Option<bool>,
    started: bool,
}

impl ParagraphStart {
    fn continue_after_display(&mut self) {
        self.indent = Some(false);
        self.started = true;
    }

    fn command(&mut self, name: &str) {
        if !self.started {
            self.indent = Some(name == "indent");
            self.started = true;
        }
    }

    fn observe(&mut self, inlines: &[Inline]) {
        self.started = self.started || inlines.iter().any(paragraph_start_content);
    }
}

fn paragraph_start_content(inline: &Inline) -> bool {
    match inline {
        Inline::Text(text) => !pystr::strip(&text.value).is_empty(),
        Inline::Emphasis(span) => span.inlines.iter().any(paragraph_start_content),
        Inline::Colored(span) => span.inlines.iter().any(paragraph_start_content),
        Inline::FontSize(span) => span.inlines.iter().any(paragraph_start_content),
        Inline::Comment(_) | Inline::IndexEntry(_) => false,
        _ => true,
    }
}

/// Any inline that isn't whitespace-only text.
fn has_visible(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(text) => !pystr::strip(&text.value).is_empty(),
        Inline::Emphasis(span) => has_visible(&span.inlines),
        Inline::Colored(span) => has_visible(&span.inlines),
        Inline::FontSize(span) => has_visible(&span.inlines),
        _ => true,
    })
}

fn inline_special(spec: &str, out: &mut Vec<Inline>) {
    match spec {
        "~" => out.push(Inline::text("\u{a0}")),
        "``" | "''" => out.push(Inline::text("\"")),
        "`" | "'" => out.push(Inline::text("'")),
        "--" => out.push(Inline::text("–")),
        "---" => out.push(Inline::text("—")),
        _ => {} // otherwise ignore
    }
}

fn typewriter(text: String) -> Inline {
    Inline::Emphasis(Emphasis {
        inlines: vec![Inline::text(text)],
        kind: "typewriter".into(),
    })
}

fn make_ref(key: &str, kind: &str, style: &str) -> Inline {
    Inline::Ref(Ref {
        key: key.to_string(),
        ref_kind: kind.into(),
        bookmark: None,
        style: style.into(),
        equation_bare: false,
    })
}

fn numeric_bibliography() -> Block {
    Block::Bibliography(Bibliography {
        entries: Vec::new(),
        style: "numeric".into(),
        ..Bibliography::default()
    })
}

/// Raw LaTeX of a user env's `\begin` arguments (an optional first argument
/// falls back to its declared default).
fn env_arg_texts(node: &Node, env: &TcbEnv) -> Vec<String> {
    let args = argnlist(node);
    // args[: env.nargs] (a negative count slices from the end, as in Python)
    let take = if env.nargs >= 0 {
        (env.nargs as usize).min(args.len())
    } else {
        args.len().saturating_sub(env.nargs.unsigned_abs() as usize)
    };
    let mut texts: Vec<String> = Vec::new();
    for a in &args[..take] {
        let Some(a) = a else {
            texts.push(String::new());
            continue;
        };
        let v = pystr::strip(a.latex_verbatim());
        let first_ok = v.chars().next().is_none_or(|c| c == '{' || c == '[');
        let last_ok = v.chars().last().is_none_or(|c| c == '}' || c == ']');
        if first_ok && last_ok {
            texts.push(
                v.get(1..v.len().saturating_sub(1))
                    .unwrap_or("")
                    .to_string(),
            );
        } else {
            texts.push(v.to_string());
        }
    }
    if let Some(d) = &env.default {
        if texts.first().is_none_or(String::is_empty) {
            if texts.is_empty() {
                texts.push(d.clone());
            } else {
                texts[0] = d.clone();
            }
        }
    }
    texts
}

fn starts_upper(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

fn upper_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod class_page_slot_tests {
    use super::*;
    use tex2word_ir::ClassPage;

    #[test]
    fn class_page_slots_recurse_into_title_nested_pages_and_table_cell_targets() {
        let mut builder = Builder::new(ConversionReport::new());
        let unclaimed = builder.label_target(None);
        let labelled = builder.label_target(None);
        builder.set_label("sec:cell");
        builder.set_label("sec:cell-alias");
        builder
            .footmarks
            .push(Some(vec![Inline::text("Resolved title note.")]));
        builder.footmark_fallbacks.push(None);
        let mut blocks = vec![Block::ClassPage(ClassPage {
            title: vec![Inline::Emphasis(Emphasis {
                kind: "bold".into(),
                inlines: vec![Inline::Footnote(Footnote {
                    inlines: vec![Inline::RawInline(RawInline {
                        latex: format!("{FOOT_SLOT}{}:0", builder.id),
                        ..Default::default()
                    })],
                    ..Default::default()
                })],
            })],
            blocks: vec![Block::ClassPage(ClassPage {
                blocks: vec![
                    Block::Heading(Heading {
                        label: unclaimed,
                        ..Default::default()
                    }),
                    Block::Table(Table {
                        rows: vec![TableRow {
                            cells: vec![TableCell {
                                blocks: vec![Block::Heading(Heading {
                                    label: labelled,
                                    ..Default::default()
                                })],
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                ],
                ..Default::default()
            })],
            ..Default::default()
        })];
        builder.resolve_blocks(&mut blocks);
        let Block::ClassPage(outer) = &blocks[0] else {
            unreachable!()
        };
        let Inline::Emphasis(span) = &outer.title[0] else {
            unreachable!()
        };
        let Inline::Footnote(note) = &span.inlines[0] else {
            unreachable!()
        };
        assert_eq!(note.inlines, [Inline::text("Resolved title note.")]);
        let Block::ClassPage(inner) = &outer.blocks[0] else {
            unreachable!()
        };
        let Block::Heading(unclaimed) = &inner.blocks[0] else {
            unreachable!()
        };
        assert_eq!(unclaimed.label, None);
        let Block::Table(table) = &inner.blocks[1] else {
            unreachable!()
        };
        let Block::Heading(labelled) = &table.rows[0].cells[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(labelled.label.as_deref(), Some("sec:cell"));
        assert_eq!(
            builder
                .label_aliases
                .get("sec:cell-alias")
                .map(String::as_str),
            Some("sec:cell")
        );
        assert!(!format!("{blocks:?}").contains("t2w-label:"));
        assert!(!format!("{blocks:?}").contains("t2w-foot:"));
    }
}
