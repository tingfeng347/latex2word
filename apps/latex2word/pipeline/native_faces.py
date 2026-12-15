"""Recover a measured roman face locally, after native paragraph calibration.

Never set a document/style default or create exact leading. A caller with CLI
font overrides must skip this pass (or pass font_overrides): an explicit choice
of a template default cannot be distinguished in the resulting styles XML.
"""
from collections import defaultdict
from dataclasses import dataclass
from math import isfinite
from pathlib import Path
import re
import unicodedata

from fontTools.pens.boundsPen import BoundsPen
from fontTools.ttLib import TTCollection, TTFont
from lxml import etree

from . import native_body as body, native_fonts as fonts

W = body.W
# CMU's roman face follows the 10 pt Computer Modern design. Other optical
# sizes and cuts require independent evidence. Keep the two PS names distinct.
_DESIGNS = {'CMR10': ('CMU Serif', 'CMUSerif-Roman')}
_LATIN = fonts._ASCII | set('\xa0’‘“”–—…')


def _defaults(styles):
    normal = styles.findall(f'{W}style[@{W}styleId="Normal"]')
    defaults = styles.findall(f'{W}docDefaults/{W}rPrDefault/{W}rPr')
    if (len(normal) != 1 or normal[0].get(W + 'type', 'paragraph') != 'paragraph'
            or any(normal[0].find(W + tag) is not None for tag in ('basedOn', 'rPr', 'pPr'))
            or any(s is not normal[0] and s.get(W + 'default') in ('1', 'true', 'on')
                   for s in styles.findall(W + 'style'))
            or styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr/{W}rPr') is not None
            or len(defaults) != 1 or len(defaults[0].findall(W + 'rFonts')) != 1
            or len(defaults[0].findall(W + 'sz')) != 1
            or any(c.tag not in (W + 'rFonts', W + 'sz', W + 'szCs') for c in defaults[0])):
        return None
    slots = defaults[0].find(W + 'rFonts')
    family = slots.get(W + 'ascii')
    half = body._value(defaults[0], W + 'sz')
    if (family in ('Calibri', 'Times New Roman') and slots.get(W + 'hAnsi') == family
            and not any(W + key in slots.attrib for key in ('asciiTheme', 'hAnsiTheme', 'hint'))
            and re.fullmatch(r'\d{2}', half or '') and 14 <= int(half) <= 32):
        return family, int(half)
    return None


def _paragraphs(story):
    """Direct prose only. Keep protected runs in the text used to locate it."""
    paragraphs = {}
    column = None
    # A field can span paragraphs. Do not treat interior result text as prose.
    depth = 0
    in_field = set()
    for i, node in enumerate(story):
        if depth:
            in_field.add(i)
        for field in node.iter(W + 'fldChar'):
            kind = field.get(W + 'fldCharType')
            depth += (kind == 'begin') - (kind == 'end')
    for i, p in reversed(list(enumerate(story))):
        section = p if p.tag == W + 'sectPr' else p.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            column = body._column(section)
            continue
        if i in in_field or p.tag != W + 'p' or body._style(p) != 'Normal':
            continue
        pp = p.find(W + 'pPr')
        if (len(p.findall(W + 'pPr')) != 1 or len(pp.findall(W + 'pStyle')) != 1
                or len(pp.findall(W + 'spacing')) != 1
                or body._value(pp, W + 'spacing', 'lineRule') != 'exact'
                or not re.fullmatch(r'\d{2,4}', body._value(pp, W + 'spacing', 'line') or '')
                or body._value(pp, W + 'jc') not in (None, 'both', 'left', 'start')
                or any(n.tag not in (W + 'pStyle', W + 'spacing', W + 'jc', W + 'ind') for n in pp)
                or any(n.tag not in (W + 'pPr', W + 'r', W + 'bookmarkStart', W + 'bookmarkEnd') for n in p)):
            continue
        runs = p.findall(W + 'r')
        if any(n.tag not in (W + 't', W + 'rPr') for run in runs for n in run):
            continue
        text = body._key(body._text(p))
        if len(text) >= 2 * body.ANCHOR:
            paragraphs[i] = body._Paragraph(p, text, runs, column)
    return paragraphs


@dataclass
class _Target:
    runs: list
    letters: list
    text: str
    size: float
    line: float
    adjustments: tuple


