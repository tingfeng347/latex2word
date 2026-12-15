//! LaTeX -> IR conversion built on the pylatexenc-compatible walker (port of
//! `frontend/parser.py`).
//!
//! Macro expansion (`\newcommand`/`\def`) is done *before* walking, so custom
//! commands become standard content. Unknown constructs degrade gracefully
//! into `RawInline`/`RawPassthrough` nodes plus a coverage-report entry --
//! never an abort.

mod article_abstract;
mod bibliography;
mod builder;
mod chapter_pagination;
mod char_fonts;
mod frontmatter;
mod glossary;
mod helpers;
mod siunitx_ranges;
mod thuthesis;
pub mod title_style;

use std::io;
use std::sync::Arc;

use tex2word_ir::pyos::{self, Errors};
use tex2word_ir::pystr;
use tex2word_ir::{Block, CSLItem, ConversionReport, Dict, Document, Inline};
use tex2word_latexwalker::{
    ArgsParser, ContextDb, EnvironmentSpec, LatexWalker, MacroSpec, ParsingState, Stop,
    VerbatimKind,
};

use builder::Builder;
use helpers::*;
pub use helpers::{split_document, today_text};

use crate::macros::{
    collect_macros, expand, expand_macros_known, local_package_sources, protect_literal_regions,
    restore_literal_regions,
};
use crate::preprocess::{
    normalize_spacing_and_icons, preprocess_with_conditionals, replace_inline_tikz,
};

