"""Capture evaluated TeX layout without changing the authoritative PDF build.

This is a local evaluation probe, not a TeX interpreter or an untrusted-code
sandbox. The original build remains the reference; an isolated additional pass
uses its auxiliary state and records layout snapshots at execution hooks.
"""
from __future__ import annotations

import hashlib
import json
import re
from collections import Counter
from decimal import Decimal
from pathlib import Path
import shutil

try:
    import heading_layout
    import run_files
except ModuleNotFoundError as error:
    # Standalone diagnostic probes can load this file by absolute path without
    # putting the workbench on sys.path. Keep their import context untouched.
    if error.name not in {"heading_layout", "run_files"}:
        raise
    import importlib.util

    def _sibling(name):
        spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(f"{name}.py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    heading_layout = _sibling("heading_layout")
    run_files = _sibling("run_files")


AUX_SUFFIXES = frozenset((".aux", ".bbl", ".bcf", ".out", ".toc", ".lof", ".lot",
                          ".nav", ".snm", ".run.xml"))
FIELDS = ("paper_width_sp", "paper_height_sp", "text_width_sp", "text_height_sp",
          "left_sp", "top_sp", "right_sp", "bottom_sp", "even_left_sp", "column_width_sp",
          "column_sep_sp", "font_size_sp", "baseline_skip_sp", "marginpar_width_sp",
          "marginpar_sep_sp", "parskip_sp", "parindent_sp", "footskip_sp", "two_sided")
CAPTURES = frozenset(("begindocument/end", "cmd/maketitle/after", "para/begin",
                      "shipout/before", "enddocument"))
HEADING_ROLES = ("section", "subsection", "subsubsection", "paragraph", "subparagraph")
LIMITATIONS = [
    "One representative normal outer-paragraph layout is applied to Word; arbitrary mixed layouts are not reconstructed.",
    "Physical paper dimensions are bound to a uniform, unrotated reference PDF with zero-origin MediaBox, matching CropBox and unit UserUnit; other page boxes remain unavailable.",
    "Representative paragraphs must be outer, outside maketitle, and in the document environment; other environment snapshots remain diagnostic only.",
    "Paragraph spacing/indent defaults come from the initial normal-size state; local changes are not reconstructed by this snapshot.",
    "TeX font family names are not mapped to installed Word fonts by this probe.",
    "Typography records NFSS nominal sizes and, when available, the selected horizontal LuaTeXja font size; other CJK engines and physical font substitution remain unmeasured.",
    "The normal typography role describes the initial naturally selected normal-size default, not arbitrary later local font changes.",
    "Heading indentation records the executed afterindent flag only with an unchanged native afterheading handler and no observed group-state mismatch; custom handlers/hooks remain unknown.",
    "Margin-note dimensions are measured; this does not implement native Word margin notes.",
]


def project_files(project):
    """Bind the complete lookup namespace, including files not read this run.

    An unused newly added local article.cls can shadow yesterday's system
    class. Binding only recorder inputs would miss that change.
    """
    project = Path(project).resolve()
    result = []
    for path in sorted(project.rglob("*")):
        if ".git" in path.relative_to(project).parts:
            continue
        if path.is_symlink():
            raise ValueError(f"symlink in resolved-layout project inventory: {path}")
        if path.is_file():
            result.append({"path": path.relative_to(project).as_posix(), "sha256": run_files.sha256(path)})
        elif not path.is_dir():
            raise ValueError(f"nonregular resolved-layout project inventory entry: {path}")
    return result


def _wrapper(main_name):
    # Braces/newlines cannot be quoted safely by this small wrapper. Refuse
    # rather than modifying or attempting to execute a filename as TeX code.
    if any(character in main_name for character in "{}%\\^\n\r"):
        raise ValueError("resolved-layout probe cannot quote this main filename")
    values = {
        "paper_width_sp": r"\number\paperwidth",
        "paper_height_sp": r"\number\paperheight",
        "text_width_sp": r"\number\textwidth",
        "text_height_sp": r"\number\textheight",
        "left_sp": r"\number\dimexpr1in+\hoffset+\oddsidemargin\relax",
        "top_sp": r"\number\dimexpr1in+\voffset+\topmargin+\headheight+\headsep\relax",
        "right_sp": r"\number\dimexpr\paperwidth-1in-\hoffset-\oddsidemargin-\textwidth\relax",
        "bottom_sp": r"\number\dimexpr\paperheight-1in-\voffset-\topmargin-\headheight-\headsep-\textheight\relax",
        "even_left_sp": r"\number\dimexpr1in+\hoffset+\evensidemargin\relax",
        "column_width_sp": r"\number\columnwidth",
        "column_sep_sp": r"\number\columnsep",
        "font_size_sp": r"\lTwoWNormalFontSize",
        "baseline_skip_sp": r"\lTwoWNormalBaselineSkip",
        "marginpar_width_sp": r"\number\marginparwidth",
        "marginpar_sep_sp": r"\number\marginparsep",
        "parskip_sp": r"\number\dimexpr\parskip\relax",
        "parindent_sp": r"\number\parindent",
        "footskip_sp": r"\number\footskip",
        # An unused evensidemargin can differ even in a one-sided class.
        # Observe the executed page-side flag before interpreting that value.
        "two_sided": r"\if@twoside1\else0\fi",
    }
    def writes(keys):
        return "\n".join(r"\immediate\write\lTwoWLayout{" + key + "=" + values[key] + "}"
                         for key in keys)
    # Observe fonts only after the source has selected them. No extra font
    # commands are executed; the PDF noninterference guard remains decisive.
    typography_hooks = ""
    for role in ("normal", "footnote", "title", "author", "date", "section", "subsection",
                 "subsubsection", "paragraph", "subparagraph"):
        typography_hooks += r"\expandafter\let\csname lTwoWRole@" + role + r"\endcsname\@empty" + "\n"
        if role in HEADING_ROLES:
            typography_hooks += r"\expandafter\let\csname lTwoWIndentRole@" + role + r"\endcsname\@empty" + "\n"
    # Generic cmd/section/after hooks cannot safely wrap @ifstar's delayed
    # argument scanning. Append observation to @startsection's style argument
    # instead, so both displayed and run-in headings select their own font.
    typography_hooks += (r"\AddToHook{begindocument/end}[latex2word-typography]{" +
                         r"\@ifundefined{@startsection}{}{\let\lTwoWSourceStartSection\@startsection" +
                         r"\def\@startsection#1#2#3#4#5#6{" +
                         r"\lTwoWSourceStartSection{#1}{#2}{#3}{#4}{#5}{#6\lTwoWTypeSample{#1}}}" +
                         r"\let\lTwoWObservedStartSection\@startsection}}" + "\n")
    # Inject the observer into the content argument, so any font selection in
    # the class's makefntext wrapper has already executed when it is sampled.
    # Do not call footnotesize: custom classes may select a different font.
    typography_hooks += (r"\AddToHook{begindocument/end}[latex2word-typography-footnote]{" +
                         r"\@ifundefined{@makefntext}{}{\let\lTwoWSourceMakeFnText\@makefntext" +
                         r"\long\def\@makefntext#1{\lTwoWSourceMakeFnText{\lTwoWTypeSample{footnote}#1}}" +
                         r"\let\lTwoWObservedMakeFnText\@makefntext}}" + "\n")
    # Some real sources declare title/author after begin{document}, replacing
    # any earlier command hook. Wrap the final definitions just before use.
    for command, role in (("@title", "title"), ("@author", "author"), ("@date", "date")):
        saved, wrapped = "lTwoWSource" + role, "lTwoWWrapped" + role
        slash = chr(92)
        wrap = (r"\ifx" + slash + command + slash + wrapped + r"\else\let" + slash + saved + slash + command +
                r"\let" + slash + command + slash + wrapped + r"\fi")
        # REVTeX unpacks @author as grouped fields and checks @date for
        # emptiness before adding parentheses. Keep both token lists intact.
        if role in ("author", "date"):
            wrap = r"\ifdefined\@author@cleared\else" + wrap + r"\fi"
        typography_hooks += (r"\protected\def" + slash + wrapped + r"{\lTwoWTypeSample{" + role + "}" + slash + saved + "}\n" +
                             r"\AddToHook{cmd/maketitle/before}[latex2word-typography-" + role + "]{" + wrap + "}\n")
    return (r"\makeatletter" + "\n" + r"\newwrite\lTwoWLayout" + "\n" +
            r"\newwrite\lTwoWTypography" + "\n" +
            r"\newif\iflTwoWActive\newif\iflTwoWInTitle\newif\iflTwoWSectionObserverLost\newif\iflTwoWFootnoteObserverLost\newif\iflTwoWIndentObserverLost" + "\n" +
            # Save the kernel mechanism before the source loads any class or
            # hooks. A custom afterheading implementation may ignore/change
            # the flag after this style observation; do not infer its result.
            r"\let\lTwoWKernelAfterHeading\@afterheading" + "\n" +
            r"\def\lTwoWIndentUnknown{\iflTwoWActive\iflTwoWIndentObserverLost\else" +
            r"\global\lTwoWIndentObserverLosttrue\immediate\write\lTwoWTypography{unobserved=heading-indent}\fi\fi}" + "\n" +
            r"\def\lTwoWCheckHeadingIndent{\iflTwoWActive" +
            r"\ifx\@afterheading\lTwoWKernelAfterHeading" +
            r"\if@afterindent\ifnum\lTwoWExpectedHeadingIndent=1\relax\else\lTwoWIndentUnknown\fi" +
            r"\else\ifnum\lTwoWExpectedHeadingIndent=0\relax\else\lTwoWIndentUnknown\fi\fi" +
            r"\else\lTwoWIndentUnknown\fi\fi}" + "\n" +
            r"\def\lTwoWIndentSample#1{\ifcsname lTwoWIndentRole@#1\endcsname" +
            r"\ifx\@afterheading\lTwoWKernelAfterHeading\iflTwoWIndentObserverLost\else" +
            r"\if@afterindent\gdef\lTwoWExpectedHeadingIndent{1}\else\gdef\lTwoWExpectedHeadingIndent{0}\fi" +
            r"\immediate\write\lTwoWTypography{after_heading_indent=\lTwoWExpectedHeadingIndent}" +
            # The heading style normally runs in a group. Check its exit too:
            # a local flag assignment is not the following paragraph's flag.
            r"\aftergroup\lTwoWCheckHeadingIndent\fi\else\lTwoWIndentUnknown\fi\fi}" + "\n" +
            # A later redefinition can remove the observer entirely. Retain
            # earlier samples as diagnostics, but never claim full coverage.
            r"\def\lTwoWCheckSectionObserver{\iflTwoWActive\iflTwoWSectionObserverLost\else" +
            r"\ifcsname lTwoWObservedStartSection\endcsname" +
            r"\ifx\@startsection\lTwoWObservedStartSection\else" +
            r"\global\lTwoWSectionObserverLosttrue" +
            r"\immediate\write\lTwoWTypography{unobserved=sectioning}\fi\fi\fi" +
            r"\iflTwoWInTitle\else\iflTwoWFootnoteObserverLost\else\ifcsname lTwoWObservedMakeFnText\endcsname" +
            r"\ifx\@makefntext\lTwoWObservedMakeFnText\else" +
            r"\global\lTwoWFootnoteObserverLosttrue" +
            r"\immediate\write\lTwoWTypography{unobserved=footnote}\fi\fi\fi\fi" +
            r"\ifx\@afterheading\lTwoWKernelAfterHeading\else\lTwoWIndentUnknown\fi\fi}" + "\n" +
            # Read the font already selected by LuaTeXja. In particular, do
            # not select a font, infer a class scale or substitute JFM width
            # for actual font size. Other engines/directions remain absent.
            r"\def\lTwoWCjkSample{\ifdefined\directlua\directlua{" +
            "local ltj = luatexja; local attrs = luatexbase and luatexbase.attributes; " +
            "if ltj and ltj.direction and ltj.dir_table and type(ltj.direction.get_dir_count) == 'function' and " +
            "ltj.direction.get_dir_count() == ltj.dir_table.dir_yoko then " +
            "local attr = attrs and attrs['ltj@curjfnt']; " +
            "local id = attr and tex.getattribute(attr); local selected = id and font.getfont(id); " +
            "if selected and type(selected.size) == 'number' and selected.size > 0 and selected.size < 1073741824 then " +
            "tex.sprint(string.char(92)..'immediate'..string.char(92)..'write'..string.char(92).." +
            "'lTwoWTypography{cjk_font_size_sp='..math.floor(selected.size)..'}') end end}" +
            r"\fi}" + "\n" +
            r"\def\lTwoWTypeSample#1{\iflTwoWActive\ifcsname lTwoWRole@#1\endcsname" +
            r"\immediate\write\lTwoWTypography{role=#1}" +
            r"\immediate\write\lTwoWTypography{font_size_sp=\number\dimexpr\f@size pt\relax}" +
            r"\immediate\write\lTwoWTypography{baseline_skip_sp=\number\baselineskip}" +
            r"\immediate\write\lTwoWTypography{series=\f@series}" +
            r"\immediate\write\lTwoWTypography{shape=\f@shape}\lTwoWCjkSample\lTwoWIndentSample{#1}\fi\fi}" + "\n" +
            # Observe a normal-size selection that the source already makes.
            # Calling normalsize while sampling a bold/sans heading allocates
            # an otherwise unused font, renumbering later PDF font resources.
            r"\def\lTwoWRememberNormal{" +
            r"\xdef\lTwoWNormalFontSize{\number\dimexpr\f@size pt\relax}" +
            r"\xdef\lTwoWNormalBaselineSkip{\number\baselineskip}}" + "\n" +
            # Generic cmd hooks are activated only after the document's first
            # normalsize call. Wrap the final preamble definition just before
            # that natural call, and record only after its actual execution.
            r"\AddToHook{begindocument/before}[latex2word-resolved-layout]{" +
            r"\let\lTwoWSourceNormalSize\normalsize" +
            r"\protected\def\normalsize{\lTwoWSourceNormalSize\lTwoWRememberNormal}}" + "\n" +
            r"\def\lTwoWSnapshot#1{\immediate\write\lTwoWLayout{capture=#1}\immediate\write\lTwoWLayout{environment=\@currenvir}" + "\n" +
            writes(values) + "\n" + r"}" + "\n" +
            r"\AddToHook{begindocument/end}[latex2word-resolved-layout]{" + "\n" +
            r"\immediate\openout\lTwoWLayout=resolved-layout.raw" +
            r"\immediate\openout\lTwoWTypography=resolved-typography.raw\global\lTwoWActivetrue" + "\n" +
            r"\lTwoWSnapshot{begindocument/end}" +
            r"\ifnum\number\dimexpr\f@size pt\relax=\lTwoWNormalFontSize\relax\lTwoWTypeSample{normal}\fi}" + "\n" +
            r"\AddToHook{cmd/maketitle/before}[latex2word-resolved-layout]{\global\lTwoWInTitletrue}" + "\n" +
            r"\AddToHook{cmd/maketitle/after}[latex2word-resolved-layout]{\global\lTwoWInTitlefalse\iflTwoWActive\lTwoWSnapshot{cmd/maketitle/after}\fi}" + "\n" +
            r"\AddToHook{para/begin}[latex2word-resolved-layout]{\lTwoWCheckSectionObserver\iflTwoWActive\iflTwoWInTitle\else\ifinner\else\lTwoWSnapshot{para/begin}\fi\fi\fi}" + "\n" +
            typography_hooks +
            r"\AddToHook{shipout/before}[latex2word-resolved-layout]{\lTwoWCheckSectionObserver\iflTwoWActive\lTwoWSnapshot{shipout/before}\fi}" + "\n" +
            r"\AddToHook{enddocument}[latex2word-resolved-layout]{\lTwoWCheckSectionObserver\iflTwoWActive\lTwoWSnapshot{enddocument}\fi}" + "\n" +
            r"\AddToHook{enddocument/afterlastpage}[latex2word-resolved-layout]{\global\lTwoWActivefalse\immediate\closeout\lTwoWLayout\immediate\closeout\lTwoWTypography}" + "\n" +
            r"\makeatother" + "\n" +
            r"\input{\detokenize{" + main_name + "}}\n").replace("\n", "%\n")


def _validate_snapshot(result):
    if set(result) != set(FIELDS):
        raise ValueError("incomplete resolved-layout probe output")
    for key in ("paper_width_sp", "paper_height_sp", "text_width_sp", "text_height_sp",
                "column_width_sp", "font_size_sp", "baseline_skip_sp"):
        if not 0 < result[key] < (1 << 30):
            raise ValueError(f"out-of-range resolved-layout field: {key}")
    if result["two_sided"] not in (0, 1):
        raise ValueError("invalid executed page-side flag: two_sided")
    # REVTeX deliberately disables LaTeX's @twocolumn flag. The evaluated
    # geometric relation also handles classes which activate columns at title.
    numerator = result["text_width_sp"] + result["column_sep_sp"]
    denominator = result["column_width_sp"] + result["column_sep_sp"]
    columns = round(numerator / denominator) if denominator > 0 else 0
    if not 1 <= columns <= 8 or abs(numerator - columns * denominator) > columns * 4:
        raise ValueError("column width does not describe equal-width text columns")
    return {**result, "two_sided": bool(result["two_sided"]), "columns": columns}


def parse_raw(path):
    if Path(path).stat().st_size > 32 * 1024 * 1024:
        raise ValueError("resolved-layout probe output exceeds 32 MiB limit")
    snapshots, current, capture, environment = [], {}, None, None
    for line in Path(path).read_text(encoding="ascii").splitlines():
        key, separator, value = line.partition("=")
        if key == "capture" and value in CAPTURES:
            if capture is not None:
                snapshots.append({"capture": capture, "environment": environment, "layout": _validate_snapshot(current)})
            current, capture, environment = {}, value, None
            continue
        if key == "environment" and separator and environment is None and capture is not None:
            environment = value
            continue
        if key not in FIELDS or key in current or not separator or capture is None:
            raise ValueError("invalid or duplicate resolved-layout probe field")
        try:
            current[key] = int(value)
        except ValueError as error:
            raise ValueError(f"noninteger resolved-layout probe field: {key}") from error
    if capture is None:
        raise ValueError("resolved-layout probe captured no execution state")
    snapshots.append({"capture": capture, "environment": environment, "layout": _validate_snapshot(current)})
    return snapshots


def select_layout(snapshots):
    all_paragraphs = [snapshot for snapshot in snapshots if snapshot["capture"] == "para/begin"]
    paragraphs = [snapshot for snapshot in all_paragraphs if snapshot.get("environment") == "document"]
    choices = paragraphs or [snapshot for snapshot in snapshots if snapshot["capture"] == "begindocument/end"]
    if not choices:
        raise ValueError("resolved-layout probe has no usable body or initial snapshot")
    def signature(snapshot):
        return tuple(sorted((key, value) for key, value in snapshot["layout"].items()
                            if key not in ("parskip_sp", "parindent_sp")))
    counts = Counter(signature(snapshot) for snapshot in choices)
    selected = counts.most_common(1)[0][0]
    sample = dict(next(snapshot for snapshot in choices if signature(snapshot) == selected))
    initial = next(snapshot for snapshot in snapshots if snapshot["capture"] == "begindocument/end")
    sample["layout"] = {**sample["layout"], **{key: initial["layout"][key]
                        for key in ("parskip_sp", "parindent_sp")}}
    variations = [{"samples": count, "layout": dict(value)} for value, count in counts.most_common()]
    return sample, {"rule": "most-frequent-normal-outer-paragraph" if paragraphs else "no-outer-paragraph-initial-state",
                    "paragraph_samples": len(paragraphs), "excluded_other_environment_paragraphs": len(all_paragraphs) - len(paragraphs),
                    "paragraph_defaults_capture": "begindocument/end", "candidate_modes": len(counts),
                    "selected_samples": counts[selected]}, variations


def _bind_reference_paper(layout, reference):
    """Use the emitted page size while preserving the measured text rectangle.

    TeX's logical paperwidth/paperheight need not match an engine's output
    page registers (or XeTeX's papersize special). The immutable PDF is the
    common physical authority for all three supported engines. Raw snapshots
    remain logical measurements; only the applied layout is rebound here.
    """
    from pypdf import PdfReader

    # PDF bp are 1/72 inch; TeX sp are 1/(65536 * 72.27) inch.
    sp_per_bp = Decimal(65536) * Decimal(7227) / Decimal(7200)
    box, page_count = None, 0
    for page in PdfReader(reference).pages:
        media = tuple(Decimal(str(value)) for value in page.mediabox)
        crop = tuple(Decimal(str(value)) for value in page.cropbox)
        unit = Decimal(str(page.get("/UserUnit", 1)))
        if (not all(value.is_finite() for value in (*media, *crop, unit)) or
                media[:2] != (0, 0) or crop != media or
                page.rotation % 360 != 0 or unit != 1):
            raise ValueError("reference PDF page boxes cannot bind an unrotated Word section")
        if media[2] <= 0 or media[3] <= 0:
            raise ValueError("reference PDF has nonpositive physical paper dimensions")
        if box is not None and media != box:
            raise ValueError("reference PDF has mixed physical paper dimensions")
        box, page_count = media, page_count + 1
    if box is None:
        raise ValueError("reference PDF has no physical pages")
    width, height = (round(value * sp_per_bp) for value in box[2:])
    if not all(0 < value < (1 << 30) for value in (width, height)):
        raise ValueError("reference PDF physical paper dimensions exceed the TeX range")
    right = width - layout["left_sp"] - layout["text_width_sp"]
    bottom = height - layout["top_sp"] - layout["text_height_sp"]
    if min(layout["left_sp"], layout["top_sp"], right, bottom) < 0:
        raise ValueError("measured text rectangle does not fit reference PDF physical paper")
    bound = {**layout, "paper_width_sp": width, "paper_height_sp": height,
             "right_sp": right, "bottom_sp": bottom}
    evidence = {"rule": "uniform-unrotated-reference-media-box", "pages": page_count,
                "media_box_bp": [str(value) for value in box],
                "logical_paper_sp": {key: layout[key] for key in ("paper_width_sp", "paper_height_sp")},
                "logical_paper_differs": any(layout[key] != bound[key]
                    for key in ("paper_width_sp", "paper_height_sp")),
                "preserved_text_fields": ["left_sp", "top_sp", "text_width_sp", "text_height_sp"],
                "raw_snapshots": "logical TeX dimensions; applied layout uses the physical PDF paper"}
    return bound, evidence


def parse_typography(path):
    """Use a role only when every observed execution agrees exactly.

    Missing/custom roles stay absent. Mixed role styles are diagnostic
    evidence, never replaced by a most-frequent guess.
    """
    path = Path(path)
    if path.stat().st_size > 4 * 1024 * 1024:
        raise ValueError("resolved typography exceeds 4 MiB limit")
    roles = {role: [] for role in ("normal", "footnote", "title", "author", "date", "part", "chapter",
             "section", "subsection", "subsubsection", "paragraph", "subparagraph")}
    required = {"font_size_sp", "baseline_skip_sp", "series", "shape"}
    fields = required | {"cjk_font_size_sp", "after_heading_indent"}
    current, current_role = None, None
    lost_observers = set()
    for line in path.read_text(encoding="ascii").splitlines():
        key, separator, value = line.partition("=")
        if not separator:
            raise ValueError("invalid resolved typography field")
        if key == "unobserved" and value in ("sectioning", "footnote", "heading-indent") and value not in lost_observers:
            if current is not None and not required.issubset(current):
                raise ValueError("incomplete resolved typography sample")
            lost_observers.add(value)
        elif key == "role" and value in roles:
            if current is not None and not required.issubset(current):
                raise ValueError("incomplete resolved typography sample")
            current, current_role = {}, value
            roles[value].append(current)
        elif current is not None and key in fields and key not in current:
            if key == "after_heading_indent":
                if current_role not in HEADING_ROLES or value not in ("0", "1"):
                    raise ValueError("invalid resolved typography heading-indent flag")
                value = value == "1"
            elif key.endswith("_sp"):
                try:
                    value = int(value)
                except ValueError as error:
                    raise ValueError("noninteger resolved typography dimension") from error
                if not 0 <= value < (1 << 30) or (key in ("font_size_sp", "cjk_font_size_sp") and value == 0):
                    raise ValueError("out-of-range resolved typography dimension")
            elif not value.isascii() or not value.isalpha() or len(value) > 16:
                raise ValueError("invalid resolved typography font attribute")
            current[key] = value
        else:
            raise ValueError("invalid or duplicate resolved typography field")
    if current is not None and not required.issubset(current):
        raise ValueError("incomplete resolved typography sample")
    uniform, mixed = {}, {}
    for role, samples in roles.items():
        if not samples:
            continue
        if "heading-indent" in lost_observers:
            for sample in samples:
                sample.pop("after_heading_indent", None)
        if all(sample == samples[0] for sample in samples):
            uniform[role] = samples[0]
        else:
            mixed[role] = samples
    incomplete = (["section", "subsection", "subsubsection", "paragraph", "subparagraph"]
                  if "sectioning" in lost_observers else [])
    if "footnote" in lost_observers:
        incomplete.append("footnote")
    for role in incomplete:
        uniform.pop(role, None)
    return {"method": "executed-font-selection-with-pdf-noninterference",
            "uniform_roles": uniform, "mixed_roles": mixed, "incomplete_roles": incomplete}


def _probe_equivalence(reference, candidate):
    """A probe with changed decoded page content is not valid layout evidence.

    PDF file IDs and producer metadata may differ because the entrypoint is a
    wrapper. Resource hashes resolve indirect references and decode streams;
    otherwise identical operators can conceal changed subset fonts or images.
    This is a noninterference guard, not a complete visual acceptance.
    """
    from pypdf import PdfReader
    from pypdf.generic import (ArrayObject, BooleanObject, ByteStringObject, DictionaryObject,
                               FloatObject, IndirectObject, NameObject, NullObject, NumberObject,
                               StreamObject, TextStringObject)
    def embedded_subset_names(value):
        if value.get("/Type") != "/Font":
            return None
        name = str(value.get("/BaseFont", ""))
        if not re.fullmatch(r"/[A-Z]{6}[+].+", name):
            return None
        fonts = value.get("/DescendantFonts")
        fonts = fonts.get_object() if fonts is not None else [value]
        if not isinstance(fonts, (list, ArrayObject)) or not fonts:
            return None
        descriptor_name = None
        for font in fonts:
            font = font.get_object()
            if not isinstance(font, DictionaryObject):
                return None
            font_name = str(font.get("/BaseFont", ""))
            if name != font_name and not (value.get("/Subtype") == "/Type0" and
                    value.get("/Encoding") in ("/Identity-H", "/Identity-V") and
                    name == font_name + "-" + str(value["/Encoding"])[1:]):
                return None
            if descriptor_name is not None and descriptor_name != font_name:
                return None
            descriptor_name = font_name
            descriptor = font.get("/FontDescriptor")
            descriptor = descriptor.get_object() if descriptor is not None else None
            if not isinstance(descriptor, DictionaryObject) or str(descriptor.get("/FontName", "")) != font_name:
                return None
            if not any(isinstance(descriptor[key].get_object(), StreamObject)
                       for key in ("/FontFile", "/FontFile2", "/FontFile3") if key in descriptor):
                return None
        return name, descriptor_name

    def canonical(value, active=None, depth=0, subset_name=None, normalized=None):
        if depth > 64:
            raise ValueError("PDF resource graph exceeds probe comparison depth limit")
        active = set() if active is None else active
        if isinstance(value, IndirectObject):
            identity = (id(value.pdf), value.idnum, value.generation)
            if identity in active:
                return {"cycle": True}
            return canonical(value.get_object(), active | {identity}, depth + 1, subset_name, normalized)
        if isinstance(value, StreamObject):
            data = value.get_data()
            # XeTeX can change only the random subset label between equivalent
            # builds. Keep all font-program bytes, widths and Unicode mappings
            # strict; only an embedded font's single CMapName declaration varies.
            if subset_name is not None:
                labels = list(re.finditer(rb"(?m)^/CMapName[ \t]+(/[A-Z]{6}[+][^ \t\r\n]+)[ \t]+def[ \t]*$", data))
                if len(labels) == 1:
                    match = labels[0]
                    label, name = match.group(1), subset_name.encode("utf-8")
                    if label == name or label.startswith(name + b"-"):
                        start = match.start(1)
                        data = data[:start] + b"/SUBSET+" + data[start + 8:]
                        normalized[0] += 1
            return {"stream_sha256": hashlib.sha256(data).hexdigest(),
                    "dictionary": {str(key): canonical(item, active, depth + 1)
                                   for key, item in sorted(value.items()) if key != "/Length"}}
        if isinstance(value, DictionaryObject):
            names = embedded_subset_names(value) if normalized is not None else None
            font_name, descriptor_name = names if names is not None else (None, None)
            result = {}
            for key, item in sorted(value.items()):
                if ((key == "/BaseFont" and font_name is not None and str(item) == font_name) or
                    (key == "/FontName" and subset_name is not None and
                     value.get("/Type") == "/FontDescriptor" and str(item) == subset_name)):
                    result[str(key)] = {"name": "/SUBSET+" + str(item)[8:]}
                    normalized[0] += 1
                else:
                    inherited = descriptor_name if key in ("/FontDescriptor", "/ToUnicode") else None
                    result[str(key)] = canonical(item, active, depth + 1, inherited, normalized)
            return result
        if isinstance(value, ArrayObject):
            return [canonical(item, active, depth + 1, normalized=normalized) for item in value]
        if isinstance(value, NameObject):
            return {"name": str(value)}
        if isinstance(value, ByteStringObject):
            return {"bytes": bytes(value).hex()}
        if isinstance(value, TextStringObject):
            return {"text": str(value)}
        if isinstance(value, BooleanObject):
            return bool(value.value)
        if isinstance(value, NullObject) or value is None:
            return None
        if isinstance(value, (NumberObject, FloatObject, int, float)):
            return {"number": str(value)}
        raise ValueError(f"unsupported PDF resource value in probe comparison: {type(value).__name__}")

    def pages(path):
        result = []
        for page in PdfReader(path).pages:
            contents = page.get_contents()
            resources, normalized = page.get("/Resources"), [0]
            def digest(value):
                return hashlib.sha256(json.dumps(value, ensure_ascii=True, sort_keys=True,
                    separators=(",", ":")).encode()).hexdigest()
            resource_hash = digest(canonical(resources, normalized=normalized))
            result.append({"media_box": [str(value) for value in page.mediabox],
                           "crop_box": [str(value) for value in page.cropbox],
                           "content_sha256": hashlib.sha256(contents.get_data() if contents is not None else b"").hexdigest(),
                           "text_sha256": hashlib.sha256((page.extract_text() or "").encode("utf-8")).hexdigest(),
                           "resources_sha256": resource_hash,
                           "resources_raw_sha256": digest(canonical(resources)),
                           "normalized_subset_labels": normalized[0]})
        return result
    expected, actual = pages(reference), pages(candidate)
    comparison = ("media_box", "crop_box", "content_sha256", "text_sha256", "resources_sha256")
    passed = len(expected) == len(actual) and all(all(a[key] == b[key] for key in comparison)
                                               for a, b in zip(expected, actual))
    return {"passed": passed, "method": "page-boxes-decoded-content-text-and-resource-graphs",
            "resource_normalization": "embedded-font-six-uppercase-subset-labels-only; font programs and glyph mappings unchanged",
            "reference_pages": expected, "probe_pages": actual,
            "scope": "Probe noninterference guard; not target-Word visual acceptance."}


def _inputs(project, main, build, recorder_paths):
    files = {main.resolve()}
    for recorder in recorder_paths:
        if not recorder.is_file():
            continue
        for line in recorder.read_text(errors="replace").splitlines():
            if not line.startswith("INPUT "):
                continue
            path = Path(line[6:])
            path = (path if path.is_absolute() else main.parent / path).resolve()
            if path.is_relative_to(project) and not path.is_relative_to(build) and path.is_file():
                files.add(path)
    return [{"path": path.relative_to(project).as_posix(), "sha256": run_files.sha256(path)}
            for path in sorted(files)]


def collect(project, main, build, engine, executable, timeout, environment, run_process, auxiliary_files=()):
    """Return an explicit collected/unavailable receipt and retain probe evidence."""
    project, main, build = Path(project).resolve(), Path(main).resolve(), Path(build).resolve()
    probe = build / "layout-probe"
    receipt = {"status": "unavailable", "limitations": LIMITATIONS,
               "reference_pdf": run_files.file_info(build / (main.stem + ".pdf"))}
    try:
        if build.is_relative_to(project):
            raise ValueError("resolved-layout build must be outside the source project inventory")
        inventory = project_files(project)
        probe.mkdir()
        for path in list(build.rglob("*")):
            if (path.is_file() and not path.is_relative_to(probe)
                    and (any(path.name.endswith(suffix) for suffix in AUX_SUFFIXES)
                         or path.relative_to(build).as_posix() in auxiliary_files)):
                target = probe / path.relative_to(build)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
        wrapper = probe / "resolved-layout-probe.tex"
        wrapper.write_text(_wrapper(main.name), encoding="utf-8")
        argv = [executable, "-no-shell-escape", "-interaction=nonstopmode", "-halt-on-error",
                "-file-line-error", "-recorder", "-jobname=" + main.stem,
                "-output-directory=" + str(probe), str(wrapper)]
        # Preserve the reference build's search paths and current main directory.
        # The separate output directory protects all reference artifacts.
        receipt["process"] = run_process(argv, main.parent, probe / "probe-process.log", timeout,
                                         environment, allowed=(0, 1))
        if receipt["process"]["exit_code"] != 0:
            raise ValueError("resolved-layout probe TeX pass failed; see probe-process.log")
        receipt["noninterference"] = _probe_equivalence(build / (main.stem + ".pdf"),
                                                        probe / (main.stem + ".pdf"))
        if not receipt["noninterference"]["passed"]:
            raise ValueError("resolved-layout probe differs from reference page boxes/content streams")
        raw = probe / "resolved-layout.raw"
        snapshots = parse_raw(raw)
        selected, selection, variations = select_layout(snapshots)
        physical_layout, paper_binding = _bind_reference_paper(
            selected["layout"], build / (main.stem + ".pdf"))
        typography = parse_typography(probe / "resolved-typography.raw")
        headings = {"status": "unavailable", "reason": "heading capture did not complete"}
        try:
            original = main.read_bytes().decode("utf-8")
            owners = heading_layout.source_owners(original, main.relative_to(project).as_posix(), run_files.sha256(main))
            heading_probe = probe / "heading-layout"
            heading_probe.mkdir()
            for path in probe.rglob("*"):
                if (path.is_file() and not path.is_relative_to(heading_probe)
                        and (any(path.name.endswith(suffix) for suffix in AUX_SUFFIXES)
                             or path.relative_to(probe).as_posix() in auxiliary_files)):
                    target = heading_probe / path.relative_to(probe)
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(path, target)
            shadow = heading_probe / "source-main.tex"
            shadow.write_text(heading_layout.annotate(original, owners), encoding="utf-8")
            heading_wrapper = heading_probe / "heading-wrapper.tex"
            marker = r"\input{\detokenize{" + str(shadow) + "}}"
            heading_wrapper.write_text(_wrapper(str(shadow)).replace(marker, heading_layout.PREFIX + marker), encoding="utf-8")
            heading_argv = [executable, "-no-shell-escape", "-interaction=nonstopmode", "-halt-on-error",
                            "-file-line-error", "-recorder", "-jobname=" + main.stem,
                            "-output-directory=" + str(heading_probe), str(heading_wrapper)]
            heading_process = run_process(heading_argv, main.parent, heading_probe / "process.log", timeout,
                                          environment, allowed=(0, 1))
            if heading_process["exit_code"] != 0:
                raise ValueError("source heading probe TeX pass failed")
            heading_equivalence = _probe_equivalence(build / (main.stem + ".pdf"), heading_probe / (main.stem + ".pdf"))
            if not heading_equivalence["passed"]:
                raise ValueError("source heading probe differs from authoritative reference")
            executions = heading_layout.parse_executions(heading_probe / "resolved-headings.raw", owners)
            headings = {"status": "collected", "method": "direct-main-source-native-startsection-v1",
                        "source_owners": owners, "executions": executions,
                        "noninterference": heading_equivalence,
                        "limitations": ["Only direct UTF-8 main-file displayed section commands are bound.",
                                        "Natural source glue is preserved; final TeX stretch/shrink and automatic page-top decisions are not reconstructed."]}
        except (UnicodeError, OSError, ValueError, RuntimeError) as error:
            headings = {"status": "unavailable", "reason": str(error)}
        sidecar = build / "resolved-layout.json"
        metadata = {"schema_version": 1, "kind": "tex-resolved-layout", "capture": selected["capture"],
                    "engine": engine, "source": {"main_relative": main.relative_to(project).as_posix(),
                    "main_sha256": run_files.sha256(main), "project_files": inventory, "inputs": _inputs(project, main, build,
                        (build / (main.stem + ".fls"), probe / (main.stem + ".fls")))},
                    "layout": physical_layout, "paper_binding": paper_binding,
                    "selection": selection, "snapshots": snapshots,
                    "layout_variations": variations if len(variations) > 1 else [],
                    "typography": typography, "heading_layout": headings, "limitations": LIMITATIONS,
                    "reference_pdf_sha256": receipt["reference_pdf"]["sha256"]}
        if project_files(project) != inventory:
            raise ValueError("source project inventory changed during the resolved-layout probe")
        run_files.write_json(sidecar, metadata)
        receipt.update({"status": "collected", "capture": selected["capture"], "selection": selection,
                        "metadata": run_files.file_info(sidecar), "raw": run_files.file_info(raw),
                        "wrapper": run_files.file_info(wrapper)})
    except (OSError, ValueError, RuntimeError) as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
    if run_files.sha256(build / (main.stem + ".pdf")) != receipt["reference_pdf"]["sha256"]:
        raise ValueError("resolved-layout probe changed the authoritative reference PDF")
    return receipt