def _target(p, default_half):
    # A hidden paragraph mark joins a run-in heading to the following prose.
    # The renderer may use the heading's atLeast leading across the boundary.
    prev = p.node.getprevious()
    if prev is not None and any(prev.find(f'{W}pPr/{W}rPr/{W}{name}') is not None
                                for name in ('vanish', 'specVanish')):
        return None
    runs, letters, text = [], [], []
    formats = set()
    for run in p.runs:
        raw = body._text(run)
        props = run.findall(W + 'rPr')
        rp = props[0] if props else ()
        tags = [c.tag for c in rp]
        if (len(props) > 1 or len(set(tags)) != len(tags)
                or any(tag not in (W + 'rFonts', W + 'i', W + 'b', W + 'sz', W + 'szCs',
                                   W + 'spacing', W + 'w') for tag in tags)):
            return None
        # Inline code and emphasis are islands: neither evidence nor targets.
        if not raw.strip() or any(tag in tags for tag in (W + 'rFonts', W + 'i', W + 'b')):
            letters.extend([None] * len(body._key(raw)))
            continue
        if not _LATIN.issuperset(raw):
            return None  # Do not guess script selection, shaping or fallback.
        half = body._value(run, f'{W}rPr/{W}sz') if W + 'sz' in tags else str(default_half)
        if not re.fullmatch(r'\d{2}', half or '') or not 14 <= int(half) <= 32:
            return None
        adjustments = tuple((c.tag[len(W):], c.get(W + 'val')) for c in rp
                            if c.tag in (W + 'spacing', W + 'w'))
        if adjustments and (any(set(c.attrib) != {W + 'val'} or len(c) for c in rp)
                            or tags[len(adjustments):] not in ([], [W + 'sz'])):
            return None
        formats.add((int(half), adjustments))
        runs.append(run)
        text.append(raw)
        letters.extend(ch for ch in raw if ch.isalnum())
    if (len(formats) != 1 or len(letters) != len(p.text)
            or letters.count(None) > 0.4 * len(letters)):
        return None
    half, adjustments = formats.pop()
    if not body._safe_height(p, half):
        return None  # Even an untouched larger run can shift the shared baseline.
    line = int(body._value(p.node, f'{W}pPr/{W}spacing', 'line')) / 20
    return _Target(runs, letters, ''.join(text), half / 2, line, adjustments)


def _evidence(p, target, lines, record):
    """Check order, exact normalized spans, baseline pairs and face per letter."""
    previous = None
    paired = False
    covered = matched = 0
    sources, widths = set(), []
    for line in sorted(lines, key=lambda row: row.begin):
        if previous and (line.begin < previous.end or line.page < previous.page
                         or (body._same_column(previous, line) and line.y <= previous.y)):
            return None
        raw = ''.join(g['text'] for g in line.chars)
        if line.begin < 0 or body._key(raw) != p.text[line.begin:line.end]:
            continue
        if previous and line.begin == previous.end and body._same_column(previous, line):
            if abs(line.y - previous.y - target.line) > 0.35:
                return None
            paired = True
        previous = line
        covered += line.end - line.begin
        pos = line.begin
        for g in line.chars:
            count = len(body._key(g['text']))
            letters = target.letters[pos:pos + count]
            pos += count
            if not any(letters):
                continue
            if None in letters or abs(g['size'] - target.size) > 0.12:
                return None
            value = unicodedata.normalize('NFKC', g['text'])
            if value != ''.join(letters):
                return None
            sources.add(re.sub(r'^[A-Z]{6}\+', '', g['fontname']))
            matched += count
            if count == 1 and value == g['text']:
                widths.append((value, g['x1'] - g['x0']))
    coverage = matched / (len(target.letters) - target.letters.count(None))
    record.update(coverage=round(coverage, 4), measured_glyphs=len(widths))
    if (not paired or covered < 0.8 * len(p.text) or coverage < 0.85 or len(sources) != 1
            or len(widths) < max(40, 0.9 * matched) or len({c for c, _ in widths}) < 12):
        return None
    source = sources.pop()
    record['source_font'] = source
    return source, widths