/// The `tex2word` category's macro specs, in Python's order (generated from
/// `_build_context`, after its duplicates collapse).
const CONTEXT_MACROS: &[(&str, &str)] = &[
    (crate::heading_layout::MARKER, "{"),
    ("texTwoWordDrawingSource", "{"),
    ("texTwoWordCommitteeSource", "{"),
    ("texTwoWordBackmatterSource", "{"),
    (crate::conditionals::CONDITIONAL_SOURCE_MACRO, "{"),
    ("linebreak", "["),
    ("nolinebreak", "["),
    ("MakeShortVerb", "*{"),
    ("DeleteShortVerb", "{"),
    ("section", "*[{"),
    ("subsection", "*[{"),
    ("subsubsection", "*[{"),
    ("paragraph", "*[{"),
    ("subparagraph", "*[{"),
    ("chapter", "*[{"),
    ("part", "*[{"),
    ("caption", "*[{"),
    ("captionof", "*{[{"),
    ("Description", "[{"),
    ("AddToShipoutPicture", "*{"),
    ("newcounter", "{["),
    ("addtocounter", "{{"),
    ("refstepcounter", "{"),
    ("stepcounter", "{"),
    ("textsuperscript", "{"),
    ("textsubscript", "{"),
    ("sout", "{"),
    ("uline", "{"),
    ("uuline", "{"),
    ("xout", "{"),
    ("st", "{"),
    ("hl", "{"),
    ("href", "{{"),
    ("url", "{"),
    ("hyperref", "[{"),
    ("multicolumn", "{{{"),
    ("multirow", "[{[{[{"),
    ("citep", "[[{"),
    ("citet", "[[{"),
    ("Citep", "[[{"),
    ("Citet", "[[{"),
    ("citealp", "[[{"),
    ("citealt", "[[{"),
    ("citeauthor", "[[{"),
    ("Citeauthor", "[[{"),
    ("citeyear", "[[{"),
    ("citeyearpar", "[[{"),
    ("citenum", "[[{"),
    ("smartcite", "[[{"),
    ("parencite", "[[{"),
    ("textcite", "[[{"),
    ("autocite", "[[{"),
    ("Autocite", "[[{"),
    ("Parencite", "[[{"),
    ("Textcite", "[[{"),
    ("Cite", "[[{"),
    ("IEEEPARstart", "{{"),
    ("autoref", "{"),
    ("cref", "{"),
    ("Cref", "{"),
    ("crefrange", "{{"),
    ("Crefrange", "{{"),
    ("eqref", "{"),
    ("pageref", "*{"),
    ("vref", "*{"),
    ("vpageref", "*{"),
    ("cpageref", "{"),
    ("Cpageref", "{"),
    ("labelcref", "{"),
    ("hypersetup", "{"),
    ("graphicspath", "{"),
    ("definecolor", "{{{"),
    ("colorlet", "{{"),
    ("textcolor", "[{{"),
    ("colorbox", "[{{"),
    ("fcolorbox", "[{{{"),
    ("color", "[{"),
    ("cellcolor", "[{"),
    ("rowcolor", "[{"),
    ("pagenumbering", "{"),
    ("keywords", "{"),
    ("IEEEkeywords", "{"),
    ("endnote", "{"),
    ("index", "{"),
    ("enquote", "*{"),
    ("textquote", "*[[{"),
    ("foreignquote", "*{{"),
    ("hyphenquote", "*{{"),
    ("blockquote", "*[[{"),
    ("blockcquote", "*[[{{"),
    ("foreignblockquote", "*{[[{"),
    ("epigraph", "{{"),
    ("thanks", "{"),
    ("marginpar", "[{"),
    ("sidenote", "[{"),
    ("footnotemark", "["),
    ("footnotetext", "[{"),
    ("nicefrac", "{{"),
    ("sfrac", "{{"),
    ("sisetup", "{"),
    ("numrange", "[{{"),
    ("SIrange", "[{{{"),
    ("qtyrange", "[{{{"),
    ("numlist", "[{"),
    ("SIlist", "[{{"),
    ("qtylist", "[{{"),
    ("inst", "{"),
    ("tnote", "{"),
    ("subref", "*{"),
    ("twlistingcaption", "{{{"),
    ("twinputlisting", "[{{"),
    ("IEEEauthorrefmark", "{"),
    ("IEEEauthorblockN", "{"),
    ("IEEEauthorblockA", "{"),
    ("todo", "[{"),
    ("comment", "[{"),
    ("note", "[{"),
    ("bibitem", "[{"),
    ("bibliography", "{"),
    ("bibliographystyle", "{"),
    ("addbibresource", "[{"),
    ("printbibliography", "["),
    ("putbib", "["),
    ("setitemize", "{"),
    ("setenumerate", "{"),
    ("hyphenation", "{"),
    ("cmidrule", "[{"),
    ("cline", "{"),
    ("resizebox", "{{{"),
    ("scalebox", "{[{"),
    ("rotatebox", "[{{"),
    ("parbox", "[[[{{"),
    ("foreignlanguage", "[{{"),
    ("selectlanguage", "{"),
    ("MakeUppercase", "{"),
    ("MakeLowercase", "{"),
    ("MakeTextUppercase", "{"),
    ("MakeTextLowercase", "{"),
    ("makecell", "[{"),
    ("thead", "[{"),
    ("path", "{"),
    ("nolinkurl", "{"),
    ("typeout", "{"),
    ("twocolumn", "["),
    ("subjclass", "[{"),
    ("setlength", "{{"),
    ("pgfmathsetlength", "{{"),
    ("pgfmathsetmacro", "{{"),
    ("newcolumntype", "{[{"),
    ("addtolength", "{{"),
    ("settowidth", "{{"),
    ("settoheight", "{{"),
    ("settodepth", "{{"),
    ("deflength", "{{"),
    ("phantom", "{"),
    ("hphantom", "{"),
    ("vphantom", "{"),
    ("rule", "[{{"),
    ("mbox", "{"),
    ("fbox", "{"),
    ("framebox", "[[{"),
    ("makebox", "[[{"),
    ("raisebox", "{[[{"),
    ("fontsize", "{{"),
    ("fontfamily", "{"),
    ("si", "[{"),
    ("unit", "[{"),
    ("num", "[{"),
    ("ang", "[{"),
    ("SI", "[{{"),
    ("qty", "[{{"),
    ("newacronym", "[{{{"),
    ("newglossaryentry", "{{"),
    ("newterm", "[{"),
    ("nocite", "{"),
    ("lstinline", "[{"),
    ("mintinline", "[{{"),
    ("ensuremath", "{"),
    ("ding", "{"),
    ("shortstack", "[{"),
    ("authornote", "{"),
    ("authornotemark", "["),
    ("additionalaffiliation", "{"),
    ("texorpdfstring", "{{"),
    ("nameref", "{"),
    ("Nameref", "{"),
    ("title", "[{"),
    ("author", "*[{"),
    ("affil", "*[{"),
    ("affiliation", "*[{"),
    ("institute", "{"),
    ("address", "[{"),
    ("email", "[{"),
    ("ead", "[{"),
    ("orcid", "{"),
    ("orcidID", "{"),
    ("curraddr", "{"),
    ("urladdr", "[{"),
    ("dedicatory", "{"),
    ("dedication", "{"),
    ("subtitle", "[{"),
    ("subject", "{"),
    ("titlehead", "{"),
    ("publishers", "{"),
    ("uppertitleback", "{"),
    ("lowertitleback", "{"),
    ("extratitle", "{"),
    ("cortext", "[{"),
    ("fntext", "[{"),
    ("corref", "{"),
    ("fnref", "{"),
    ("abstract", "{"),
    ("icmltitle", "{"),
    ("icmlauthor", "{{"),
    ("icmlaffiliation", "{{"),
    ("icmlcorrespondingauthor", "{{"),
    ("icmlkeywords", "{"),
    ("icmlsetsymbol", "{{"),
    ("icmltitlerunning", "{"),
    ("printAffiliationsAndNotice", "{"),
    ("authorrunning", "{"),
    ("titlerunning", "{"),
    ("IEEEmembership", "{"),
    ("bmhead", "{"),
    ("addsec", "*[{"),
    ("addchap", "*[{"),
    ("addpart", "*[{"),
    ("minisec", "{"),
    ("frametitle", "[{"),
    ("framesubtitle", "{"),
    ("frame", "[{"),
    ("opening", "{"),
    ("closing", "{"),
    ("ps", "{"),
    ("cc", "{"),
    ("encl", "{"),
    ("signature", "{"),
    ("name", "{{"),
    ("moderncvstyle", "{"),
    ("moderncvcolor", "{"),
    ("phone", "[{"),
    ("mobile", "{"),
    ("homepage", "{"),
    ("social", "[{"),
    ("extrainfo", "{"),
    ("photo", "[[{"),
    ("cventry", "{{{{{{"),
    ("cvitem", "{{"),
    ("cvitemwithcomment", "{{{"),
    ("cvlistitem", "{"),
    ("cvdoubleitem", "{{{{"),
    ("cvlistdoubleitem", "{{"),
    ("cvline", "{{"),
    ("acmConference", "[{{{"),
    ("acmYear", "{"),
    ("acmDOI", "{"),
    ("acmISBN", "{"),
    ("acmBooktitle", "{"),
    ("acmPrice", "{"),
    ("copyrightyear", "{"),
    ("setcopyright", "{"),
    ("ccsdesc", "[{"),
    ("settopmatter", "{"),
    ("received", "[{"),
    ("marginnote", "[{["),
    ("newthought", "{"),
    ("alert", "{"),
    ("column", "[{"),
    ("fnm", "{"),
    ("sur", "{"),
    ("pfx", "{"),
    ("sfx", "{"),
    ("spfx", "{"),
    ("dgr", "{"),
    ("orgdiv", "{"),
    ("orgname", "{"),
    ("orgaddress", "{"),
    ("street", "{"),
    ("postcode", "{"),
    ("city", "{"),
    ("state", "{"),
    ("country", "{"),
    ("institution", "{"),
    ("department", "[{"),
    ("streetaddress", "{"),
    ("position", "{"),
    ("markboth", "{{"),
    ("markright", "{"),
    ("runninghead", "[{"),
    ("shorttitle", "{"),
    ("gls", "[{"),
    ("Gls", "[{"),
    ("glspl", "[{"),
    ("Glspl", "[{"),
    ("acrshort", "[{"),
    ("Acrshort", "[{"),
    ("acrshortpl", "[{"),
    ("Acrshortpl", "[{"),
    ("acrlong", "[{"),
    ("Acrlong", "[{"),
    ("acrlongpl", "[{"),
    ("Acrlongpl", "[{"),
    ("acrfull", "[{"),
    ("Acrfull", "[{"),
    ("acrfullpl", "[{"),
    ("Acrfullpl", "[{"),
    ("glsentryshort", "[{"),
    ("glsentrylong", "[{"),
    ("glsentrytext", "{"),
    ("glsentryname", "{"),
    ("glsentryplural", "{"),
    ("ac", "{"),
    ("Ac", "{"),
    ("acp", "{"),
    ("Acp", "{"),
    ("acs", "{"),
    ("Acs", "{"),
    ("acsp", "{"),
    ("Acsp", "{"),
    ("acl", "{"),
    ("Acl", "{"),
    ("aclp", "{"),
    ("Aclp", "{"),
    ("acf", "{"),
    ("Acf", "{"),
    ("acfp", "{"),
    ("Acfp", "{"),
    ("acro", "{[{"),
    ("acrodef", "{[{"),
    ("printacronyms", "["),
    ("printnoidxglossary", "["),
    ("printnoidxglossaries", "["),
    ("printglossaries", "["),
    ("printglossary", "["),
    ("printabbreviations", "["),
    ("pagestyle", "{"),
    ("thispagestyle", "{"),
    ("vspace", "*{"),
    ("hspace", "*{"),
    ("subfloat", "[{"),
    ("subfigure", "[{"),
    ("subcaptionbox", "*[{[[{"),
];

/// The environment specs after the theorem-like ones (generated likewise).
const CONTEXT_ENVS: &[(&str, &str)] = &[
    ("bibunit", "["),
    ("subfigure", "[{"),
    ("subtable", "[{"),
    ("minipage", "[[[{"),
    ("algorithmic", "["),
    ("algorithmicx", "["),
    ("algpseudocode", "["),
    ("algpseudocodex", "["),
    ("tabularx", "{{"),
    ("tabulary", "{{"),
    ("widetabular", "{{"),
    ("supertabular", "{"),
    ("xtabular", "{"),
    ("mpsupertabular", "{"),
    ("longtable", "[{"),
    ("wrapfigure", "[{{"),
    ("wraptable", "[{{"),
    ("marginfigure", "["),
    ("teaserfigure", ""),
    ("margintable", "["),
    ("mdframed", "["),
    ("tcolorbox", "["),
    ("tcbraster", "["),
    ("leftbar", "["),
    ("adjustbox", "{"),
    ("multicols", "{["),
    ("multicols*", "{["),
    ("otherlanguage", "{"),
    ("otherlanguage*", "{"),
    ("IEEEbiography", "[{"),
    ("IEEEbiographynophoto", "{"),
];