def _body_adjustments(matches, paragraphs, targets, family, evidence):
    """Only undo repeated adjustments reproduced by the original body model."""
    report = {}
    accepted = body._measure(matches, paragraphs, report)
    if not accepted:
        return set()
    profiles = body._profiles(accepted, paragraphs, family, report)
    confirmed = defaultdict(list)
    for i, profile in profiles.items():
        target = targets.get(i)
        if (not target or not target.adjustments or i not in evidence
                or evidence[i][0] != report['reference_font'] or target.size * 2 != report['half_points']
                or target.line != report['line_twips'] / 20):
            continue
        expected = tuple((tag, str(profile[key])) for tag, key, neutral in (
            ('spacing', 'tracking_twips', 0), ('w', 'width_percent', 100)) if profile.get(key, neutral) != neutral)
        if target.adjustments == expected:
            confirmed[paragraphs[i].column, expected].append(i)
    return {i for group in confirmed.values() if len(group) >= 4 for i in group}


@dataclass
class _Face:
    family: str
    postscript: str
    widths: dict
    ink: dict
    line_em: float


def _ink(font, chars):
    glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
    em = font['head'].unitsPerEm
    ink = {}
    for char in chars:
        pen = BoundsPen(glyphs)
        glyphs[cmap[ord(char)]].draw(pen)
        if pen.bounds is None:
            if char.isspace():
                ink[char] = (0, 0)
            continue
        left, bottom, right, top = pen.bounds
        if (not char.isspace() and right > left and top > bottom
                and all(isfinite(x) for x in pen.bounds)):
            ink[char] = (max(0, top) / em, max(0, -bottom) / em)
    return ink


def _resolve(source, installed, chars):
    # Require both registry and SFNT identity. Check the other registered cuts
    # too: two regular faces would leave family selection up to the renderer.
    candidates = {(family, ps) for family, ps, path in installed if family and ps and path and ps == source}
    if not candidates and source in _DESIGNS:
        candidates.add(_DESIGNS[source])
    if len(candidates) != 1:
        return None, 'ambiguous_source' if candidates else 'source_not_registered'
    family, expected = candidates.pop()
    files = defaultdict(set)
    for name, ps, path in installed:
        if name == family and path and ps:
            files[Path(path)].add(ps)
    if not files or family.startswith('.'):
        return None, 'source_not_registered'
    regular = []
    try:
        for file, registered in files.items():
            collection = file.suffix.lower() in ('.ttc', '.otc')
            reader = TTCollection if collection else TTFont
            with file.open('rb') as stream, reader(stream, lazy=True) as archive:
                for font in (archive.fonts if collection else [archive]):
                    details = fonts._face(font, family, registered, fonts._ASCII | chars)
                    if not details or details[0] != 'regular':
                        continue
                    _, ps, widths, height = details
                    regular.append(_Face(family, ps, widths, _ink(font, chars & widths.keys()), height))
    except Exception as error:  # A registered font file can be stale, damaged or unsupported.
        return None, f'unreadable_font:{type(error).__name__}'
    if len(regular) != 1 or regular[0].postscript != expected:
        return None, 'unverified_regular_face'
    return regular[0], None


def _measure(target, face, widths, record):
    chars = set(target.text)
    missing = chars - face.ink.keys()
    if missing:
        record['missing'] = [f'U+{ord(c):04X}' for c in sorted(missing)[:8]]
        return 'missing_or_blank_glyph'
    size = target.size
    above, below = (max(values) * size for values in zip(*(face.ink[c] for c in chars)))
    clearance = target.line - above - below
    record.update(size_pt=size, exact_line_pt=target.line, font_line_pt=round(size * face.line_em, 4),
                  ink_above_pt=round(above, 4), ink_below_pt=round(below, 4), clearance_pt=round(clearance, 4))
    # Fixed leading can be smaller than the full hhea box. Keep a margin for
    # rounding; the actual baseline placement still needs a renderer check.
    if clearance < 0.08 * size or above > 0.8 * target.line or below > 0.25 * target.line:
        return 'ink_height_risk'
    if any(c.isspace() and not 0.15 <= face.widths[c] <= 0.45 for c in chars):
        return 'space_width_risk'
    # A clean alphabetic match cannot justify an unmeasured symbol-heavy run.
    # Count the share of non-space advance represented by measured characters.
    measured = {c for c, _ in widths}
    advance = sum(face.widths[c] for c in target.text if not c.isspace())
    coverage = sum(face.widths[c] for c in target.text if c in measured) / advance
    record['advance_coverage'] = round(coverage, 6)
    if coverage < 0.9 or any(not 0.05 < face.widths[c] < 1.6 for c in chars):
        return 'unverified_advance'
    if any(not 0.05 * size < width < 1.6 * size for _, width in widths):
        return 'invalid_pdf_width'
    total = sum(width for _, width in widths)
    differences = [face.widths[c] * size - width for c, width in widths]
    error = sum(map(abs, differences)) / total
    bias = sum(differences) / total
    peak = max(abs(d) / width for d, (_, width) in zip(differences, widths))
    record.update(width_error=round(error, 6), width_bias=round(bias, 6), peak_error=round(peak, 6))
    if target.adjustments:
        old = dict(target.adjustments)
        scale, tracking = int(old.get('w', 100)) / 100, int(old.get('spacing', 0)) / 20
        kept = (1 + bias) * scale + tracking * len(widths) / total - 1
        record['bias_if_kept'] = round(kept, 6)
        if abs(kept) <= abs(bias) + 0.005:
            return 'no_clear_reset_benefit'
    if len({face.widths[c] for c, _ in widths}) < 5 or error > 0.01 or abs(bias) > 0.008 or peak > 0.04:
        return 'width_mismatch'
    return None