/// Augment the default walker context with the argument signatures it lacks
/// (`_build_context`).
pub fn build_context(
    extra_theorem_envs: &[String],
    extra_env_specs: &[(String, String)],
) -> ContextDb {
    let mut ctx = ContextDb::default_db();
    let mut macros: Vec<MacroSpec> = CONTEXT_MACROS
        .iter()
        .map(|&(name, spec)| MacroSpec::new(name.to_string(), spec))
        .collect();
    macros.push(MacroSpec {
        macroname: "Verb".into(),
        args_parser: ArgsParser::Verbatim(VerbatimKind::VerbMacro),
    });
    macros.push(MacroSpec {
        macroname: "char".into(),
        args_parser: ArgsParser::StaticChar,
    });
    macros.push(MacroSpec {
        macroname: "string".into(),
        args_parser: ArgsParser::StringControl,
    });
    let e = |name: &str, spec: &str| EnvironmentSpec::new(name.to_string(), spec.to_string());
    let mut envs: Vec<EnvironmentSpec> = Vec::new();
    for (name, _) in THEOREM_ENVS {
        envs.push(e(name, "["));
    }
    envs.push(e("proof", "["));
    for name in extra_theorem_envs {
        envs.push(e(name, "["));
    }
    envs.extend(CONTEXT_ENVS.iter().map(|&(n, s)| e(n, s)));
    // user \newtcolorbox envs that take arguments (\begin{box}{title})
    for (name, spec) in extra_env_specs {
        if !spec.is_empty() {
            envs.push(e(name, spec));
        }
    }
    ctx.add_context_category("tex2word", macros, envs, [], true);
    ctx
}

/// preamble commands some classes use to place a captioned teaser figure on
/// the title page
const TEASER_MACROS: &[&str] = &["pretitlefigure", "teaserfigure", "titlefigure"];

fn walk(content: &str, ctx: &Arc<ContextDb>) -> Option<Vec<tex2word_latexwalker::Node>> {
    LatexWalker::new(content, ctx.clone())
        .get_latex_nodes(0, &Stop::default(), &ParsingState::default())
        .ok()
        .map(|(nodes, _, _)| nodes)
}

/// Parse a preamble teaser-figure command's body into blocks (best effort).
fn preamble_teaser_blocks(
    preamble: &str,
    ctx: &Arc<ContextDb>,
    builder: &mut Builder,
) -> Vec<Block> {
    let mut out = Vec::new();
    for macro_ in TEASER_MACROS {
        let Some(content) = braced_content(preamble, macro_).filter(|c| !c.is_empty()) else {
            continue;
        };
        let Some(nodes) = walk(&content, ctx) else {
            continue; // never let a class-specific teaser abort the conversion
        };
        out.extend(
            builder
                .blocks(&nodes)
                .into_iter()
                .filter(|b| !is_blank_paragraph(b)),
        );
    }
    out
}