def _write(target, family):
    for run in target.runs:
        rp = run.find(W + 'rPr')
        if rp is None:
            rp = etree.Element(W + 'rPr')
            run.insert(0, rp)
        for name, _ in target.adjustments:
            rp.remove(rp.find(W + name))
        rp.insert(0, etree.Element(W + 'rFonts', {W + 'ascii': family, W + 'hAnsi': family}))


def apply(document, styles, pages, *, font_overrides=None):
    """Return JSON diagnostics; only change verified inherited roman text runs."""
    report = dict(status='skipped', changed_paragraphs=0, changed_runs=0, reset_runs=0,
                  layout_verified=False, paragraphs=[])
    if font_overrides:
        return {**report, 'reason': 'explicit_font_override'}
    defaults = _defaults(styles)
    story = document.find(W + 'body')
    if not defaults or story is None:
        return {**report, 'reason': 'custom_or_missing_defaults'}
    family, half = defaults
    paragraphs = _paragraphs(story)
    targets = {i: t for i, p in paragraphs.items() if (t := _target(p, half))}
    report.update(default_family=family, eligible_paragraphs=len(targets))
    if not targets:
        return {**report, 'reason': 'no_eligible_prose'}
    try:
        matches = body._match(pages, paragraphs)
        evidence = {}
        for i, target in sorted(targets.items()):
            record = {'body_index': i}
            report['paragraphs'].append(record)
            proof = _evidence(paragraphs[i], target, matches.get(i, ()), record)
            if proof:
                evidence[i] = (*proof, record)
            else:
                record['reason'] = 'weak_or_ambiguous_reference'
        if not evidence:
            return {**report, 'reason': 'weak_or_ambiguous_reference'}
        confirmed = (_body_adjustments(matches, paragraphs, targets, family, evidence)
                     if any(targets[i].adjustments for i in evidence) else set())
    except Exception as error:  # pdfplumber resolves page resources lazily.
        return {**report, 'reason': 'pdf_unavailable', 'error': type(error).__name__}
    try:
        installed = list(fonts._installed())
    except Exception as error:
        return {**report, 'reason': 'registry_unavailable', 'error': type(error).__name__}
    alphabet = defaultdict(set)
    for i, (source, _, _) in evidence.items():
        alphabet[source].update(targets[i].text)
    faces = {s: _resolve(s, installed, chars) for s, chars in alphabet.items()}
    changes = []
    for i, (source, widths, record) in evidence.items():
        target = targets[i]
        face, reason = faces[source]
        if face:
            record.update(family=face.family, postscript=face.postscript,
                          relation='exact_postscript' if face.postscript == source else 'same_design')
            if face.family == family:
                reason = 'already_same_family'
            elif target.adjustments and i not in confirmed:
                reason = 'unverified_adjustments'
            else:
                reason = _measure(target, face, widths, record)
        if reason:
            record['reason'] = reason
            continue
        changes.append((target, face.family))
        record.update(reason='applied', runs=len(target.runs), removed=dict(target.adjustments))
    if not changes:
        return {**report, 'reason': 'no_safe_same_source'}
    for target, family in changes:
        _write(target, family)
        report['changed_runs'] += len(target.runs)
        if target.adjustments:
            report['reset_runs'] += len(target.runs)
    report.update(status='applied', changed_paragraphs=len(changes))
    return report