/// Conditional source islands in the preamble are not metadata calls, so
/// retain them before the body without evaluating either branch. Macro
/// arguments are handled by their own consumers (for example a title), and
/// must not also be copied here.
fn preamble_conditional_blocks(
    preamble: &str,
    ctx: &Arc<ContextDb>,
    builder: &mut Builder,
) -> Vec<Block> {
    fn collect(nodes: &[tex2word_latexwalker::Node], builder: &mut Builder, out: &mut Vec<Block>) {
        for node in nodes {
            if node.macroname() == Some(crate::conditionals::CONDITIONAL_SOURCE_MACRO) {
                out.extend(builder.blocks(std::slice::from_ref(node)));
            } else if let tex2word_latexwalker::NodeKind::Group { nodelist, .. } = &node.kind {
                collect(nodelist, builder, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(nodes) = walk(preamble, ctx) {
        collect(&nodes, builder, &mut out);
    }
    out
}

/// Recover the title-page commands given in the preamble (best effort).
///
/// Every call counts (authblk lists several `\author`/`\affil` lines); a
/// kind of metadata the body already set is not overridden.
fn fill_meta_from_preamble(preamble: &str, ctx: &Arc<ContextDb>, builder: &mut Builder) {
    if builder.meta.running_head.is_none() {
        builder.meta.running_head = running_head_from_preamble(preamble);
    }
    if matches!(builder.doc_class.as_str(), "letter" | "moderncv") {
        return; // read before the body (see parse_document)
    }
    let meta = &builder.meta;
    let mut skip: Vec<&str> = Vec::new();
    if meta.title.is_some() {
        skip.push("title");
    }
    if !meta.authors.is_empty() {
        skip.push("author");
    }
    if meta.date.is_some() {
        skip.push("date");
    }
    if meta.keywords.is_some() {
        skip.push("keywords");
    }
    if !meta.affiliations.is_empty() {
        skip.extend([
            "institute",
            "affiliation",
            "affil",
            "address",
            "email",
            "orcid",
        ]);
    }
    if meta.subtitle.is_some() {
        skip.push("subtitle");
    }
    if builder.acm_sigconf.is_some() {
        skip.extend(frontmatter::ACM_TOPMATTER_COMMANDS.iter().copied());
    }
    fill_meta_from_preamble_calls(preamble, ctx, builder, &skip, None);
}

fn fill_meta_from_preamble_calls(
    preamble: &str,
    ctx: &Arc<ContextDb>,
    builder: &mut Builder,
    skip: &[&str],
    only: Option<&[&str]>,
) {
    for (name, call) in frontmatter::preamble_calls(preamble) {
        if skip.contains(&name.as_str()) || only.is_some_and(|o| !o.contains(&name.as_str())) {
            continue;
        }
        let Some(nodes) = walk(&call, ctx) else {
            continue; // never let a preamble oddity abort the conversion
        };
        let Some(node) = nodes.iter().find(|n| n.is_macro()) else {
            continue;
        };
        if builder.front_matter(node).is_none() {
            builder.meta_macro(node);
        }
    }
}

/// The date `\maketitle` shows when no `\date` is given: the document's own
/// `\today` if it redefines it, else the current date.
fn default_date(source: &str, builder: &mut Builder) -> Vec<Inline> {
    let (macros, _) = collect_macros(source);
    if macros.contains_key("today") {
        let expanded = expand("\\today", &macros);
        let text = pystr::strip(&expanded);
        if !text.is_empty() && !text.contains("\\today") {
            let inl = builder.fragment_inlines(text);
            if !inl.is_empty() {
                return inl;
            }
        }
    }
    vec![Inline::text(today_text())]
}

helpers::lazy_re!(
    ADDBIBRESOURCE_RE,
    r"\\addbibresource(?:\[[^\]]*\])?\{([^}]*)\}"
);
helpers::lazy_re!(BIBLATEX_RE, r"\\usepackage\[([^\]]*)\]\{biblatex\}");
helpers::lazy_re!(BIBLATEX_STYLE_RE, r"\bstyle\s*=\s*([A-Za-z0-9\-]+)");
helpers::lazy_re!(NATBIB_RE, r"\\usepackage\[([^\]]*)\]\{natbib\}");
helpers::lazy_re!(NUMBERS_RE, r"\bnumbers\b");
helpers::lazy_re!(
    DOCCLASS_RE,
    r"\\documentclass\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}"
);
helpers::lazy_re!(
    SUBJCLASSNAME_RE,
    r"\\@namedef\s*\{subjclassname@([^}]*)\}\s*\{([^{}]*)\}"
);

/// amsart `\@namedef{subjclassname@JEL}{JEL classification}`: the label a
/// `\subjclass[JEL]{...}` line is printed with.
fn collect_subjclass_names(source: &str, out: &mut std::collections::HashMap<String, String>) {
    for m in SUBJCLASSNAME_RE.find_iter(source) {
        out.insert(
            pystr::strip(m.group_str(1)).to_string(),
            pystr::strip(m.group_str(2)).to_string(),
        );
    }
}
helpers::lazy_re!(AUTHORYEAR_RE, r"\bauthoryear\b");

/// Pick up biblatex `\addbibresource{file.bib}` declared in the preamble.
fn collect_bib_resources(preamble: &str, builder: &mut Builder) {
    for m in ADDBIBRESOURCE_RE.find_iter(preamble) {
        for name in m.group_str(1).split(',') {
            let name = pystr::strip(name);
            if !name.is_empty() && !builder.bib_files.iter().any(|f| f == name) {
                builder.bib_files.push(name.to_string());
            }
        }
    }
}

/// Pick up the citation style from the biblatex/natbib package options when
/// no `\bibliographystyle` set it.
fn detect_bib_style(preamble: &str, builder: &mut Builder) {
    if !builder.bibstyle_set {
        let declarations = tex2word_ir::re::Regex::new(r"\\bibliographystyle\s*\{([^}]*)\}");
        if let Some(declaration) = declarations.find_iter(preamble).last() {
            builder.bib_style = declaration.group_str(1).trim().to_string();
            builder.bibstyle_set = true;
        }
    }
    if builder.bibstyle_set {
        // natbib's `numbers` option makes citations numeric whatever the
        // (natbib-compatible) .bst, e.g. [numbers]{natbib} + plainnat
        if let Some(nb) = NATBIB_RE.search(preamble) {
            if NUMBERS_RE.is_match(&pystr::lower(nb.group_str(1))) {
                builder.bib_style = "numeric".into();
            }
        }
        return;
    }
    const AY: &[&str] = &[
        "authoryear",
        "apa",
        "chicago",
        "harvard",
        "mla",
        "author-year",
    ];
    if let Some(m) = BIBLATEX_RE.search(preamble) {
        if let Some(opt) = BIBLATEX_STYLE_RE.search(m.group_str(1)) {
            let s = pystr::lower(opt.group_str(1));
            if AY.iter().any(|a| s.contains(a)) {
                builder.bib_style = "author-year".into();
            } else if s.contains("numeric") || s.contains("ieee") {
                builder.bib_style = "numeric".into();
            }
        }
    }
    if let Some(nb) = NATBIB_RE.search(preamble) {
        let nopt = pystr::lower(nb.group_str(1));
        if NUMBERS_RE.is_match(&nopt) {
            builder.bib_style = "numeric".into();
        } else if AUTHORYEAR_RE.is_match(&nopt) {
            builder.bib_style = "author-year".into();
        }
    }
}

/// Find and parse a single `.bbl` in `base_dir` (if exactly one).
fn load_bbl(base_dir: &str) -> io::Result<Dict<CSLItem>> {
    // glob(join(base_dir, "*.bbl")): hidden files don't match
    let dir = if base_dir.is_empty() { "." } else { base_dir };
    let mut bbls: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".bbl") && !name.starts_with('.') {
                bbls.push(pyos::join(base_dir, &[&name]));
            }
        }
    }
    if bbls.len() != 1 {
        return Ok(Dict::new());
    }
    match std::fs::read(&bbls[0]) {
        Ok(bytes) => {
            let text = pyos::universal_newlines(&pyos::decode_utf8(&bytes, Errors::Strict)?);
            Ok(tex2word_bib::bbl::parse_bbl_with_formatting(&text))
        }
        Err(_) => Ok(Dict::new()), // OSError -> no .bbl
    }
}

fn resolve_bibliography(
    doc: &mut Document,
    acm_numeric: bool,
    builder: &mut Builder,
    base_dir: &str,
    csl_path: Option<&str>,
) -> io::Result<()> {
    if !builder.bib_scopes.is_empty() {
        return bibliography::resolve_scopes(doc, builder, base_dir, csl_path);
    }
    let style = builder.bib_style.clone();
    let nocite = builder.nocite_keys.clone();

    // A .bbl (BibTeX's formatted .bst output) is authoritative
    let mut bbl_items = if builder.bib_files.is_empty() {
        Dict::new()
    } else {
        load_bbl(base_dir)?
    };
    if !bbl_items.is_empty() {
        bibliography::hydrate_formatted(&mut bbl_items, builder);
        for (k, v) in builder.thebib_items.iter() {
            bbl_items.insert(k.clone(), v.clone());
        }
        // In sigconf the author/year fields describe the references, not
        // their visible labels. Preserve BBL order even for uncited entries.
        let mut nocite = nocite;
        let acm_numeric = acm_numeric
            && builder.thebib_items.is_empty()
            && bbl_items.values().all(|item| {
                !item.csl_fields.contains_key("_label")
                    || item.csl_fields.contains_key("_author_label")
            });
        let style = if acm_numeric {
            nocite.push("*".into());
            "numeric".to_owned()
        } else {
            style
        };
        let bstyle = bibliography::selected_style(
            &bbl_items,
            &style,
            builder.bibstyle_set || matches!(style.as_str(), "numeric" | "author-year"),
            true,
        );
        if bstyle == "numeric" {
            bibliography::numeric_metadata(&mut bbl_items, None);
        }
        let resolved = tex2word_bib::render::resolve_citations(
            doc,
            &bbl_items,
            &bstyle,
            &mut builder.report,
            csl_path,
            &nocite,
        );
        if acm_numeric {
            bibliography::format_acm_citations(doc, &resolved);
        }
        builder
            .report
            .info("\\bibliography", "used the .bbl (formatted .bst output)");
        return Ok(());
    }

    let mut items: Dict<CSLItem> = Dict::new();
    for name in builder.bib_files.clone() {
        let candidates = if name.ends_with(".bib") {
            vec![name.clone()]
        } else {
            vec![name.clone(), format!("{name}.bib")]
        };
        let mut found = false;
        for cand in candidates {
            let path = pyos::join(base_dir, &[&cand]);
            if pyos::isfile(&path) {
                let text = pyos::read_text(&path, Errors::Strict)?;
                for (k, v) in tex2word_bib::bibtex::parse_bibtex(&text) {
                    items.insert(k, v);
                }
                found = true;
                break;
            }
        }
        if !found {
            builder.report.warn(
                "\\bibliography",
                format!("bibliography file not found: {name}"),
            );
        }
    }
    for (k, v) in builder.thebib_items.iter() {
        items.insert(k.clone(), v.clone());
    }
    if !items.is_empty()
        || !builder.bib_files.is_empty()
        || !builder.thebib_items.is_empty()
        || !nocite.is_empty()
    {
        tex2word_bib::render::resolve_citations(
            doc,
            &items,
            &style,
            &mut builder.report,
            csl_path,
            &nocite,
        );
    }
    Ok(())
}

/// Commands the converter itself handles (`\providecommand` keeps them):
/// `_known_commands()`, generated from the Python tables.
const KNOWN_COMMANDS: &[&str] = &[
    " ",
    "!",
    "#",
    "$",
    "%",
    "&",
    ",",
    "/",
    ":",
    ";",
    "@",
    "AA",
    "AE",
    "AddToShipoutPicture",
    "Autocite",
    "Checkmark",
    "CheckmarkBold",
    "Cite",
    "Citeauthor",
    "Citep",
    "Citet",
    "ClearShipoutPicture",
    "Cpageref",
    "Cref",
    "Crefrange",
    "Cross",
    "CrossBold",
    "DH",
    "DJ",
    "Description",
    "Envelope",
    "FloatBarrier",
    "HandLeft",
    "HandRight",
    "Huge",
    "L",
    "LARGE",
    "LaTeX",
    "LaTeXe",
    "Large",
    "Leftarrow",
    "NG",
    "Nameref",
    "O",
    "OE",
    "P",
    "Parencite",
    "PencilRight",
    "Phone",
    "RequirePackage",
    "Rightarrow",
    "S",
    "SS",
    "TH",
    "TeX",
    "Textcite",
    "XSolid",
    "XSolidBold",
    "XSolidBrush",
    "_",
    "aa",
    "acmnote",
    "addtocounter",
    "addtolength",
    "ae",
    "alpha",
    "approx",
    "ast",
    "author",
    "authornote",
    "authornotemark",
    "autocite",
    "autoref",
    "backmatter",
    "balance",
    "begingroup",
    "beta",
    "bf",
    "bfseries",
    "bgroup",
    "bigskip",
    "boldmath",
    "caption",
    "cdot",
    "cdots",
    "celsius",
    "centering",
    "chapter",
    "checkmark",
    "cite",
    "citealp",
    "citealt",
    "citeauthor",
    "citenum",
    "citenumber",
    "citep",
    "citet",
    "citeyear",
    "citeyearpar",
    "clearpage",
    "copyright",
    "cpageref",
    "cref",
    "crefrange",
    "dag",
    "date",
    "ddag",
    "definecolor",
    "deflength",
    "degree",
    "depth",
    "dh",
    "displaystyle",
    "dj",
    "documentclass",
    "dots",
    "egroup",
    "em",
    "emph",
    "emptyset",
    "endgroup",
    "eqref",
    "equiv",
    "euro",
    "exists",
    "fbox",
    "floatbarrier",
    "flq",
    "flqq",
    "flushbottom",
    "fontfamily",
    "fontsize",
    "footcite",
    "footnote",
    "footnotesize",
    "forall",
    "foreignlanguage",
    "frac",
    "framebox",
    "frenchspacing",
    "frontmatter",
    "frq",
    "frqq",
    "fussy",
    "gamma",
    "ge",
    "geq",
    "gets",
    "glq",
    "glqq",
    "graphicspath",
    "grq",
    "grqq",
    "guillemotleft",
    "guillemotright",
    "height",
    "hfill",
    "hl",
    "href",
    "hspace",
    "huge",
    "hypersetup",
    "hyphenation",
    "i",
    "ignorespaces",
    "in",
    "includegraphics",
    "indent",
    "infty",
    "it",
    "item",
    "itshape",
    "j",
    "l",
    "label",
    "labelcref",
    "land",
    "large",
    "ldots",
    "le",
    "leavevmode",
    "leftarrow",
    "leftrightarrow",
    "leq",
    "lnot",
    "lor",
    "mainmatter",
    "makeatletter",
    "makeatother",
    "makebox",
    "makecell",
    "maketitle",
    "mathbb",
    "mathbf",
    "mathcal",
    "mathrm",
    "mbox",
    "md",
    "mdseries",
    "medskip",
    "micro",
    "nameref",
    "ne",
    "neg",
    "neq",
    "newcommand",
    "newcounter",
    "newline",
    "newpage",
    "ng",
    "nobalance",
    "nobreakspace",
    "nohyphens",
    "noindent",
    "normalfont",
    "normalsize",
    "o",
    "oe",
    "ohm",
    "onecolumn",
    "otherlanguage",
    "pagebreak",
    "pagenumbering",
    "pageref",
    "pagestyle",
    "par",
    "paragraph",
    "parbox",
    "parencite",
    "part",
    "perthousand",
    "pounds",
    "protect",
    "providecommand",
    "qquad",
    "quad",
    "quotedblbase",
    "quotesinglbase",
    "raggedleft",
    "raggedright",
    "raisebox",
    "ref",
    "refstepcounter",
    "renewcommand",
    "resizebox",
    "rightarrow",
    "rm",
    "rmfamily",
    "rotatebox",
    "samepage",
    "sc",
    "scalebox",
    "scriptsize",
    "scshape",
    "section",
    "selectfont",
    "selectlanguage",
    "setcounter",
    "setenumerate",
    "setitemize",
    "setlength",
    "settodepth",
    "settoheight",
    "settopmatter",
    "settowidth",
    "sf",
    "sffamily",
    "sl",
    "slash",
    "sloppy",
    "slshape",
    "small",
    "smallskip",
    "smartcite",
    "sout",
    "sqrt",
    "ss",
    "st",
    "star",
    "stepcounter",
    "subparagraph",
    "subref",
    "subsection",
    "subsubsection",
    "text",
    "textasciicircum",
    "textasciitilde",
    "textbackslash",
    "textbar",
    "textbf",
    "textbullet",
    "textcelsius",
    "textcent",
    "textcite",
    "textdagger",
    "textdaggerdbl",
    "textdegree",
    "textdiv",
    "textdollar",
    "textellipsis",
    "textemdash",
    "textendash",
    "texteuro",
    "textgreater",
    "textit",
    "textless",
    "textmho",
    "textminus",
    "textmu",
    "textnumero",
    "textohm",
    "textonehalf",
    "textonequarter",
    "textonesuperior",
    "textparagraph",
    "textperiodcentered",
    "textperthousand",
    "textpm",
    "textquotedblleft",
    "textquotedblright",
    "textquoteleft",
    "textquoteright",
    "textregistered",
    "textrm",
    "textsc",
    "textsection",
    "textsf",
    "textsl",
    "textsterling",
    "textsubscript",
    "textsuperscript",
    "textthreequarters",
    "textthreesuperior",
    "texttimes",
    "texttrademark",
    "texttt",
    "texttwosuperior",
    "textyen",
    "th",
    "thead",
    "thispagestyle",
    "times",
    "tiny",
    "title",
    "to",
    "today",
    "totalheight",
    "tt",
    "ttfamily",
    "twocolumn",
    "typeout",
    "uline",
    "unboldmath",
    "underline",
    "unskip",
    "up",
    "upshape",
    "url",
    "usepackage",
    "uuline",
    "vfill",
    "vpageref",
    "vref",
    "vspace",
    "width",
    "xout",
    "xspace",
    "{",
    "}",
];

fn known_commands() -> std::collections::HashSet<String> {
    KNOWN_COMMANDS
        .iter()
        .copied()
        .chain([
            "sisetup",
            crate::heading_layout::MARKER,
            thuthesis::committee::SOURCE_MACRO,
            thuthesis::backmatter::SOURCE_MACRO,
            crate::conditionals::CONDITIONAL_SOURCE_MACRO,
        ])
        .map(str::to_string)
        .collect()
}

fn veto_unproven_committee_audit(
    committee: &mut thuthesis::committee::Prepared,
    audit_source: &str,
    base_dir: &str,
    is_thuthesis: bool,
) {
    if committee.native_context
        && !thuthesis::committee::prepare(audit_source, base_dir, is_thuthesis).native_context
    {
        committee.native_context = false;
        for call in committee.calls.values_mut() {
            if call.title.is_ok() {
                call.title = Err("an unproven conditional may override committee semantics; retaining the complete original environment".into());
            }
        }
    }
}

/// Bind each drawing figure to its TeX source before macro expansion. Local
/// registers and command definitions belong to TeX's drawing program; text
/// expansion can otherwise erase them. An explicit marker keeps the binding
/// intact even when intervening figures are removed or generated by macros.
fn preserve_drawing_sources(source: &str) -> (String, std::collections::HashMap<String, String>) {
    // Source-code examples can contain complete drawing figures. They must
    // never acquire a drawing-source marker or change their literal bytes.
    let (source, literals) = protect_literal_regions(source);
    let source = source.as_str();
    let begin =
        tex2word_ir::re::Regex::new(r"\\begin\{(figure\*?|wrapfigure\*?|marginfigure\*?)\}");
    let mut sources = std::collections::HashMap::new();
    let mut out = String::new();
    let mut pos = 0;
    while let Some(found) = begin.search_from(source, pos) {
        let end = format!("\\end{{{}}}", found.group_str(1));
        let Some(close) = source[found.end()..].find(&end).map(|i| found.end() + i) else {
            break;
        };
        let stop = close + end.len();
        let figure = &source[found.start()..stop];
        out.push_str(&source[pos..close]);
        if has_opaque_env(figure) {
            let id = sources.len().to_string();
            sources.insert(id.clone(), figure.to_string());
            out.push_str(&format!("\\texTwoWordDrawingSource{{{id}}}"));
        }
        out.push_str(&end);
        pos = stop;
    }
    out.push_str(&source[pos..]);
    for source in sources.values_mut() {
        *source = restore_literal_regions(std::mem::take(source), &literals);
    }
    (restore_literal_regions(out, &literals), sources)
}

/// Parse LaTeX `source` into an IR [`Document`] plus its conversion report.
///
/// `csl_path` is an optional `.csl` style for the citation pass. Errors are
/// I/O failures reading `\input` files or bibliographies.
pub fn parse_document(
    source: &str,
    base_dir: &str,
    csl_path: Option<&str>,
) -> io::Result<(Document, ConversionReport)> {
    parse_document_with_heading_owners(source, base_dir, csl_path, &[])
}

/// Convert a source annotated by the validated layout input. Only these opaque
/// IDs may acquire an IR owner; ordinary sources cannot forge marker ownership.
pub fn parse_document_with_heading_owners(
    source: &str,
    base_dir: &str,
    csl_path: Option<&str>,
    heading_owners: &[String],
) -> io::Result<(Document, ConversionReport)> {
    let mut report = ConversionReport::new();
    let prepared = preprocess_with_conditionals(source, base_dir)?;
    let mut conditional_sources = prepared.conditional_sources;
    let unproven_external_definitions = prepared.unproven_external_definitions;
    let preprocessed = prepared.source;
    let (preprocessed, drawing_sources) = preserve_drawing_sources(&preprocessed);
    let (preprocessed, input_listings) = crate::input_listings::extract(&preprocessed, base_dir);
    // Restored source is for negative proof checks only. Neither arm of an
    // unknown conditional may enter macro expansion or native-content parsing.
    let audit_preprocessed =
        crate::conditionals::restore_conditional_sources(&preprocessed, &conditional_sources);
    let mut abstract_semantics = DOCCLASS_RE
        .search(&preprocessed)
        .filter(|m| pystr::strip(m.group_str(1)) == "thuthesis")
        .map(|_| thuthesis::abstracts::inspect(&audit_preprocessed, base_dir));
    let mut class_pages = DOCCLASS_RE
        .search(&preprocessed)
        .filter(|m| pystr::strip(m.group_str(1)) == "thuthesis")
        .map(|_| thuthesis::pages::inspect(&audit_preprocessed, base_dir));
    let mut covers = DOCCLASS_RE
        .search(&preprocessed)
        .filter(|m| pystr::strip(m.group_str(1)) == "thuthesis")
        .map(|_| thuthesis::cover::inspect(&audit_preprocessed, base_dir));
    let mut chapter_semantics = chapter_pagination::inspect(&audit_preprocessed, base_dir);
    let mut chapter_heading_style =
        chapter_pagination::inspect_heading_style(&audit_preprocessed, base_dir);
    let mut contents_semantics = abstract_semantics
        .as_ref()
        .map(|_| thuthesis::abstracts::inspect_contents(&audit_preprocessed, base_dir));
    let mut list_semantics = DOCCLASS_RE
        .search(&preprocessed)
        .filter(|m| pystr::strip(m.group_str(1)) == "thuthesis")
        .map(|_| thuthesis::abstracts::inspect_lists(&audit_preprocessed, base_dir));
    let mut known = known_commands();
    if DOCCLASS_RE
        .search(&preprocessed)
        .is_some_and(|m| frontmatter::is_cas_class(pystr::strip(m.group_str(1))))
    {
        known.extend(
            frontmatter::CAS_COMMANDS
                .iter()
                .map(|(name, _)| name.to_string()),
        );
    }
    let is_thuthesis = DOCCLASS_RE
        .search(&preprocessed)
        .is_some_and(|m| pystr::strip(m.group_str(1)) == "thuthesis");
    if is_thuthesis {
        known.insert("thusetup".into());
    }
    let mut backmatter = thuthesis::backmatter::prepare(&preprocessed, base_dir, is_thuthesis);
    if audit_preprocessed != preprocessed {
        thuthesis::backmatter::recheck(&mut backmatter, &audit_preprocessed, base_dir);
    }
    let mut committee = thuthesis::committee::prepare(&backmatter.source, base_dir, is_thuthesis);
    if audit_preprocessed != preprocessed {
        veto_unproven_committee_audit(&mut committee, &audit_preprocessed, base_dir, is_thuthesis);
    }
    let expanded = expand_macros_known(&committee.source, base_dir, &known);
    let expanded = crate::conditionals::isolate_definition_queries(
        &expanded,
        &mut conditional_sources,
        unproven_external_definitions,
    );
    let expanded = replace_inline_tikz(&expanded);
    let (expanded, thuthesis_math_style_unknown) =
        crate::conditionals::resolve_thuthesis_math_style(&audit_preprocessed, &expanded, base_dir);
    if thuthesis_math_style_unknown {
        report.warn(
            "thuthesis-math-style",
            "cannot prove thuthesis math-style at differential-operator use time; preserving raw conditionals",
        );
    }
    // \newcounter values: \arabic{c}, \thec, ...
    let expanded = crate::counters::resolve_counters(&expanded);
    // after expansion, so macro-generated \vskip/\faX are cleaned up too
    let expanded = normalize_spacing_and_icons(&expanded);
    let expanded = crate::conditionals::isolate_definition_queries(
        &expanded,
        &mut conditional_sources,
        unproven_external_definitions,
    );
    let audit_expanded =
        crate::conditionals::restore_conditional_sources(&expanded, &conditional_sources);
    thuthesis::backmatter::recheck(&mut backmatter, &audit_expanded, base_dir);
    if audit_expanded != expanded {
        // Expansion may have generated another source island. These checks
        // can only veto an earlier proof, never establish one from both arms.
        abstract_semantics = abstract_semantics.map(|proof| {
            proof.and_then(|()| thuthesis::abstracts::inspect(&audit_expanded, base_dir))
        });
        class_pages = class_pages.map(|proof| {
            proof.and_then(|pages| {
                thuthesis::pages::inspect(&audit_expanded, base_dir).map(|_| pages)
            })
        });
        covers = covers.map(|proof| {
            proof.and_then(|cover| {
                thuthesis::cover::inspect(&audit_expanded, base_dir).map(|_| cover)
            })
        });
        chapter_semantics = chapter_semantics.and_then(|parity| {
            chapter_pagination::inspect(&audit_expanded, base_dir).map(|_| parity)
        });
        chapter_heading_style = chapter_heading_style.and_then(|style| {
            chapter_pagination::inspect_heading_style(&audit_expanded, base_dir).map(|_| style)
        });
        contents_semantics = contents_semantics.map(|proof| {
            proof.and_then(|()| thuthesis::abstracts::inspect_contents(&audit_expanded, base_dir))
        });
        list_semantics = list_semantics.map(|proof| {
            proof.and_then(|()| thuthesis::abstracts::inspect_lists(&audit_expanded, base_dir))
        });
    }
    let expanded =
        crate::conditionals::materialize_conditional_sources(&expanded, &mut conditional_sources);
    let (body, preamble) = split_document(&expanded);
    // \newtheorem declarations may live in a \usepackage'd local .sty
    let theorem_src = format!("{expanded}\n{}", local_package_sources(source, base_dir));
    let (custom_theorems, unnumbered_theorems, shared_counters) = collect_newtheorems(&theorem_src);
    let (tcb_envs, tcb_styles) = collect_tcolorbox_defs(&theorem_src);
    let theorem_names: Vec<String> = custom_theorems.keys().cloned().collect();
    let tcb_specs: Vec<(String, String)> = tcb_envs
        .iter()
        .map(|(n, e)| (n.clone(), tcb_argspec(e)))
        .collect();
    let doc_class = DOCCLASS_RE.search(&expanded).map_or_else(
        || "article".to_string(),
        |m| pystr::strip(m.group_str(1)).to_string(),
    );
    let mut ctx = build_context(&theorem_names, &tcb_specs);
    if backmatter.native_context || !backmatter.calls.is_empty() {
        ctx.add_context_category(
            "audited-thuthesis-backmatter",
            [],
            [EnvironmentSpec::new(thuthesis::backmatter::NATIVE_ENV, "[")],
            [],
            true,
        );
    }
    if committee.native_context || !committee.calls.is_empty() {
        ctx.add_context_category(
            "audited-thuthesis-committee",
            [],
            [EnvironmentSpec::new("committee", "[")],
            [],
            true,
        );
    }
    frontmatter::configure_context(&mut ctx, &doc_class);
    let ctx = Arc::new(ctx);
    let walker = LatexWalker::new(body, ctx.clone());
    let (nodes, _, _) = walker
        .get_latex_nodes(0, &Stop::default(), &ParsingState::default())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{e:?}")))?;

    let mut builder = Builder::new(report);
    builder.heading_owners = heading_owners.iter().cloned().collect();
    builder.article_twocolumn_abstract = article_abstract::proves_stock_two_column_article(
        &preprocessed,
        &audit_preprocessed,
        &expanded,
        base_dir,
    );
    builder.article_columns = if builder.article_twocolumn_abstract {
        2
    } else {
        1
    };
    builder.char_default_fonts =
        char_fonts::default_typewriter(&preprocessed, &expanded, base_dir, &doc_class);
    builder.units_quantity_syntax = uses_units_package(&preprocessed, base_dir);
    builder.siunitx_ranges = siunitx_ranges::RangeState::from_source(
        &audit_preprocessed,
        &audit_expanded,
        &preamble,
        base_dir,
        &doc_class,
        ctx.clone(),
    );
    let title_style = title_style::from_source(source, base_dir);
    builder.title_style = title_style.clone();
    builder.drawing_sources = drawing_sources;
    builder.conditional_sources = conditional_sources;
    builder.input_listings = input_listings;
    builder.thuthesis_committee_calls = committee.calls;
    builder.thuthesis_backmatter_calls = backmatter.calls;
    builder.ctx = Some(ctx.clone());
    for (k, v) in custom_theorems.iter() {
        builder.theorem_envs.insert(k.clone(), v.clone());
    }
    builder.unnumbered_theorems = unnumbered_theorems;
    builder.theorem_counters = resolve_theorem_counters(&custom_theorems, &shared_counters);
    builder.theorem_within = collect_theorem_within(&theorem_src);
    builder.box_envs = collect_tcolorbox_envs(&theorem_src); // \newtcolorbox callouts
    builder.tcb_envs = tcb_envs;
    builder.tcb_styles = tcb_styles;
    builder.box_styles = collect_mdframed_envs(&theorem_src); // \newmdenv callouts
    let styled: Vec<String> = builder.box_styles.keys().cloned().collect();
    builder.box_envs.extend(styled);
    builder.book_mode = is_book_class(&expanded);
    if doc_class == "acmart" {
        let options = DOCCLASS_RE.search(&expanded).map_or("", |m| m.group_str(0));
        builder.acm_sigconf = frontmatter::AcmSigconf::from_class_call(options);
    }
    builder.doc_class = doc_class;
    if let Some(proof) = covers {
        match proof {
            Ok(cover) => builder.thuthesis_cover = Some(cover),
            Err(reason) => builder.thuthesis_cover_warning = Some(reason),
        }
    }
    if let Some(proof) = class_pages {
        match proof {
            Ok(pages) => builder.thuthesis_pages = Some(pages),
            Err(reason) => {
                if thuthesis::pages::source_has_pages(&preprocessed) {
                    builder.report.warn(
                        "thuthesis-class-page",
                        format!("{reason}; class-generated pages remain unproven"),
                    );
                }
                builder.thuthesis_pages_warning = Some(reason);
            }
        }
    }
    builder.chapter_page_break_before = chapter_semantics.is_ok();
    builder.chapter_heading_style = chapter_heading_style.as_ref().ok().copied();
    if chapter_pagination::source_has_chapter(&preprocessed) {
        if let Err(reason) = chapter_heading_style {
            builder.report.warn("chapter-heading-style", format!("{reason}; keeping the source title as a native heading without synthesizing its chapter label or layout"));
        }
    }
    let chapter_warning = match chapter_semantics {
        Ok(true) => Some("native chapter page starts are preserved; right-page placement and parity-dependent blank pages are not implemented".to_string()),
        Ok(false) => None,
        Err(reason) => Some(format!("{reason}; preserving chapter content without guessing pagination")),
    };
    if chapter_pagination::source_has_chapter(&preprocessed) {
        if let Some(warning) = chapter_warning {
            builder.report.warn("chapter-pagination", warning);
        }
    } else {
        builder.chapter_pagination_warning = chapter_warning;
    }
    if let Some(proof) = contents_semantics {
        let proof = proof.and_then(|()| {
            if thuthesis::abstracts::expanded_contents_override(&expanded) {
                Err(
                    "macro-generated survey/translation may locally change contents to a section"
                        .to_string(),
                )
            } else {
                Ok(())
            }
        });
        builder.contents_page_break_before = proof.as_ref().ok().map(|()| true);
        let warning = proof
            .err()
            .map(|reason| format!("{reason}; preserving contents without guessing pagination"));
        if thuthesis::abstracts::source_has_contents(&preprocessed) {
            if let Some(warning) = warning {
                builder.report.warn("toc-pagination", warning);
            }
        } else {
            builder.contents_pagination_warning = warning;
        }
    }
    if let Some(proof) = list_semantics {
        builder.list_page_break_before = proof.as_ref().ok().map(|()| true);
        let warning = proof.err().map(|reason| {
            format!("{reason}; preserving figure/table lists without guessing pagination")
        });
        if thuthesis::abstracts::source_has_lists(&preprocessed)
            || thuthesis::abstracts::source_has_lists(&expanded)
        {
            if let Some(warning) = warning {
                builder.report.warn("toc-pagination", warning);
            }
        } else {
            builder.list_pagination_warning = warning;
        }
    }
    if let Some(proof) = abstract_semantics {
        let proof = proof.and_then(|()| {
            if thuthesis::abstracts::expanded_translation(&expanded) {
                Err(
                    "macro-generated translation may locally change abstract to a section"
                        .to_string(),
                )
            } else {
                Ok(())
            }
        });
        builder.thuthesis_abstract_semantics = proof.is_ok();
        builder.thuthesis_abstract_warning = proof.err();
    }
    bibliography::configure(&preprocessed, base_dir, &mut builder);
    if builder.acm_sigconf.is_some() {
        fill_meta_from_preamble_calls(
            &preamble,
            &ctx,
            &mut builder,
            &[],
            Some(frontmatter::ACM_TOPMATTER_COMMANDS),
        );
    }
    if frontmatter::is_cas_class(&builder.doc_class) {
        frontmatter::seed_cas_named_marks(&mut builder.cas_frontmatter, &expanded);
    }
    if matches!(builder.doc_class.as_str(), "letter" | "moderncv") {
        // sender address / signature / CV contact lines live in the preamble
        fill_meta_from_preamble_calls(
            &preamble,
            &ctx,
            &mut builder,
            &[],
            Some(&[
                "address",
                "signature",
                "name",
                "title",
                "phone",
                "mobile",
                "homepage",
                "social",
                "extrainfo",
                "email",
            ]),
        );
    }
    collect_subjclass_names(source, &mut builder.subjclass_names); // before \@namedef is expanded
    collect_color_defs(&expanded, &mut builder.colors); // \definecolor/\colorlet
    collect_acronyms(&expanded, &mut builder.acronyms); // \newacronym
    builder.glossary = glossary::Glossary::from_source(&expanded);
    // A class-level teaser figure declared in the preamble leads the body
    let mut blocks = preamble_conditional_blocks(&preamble, &ctx, &mut builder);
    blocks.extend(preamble_teaser_blocks(&preamble, &ctx, &mut builder));
    let body_blocks = builder.blocks(&nodes);
    blocks.append(&mut builder.acm_teasers);
    blocks.extend(builder.flush_root_spanning_floats(body_blocks));

    // (Python fills `doc.meta`, which is `builder.meta`: fill it in place)
    fill_meta_from_preamble(&preamble, &ctx, &mut builder);
    builder.finish_acm_authors();
    // The article title uses \today by default; local title renderers (for
    // example conference styles) may deliberately omit the date entirely.
    if builder.meta.date.is_none()
        && builder.meta.title.as_ref().is_some_and(|t| !t.is_empty())
        && builder.doc_class != "moderncv"
        && title_uses_default_date(source, base_dir)
    {
        builder.meta.date = Some(default_date(source, &mut builder));
    }
    let mut doc = Document {
        blocks,
        meta: std::mem::take(&mut builder.meta),
        book: builder.book_mode,
        ..Document::default()
    };
    // labels and \footnotemark contents set after their nodes were built
    builder.resolve_slots(&mut doc.blocks, &mut doc.meta);
    if let (Some(abstract_), Some(label)) = (&mut doc.meta.abstract_, title_style.abstract_heading)
    {
        abstract_.insert(
            0,
            Block::Paragraph(tex2word_ir::Paragraph {
                inlines: vec![Inline::Emphasis(tex2word_ir::Emphasis {
                    inlines: vec![Inline::text(label)],
                    kind: "bold".into(),
                })],
                align: Some("center".into()),
                indent: None,
            }),
        );
    }
    doc.label_aliases = builder.label_aliases.clone();
    collect_bib_resources(&preamble, &mut builder); // biblatex \addbibresource
    detect_bib_style(&preamble, &mut builder); // biblatex/natbib author-year option
    if doc.meta.language.is_none() {
        doc.meta.language = detect_language(&preamble); // babel/polyglossia
    }
    // fontspec/xeCJK \setmainfont / \setCJK*font
    if let Some(f) = font_cmd(&preamble, "setmainfont") {
        doc.meta.main_font = Some(f);
    } else if builder.acm_sigconf.is_some() {
        // Widely installed serif fallback for the class's Libertine body.
        doc.meta.main_font = Some("Times New Roman".into());
    }
    if let Some(f) = font_cmd(&preamble, "setCJKmainfont") {
        doc.meta.cjk_main_font = Some(f);
    }
    if let Some(f) = font_cmd(&preamble, "setCJKsansfont") {
        doc.meta.cjk_sans_font = Some(f);
    }
    if let Some(f) = font_cmd(&preamble, "setCJKmonofont") {
        doc.meta.cjk_mono_font = Some(f);
    }
    doc.meta.columns =
        detect_columns(&expanded).max(if builder.acm_sigconf.is_some() { 2 } else { 1 });
    let acm_numeric = builder.acm_sigconf.is_some()
        && builder.bib_style == "ACM-Reference-Format"
        && csl_path.is_none()
        && acm_default_citations(&expanded);
    resolve_bibliography(&mut doc, acm_numeric, &mut builder, base_dir, csl_path)?;
    Ok((doc, builder.report))
}

fn title_uses_default_date(source: &str, base_dir: &str) -> bool {
    let definitions = format!("{}\n{source}", local_package_sources(source, base_dir));
    let (macros, _) = collect_macros(&definitions);
    let Some(title) = macros.get("@maketitle").or_else(|| macros.get("maketitle")) else {
        // IEEEtran's built-in title does not inherit article's default
        // date. An explicit local title definition below remains authoritative.
        return !DOCCLASS_RE.search(source).is_some_and(|m| {
            let class = pystr::strip(m.group_str(1));
            matches!(class, "IEEEtran" | "acmart") || frontmatter::is_cas_class(class)
        });
    };
    title.body.contains("\\@date") || title.body.contains("\\today")
}
