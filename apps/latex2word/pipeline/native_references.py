"""Refine already calibrated, editable bibliography entries from the open PDF."""
from collections import Counter, defaultdict
from collections.abc import Sequence
from itertools import groupby
from pathlib import Path
import re
from statistics import median
import unicodedata

from fontTools.pens.boundsPen import BoundsPen
from fontTools.ttLib import TTFont
from lxml import etree

from . import native_body as body, native_fonts as fonts
from .native_bibliography import DEFAULT_AFTER_TWIPS
from .native_body import W, _key, _text, _value


def _eligible(p):
    # Keep complex fields, links, inline code, drawings and custom overrides intact.
    if any(e.tag not in (W + 'pPr', W + 'r', W + 'bookmarkStart', W + 'bookmarkEnd') for e in p):
        return False
    if any(e.tag != W + 'pStyle' for e in p.find(W + 'pPr')):
        return False
    for run in p.findall(W + 'r'):
        if any(e.tag not in (W + 't', W + 'rPr') for e in run):
            return False
        if any(e.tag not in (W + 'b', W + 'i') for e in run.findall(f'{W}rPr/*')):
            return False
    text = _text(p)
    return bool(text.strip()) and all(c.isprintable() or c == '\xa0' for c in text)


def _style(styles):
    style = styles.find(f'{W}style[@{W}styleId="Bibliography"]')
    normal = styles.find(f'{W}style[@{W}styleId="Normal"]')
    if (style is None or normal is None or style.get(W + 'type', 'paragraph') != 'paragraph'
            or _value(style, W + 'basedOn') != 'Normal'
            or any(normal.find(W + t) is not None for t in ('basedOn', 'rPr', 'pPr'))):
        return None
    pp, rp = style.find(W + 'pPr'), style.find(W + 'rPr')
    defaults = styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr')
    if (pp is None or rp is None or defaults is None
            or any(e.tag not in (W + 'sz', W + 'szCs') for e in rp)
            or any(e.tag not in (W + 'spacing', W + 'ind') for e in pp)
            or any(e.tag not in (W + 'rFonts', W + 'sz', W + 'szCs', W + 'lang') for e in defaults)):
        return None
    half = _value(rp, W + 'sz')
    family = _value(defaults, W + 'rFonts', 'ascii')
    if (not half or half != _value(rp, W + 'szCs') or not half.isdecimal()
            or family not in ('Calibri', 'Times New Roman') or _value(defaults, W + 'rFonts', 'hAnsi') != family
            or any(a.endswith('Theme') for a in defaults.find(W + 'rFonts').attrib)
            or _value(pp, W + 'spacing', 'lineRule') != 'atLeast'
            or set(pp.find(W + 'spacing').attrib) != {W + k for k in ('after', 'line', 'lineRule')}
            or pp.find(W + 'ind') is None or set(pp.find(W + 'ind').attrib) != {W + 'left', W + 'hanging'}
            or _value(pp, W + 'ind', 'left') != _value(pp, W + 'ind', 'hanging')):
        return None
    try:
        return (family, int(half), int(_value(pp, W + 'spacing', 'line')),
                int(_value(pp, W + 'spacing', 'after')), int(_value(pp, W + 'ind', 'hanging')))
    except (TypeError, ValueError):
        return None


def _measure(matches, entries, report):
    """Use one vote per entry. Never bridge columns, pages or missing lines."""
    accepted, pitches, gaps, indents = {}, {}, [], []
    size, pitch = report['half_points'] / 2, report['line_twips'] / 20
    for i, lines in sorted(matches.items()):
        lines.sort(key=lambda line: line.begin)
        if (any(b.begin < a.end - 3 or b.page < a.page or (body._same_column(a, b) and b.y <= a.y)
                for a, b in zip(lines, lines[1:]))
                or sum(min(r.end, len(entries[i].text)) - max(0, r.begin) for r in lines) < .45 * len(entries[i].text)):
            continue
        if any(abs(r.size - size) > .26 for r in lines):
            return {}  # Never apply a uniform adjustment to mixed reference sizes.
        accepted[i] = lines
        pairs = [(a, b) for a, b in zip(lines, lines[1:]) if body._same_column(a, b) and abs(a.end - b.begin) <= 3]
        if pairs:
            pitches[i] = [b.y - a.y for a, b in pairs]
        first = lines[0]
        if not -4 <= first.begin <= 0:
            continue
        if pairs and pairs[0][0] is first and abs(pitches[i][0] - pitch) < .3:
            indents.append(pairs[0][1].x - first.x)
        if i - 1 in accepted:
            last = accepted[i - 1][-1]
            if (body._same_column(last, first) and abs(last.end - len(entries[i - 1].text)) <= 2
                    and -.3 <= first.y - last.y - pitch <= pitch):
                gaps.append(max(0, first.y - last.y - pitch))
    distances = [v for group in pitches.values() for v in group]
    report.update(matched_entries=len(matches), accepted_entries=len(accepted), line_pairs=len(distances),
                  paired_entries=len(pitches), adjacent_entries=len(gaps), indent_samples=len(indents))
    measured = body._consensus([median(group) for group in pitches.values()], .3)
    if (len(accepted) < max(5, .65 * len(entries)) or len(distances) < 5 or len(gaps) < 3
            or measured is None or abs(measured - pitch) > .06 or not 1.05 * size <= pitch <= 1.7 * size
            or sum(abs(x - pitch) <= .3 for x in distances) < .85 * len(distances)):
        return {}
    face, votes = Counter(Counter(r.face for r in rows).most_common(1)[0][0]
                          for rows in accepted.values()).most_common(1)[0]
    if votes < .7 * len(accepted):
        return {}
    report.update(reference_font=face, pitch_pt=round(measured, 3), median_gap_pt=round(median(gaps), 3),
                  max_pitch_deviation_pt=round(max(abs(value - pitch) for value in distances), 3))
    gap = body._consensus(gaps, .35, minimum=5)
    if gap is not None and round(gap * 20) < report['after_twips']:
        report['after_twips'] = round(gap * 20)
    # Right-aligned numeric labels move the first glyph of one-digit entries.
    # Use the wider label group only when it has a clear majority.
    if len(indents) >= 5:
        indent = median(indents)
        if (0 <= indent < report['hanging_twips'] / 20 - .5
                and sum(abs(v - indent) <= .65 for v in indents) >= .7 * len(indents)):
            report['hanging_twips'] = round(indent * 20)
    return accepted


def _ink_bounds(entries, files, faces, size):
    """Bound the actual Latin outlines, including composite accents and italics.

    No shaping, fallback, collections or synthetic faces in an exact line box.
    Keep independent maxima since editing can put any two glyphs on one line.
    """
    used = defaultdict(set)
    for entry in entries.values():
        for run in entry.node.findall(W + 'r'):
            italic = run.find(f'{W}rPr/{W}i')
            if run.find(f'{W}rPr/{W}b') is not None or (italic is not None and italic.attrib):
                return None
            chars = used['regular' if italic is None else 'italic']
            for ch in _text(run):
                if ch.isspace():
                    continue
                if ch not in fonts._ASCII and ch not in '–—’' and not unicodedata.name(ch, '').startswith('LATIN '):
                    return None
                chars.add(ch)
    top = bottom = 0
    for variant, chars in used.items():
        face = faces[variant]
        paths = [p for p, names in files.items() if p.name == face['file'] and face['postscript'] in names]
        if len(paths) != 1 or paths[0].suffix.lower() != '.ttf':
            return None
        with paths[0].open('rb') as stream, TTFont(stream, lazy=True) as font:
            expected = 'TimesNewRomanPSMT' if variant == 'regular' else 'TimesNewRomanPS-ItalicMT'
            if face['postscript'] != expected or font['name'].getDebugName(6) != expected:
                return None
            glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
            factor = size / font['head'].unitsPerEm
            for ch in chars:
                pen = BoundsPen(glyphs)
                glyphs[cmap[ord(ch)]].draw(pen)
                if not pen.bounds:
                    return None
                top = max(top, pen.bounds[3] * factor)
                bottom = max(bottom, -pen.bounds[1] * factor)
    return dict(up_pt=round(top, 4), down_pt=round(bottom, 4), characters=sum(map(len, used.values())))


def _exact_leading(entries, files, faces, report):
    # Restrict fixed boxes to the measured Times metrics. A tall accent, a
    # combining sequence, or even one unverified face keeps expandable lines.
    size, pitch = report['half_points'] / 2, report['line_twips'] / 20
    if (report['default_family'] != 'Times New Roman'
            or not re.fullmatch(r'TeXGyreTermesX?-Regular|Times-Roman|TimesNewRomanPSMT|NimbusRom(?:an-Regular|No9L-Regu)',
                                report['reference_font'], re.I)
            or report['entries'] != len(entries) or report['accepted_entries'] < .9 * len(entries)
            or report['paired_entries'] < 8 or report['line_pairs'] < 12
            or report['max_pitch_deviation_pt'] > .06 or round(report['pitch_pt'] * 20) != report['line_twips']
            or not .03 <= (report['max_line_pt'] - pitch) / size <= .06):
        return
    try:
        ink = _ink_bounds(entries, files, faces, size)
    except Exception as error:  # Missing or unreadable outlines do not invalidate measured advances.
        report['ink_error'] = type(error).__name__
        return
    if ink is None:
        return
    clearance = pitch - ink['up_pt'] - ink['down_pt']
    report['ink_bounds'] = dict(**ink, clearance_pt=round(clearance, 4))
    if (0 < ink['up_pt'] <= .71 * size and 0 < ink['down_pt'] <= .22 * size
            and clearance >= max(1.5, .15 * size)):
        report.update(line_rule='exact', line_updates=len(entries))


def _font(entries, accepted, report, exact=True):
    family, source = report['default_family'], report['reference_font']
    files = defaultdict(lambda: defaultdict(set))
    for name, ps, path in fonts._installed():
        if name and ps and path:
            files[name][Path(path)].add(ps)
    required = fonts._ASCII.union(*[set(_text(p.node)) for p in entries.values()])
    if family in files:
        record, widths = fonts._family(family, files[family], required)
        if not record['risks']:
            report['max_line_pt'] = round(max(f['line_em'] for f in record['faces'].values())
                                          * report['half_points'] / 2, 4)
            if exact:
                _exact_leading(entries, files[family], record['faces'], report)
            return family, widths
    # A missing sans default is unsafe for a confirmed serif bibliography.
    # Require an installed, style-linked replacement with matching advances.
    if family == 'Calibri' and family not in files and any(re.fullmatch(p, source, re.I) for p, _ in fonts._SOURCES):
        glyphs = Counter((c['text'], c['x1'] - c['x0']) for lines in accepted.values() for line in lines
                         for c in line.chars if c['fontname'].split('+')[-1] == source
                         and c['text'] in fonts._ASCII and c['text'].isalpha())
        if glyphs.total() >= 100:
            for name in ('Georgia', 'Times New Roman', 'Liberation Serif'):
                if name not in files:
                    continue
                record, widths = fonts._family(name, files[name], required)
                if record['risks']:
                    continue
                fonts._measure(record, widths, glyphs, Counter(), report['half_points'] / 2)
                if (0 < record['max_line_pt'] <= report['line_twips'] / 20 and record['width_error'] <= .07
                        and abs(record['width_bias']) <= .03):
                    report.update(width_error=record['width_error'], width_bias=record['width_bias'],
                                  max_line_pt=record['max_line_pt'])
                    return name, widths
    return family, None


def _wrap(words, column, indent, space, tracking, scale):
    """Regular-face word advance proxy. Never use its breaks in the document."""
    lines, used = 1, 0
    for advance, count in words:
        width = advance * scale / 100 + count * tracking / 20
        if used and used + width > column:
            lines += 1
            used = indent
        used += width + space * scale / 100 + tracking / 20
    return lines


def _words(entry, widths, size):
    return [(sum(widths[c] for c in word) * size, len(word)) for word in _text(entry.node).split()]


def _width(entries, accepted, column, widths, report):
    groups = defaultdict(list)
    samples = []
    size, indent = report['half_points'] / 2, report['hanging_twips'] / 20
    for i, rows in accepted.items():
        for a, b in zip(rows, rows[1:]):
            if not body._same_column(a, b) or abs(a.end - b.begin) > 3 or abs(b.y - a.y - report['pitch_pt']) > .3:
                continue
            span = column - (indent if a.begin > 0 else 0)
            sample = body._line_width(a, span, widths, size, report['reference_font'])
            if sample:
                groups[i].append(sample)
        # A label may be PDF-only. Require the entire remaining text and all
        # consecutive baselines before treating a row count as a target.
        if (len(rows) < 2 or not -4 <= rows[0].begin <= 0 or rows[-1].end != len(entries[i].text)
                or any(not body._same_column(a, b) or a.end != b.begin or abs(b.y - a.y - report['pitch_pt']) > .3
                       for a, b in zip(rows, rows[1:]))):
            continue
        text = _key(''.join(g['text'] for row in rows for g in row.chars))
        if text[-rows[0].begin:] != entries[i].text:
            continue
        words = _words(entries[i], widths, size)
        if words and max(x for x, _ in words) <= column - indent:
            samples.append((words, len(rows)))
    profile = report['width_profile'] = body._width(groups)
    tracking = profile.pop('tracking_twips', 0)
    scale = profile.pop('width_percent', 100)
    profile.update(proposed_tracking_twips=tracking, proposed_width_percent=scale)
    if len(samples) < 5 or profile.get('flow_ratio', 1) >= .98 or tracking >= 0:
        return
    # The full-line width estimate is an upper bound. Prefer the least change
    # that improves whole-entry wrapping without undershooting the reference.
    target = sum(n for _, n in samples)
    tracking = max(-2, tracking)
    options = [(t, 100) for t in range(0, tracking - 1, -1)]
    options.extend((tracking, w) for w in range(99, max(98, scale) - 1, -1))
    trials = []
    for t, scale in options:
        counts = [_wrap(words, column, indent, widths[' '] * size, t, scale) for words, _ in samples]
        error = sum(abs(count - n) for count, (_, n) in zip(counts, samples))
        trials.append(dict(tracking_twips=t, width_percent=scale, lines=sum(counts), absolute_error=error))
    profile.update(complete_entries=len(samples), reference_lines=target, regular_face_estimates=trials)
    best = min((trial for trial in trials if trial['lines'] >= target),
               key=lambda trial: trial['absolute_error'], default=trials[0])
    if trials[0]['absolute_error'] - best['absolute_error'] >= 2:
        report.update(tracking_twips=best['tracking_twips'], width_percent=best['width_percent'])


def _page_lines(page, starts, left, indent, pitch, size):
    """Read short tails missed by the anchors, requiring every entry in full."""
    rows = iter(sorted(((y, chars) for y, chars in body._rows(page) if y >= starts[0][1].y),
                       key=lambda row: row[0]))
    counts, gaps = [], []
    end = None
    for entry, start in starts:
        if end is not None:
            gaps.append(start.y - end - pitch)
        remaining, count = entry.text, 0
        while remaining:
            y, chars = next(rows, (None, None))
            if (not chars or abs(y - (end + pitch if count else start.y)) > .06
                    or abs(chars[0]['x0'] - left - (indent if count else 0)) > .1 * size
                    or any(abs(c['size'] - size) > .26 for c in chars)):
                return None
            text = _key(''.join(c['text'] for c in chars))
            if not text or not remaining.startswith(text):
                return None
            remaining = remaining[len(text):]
            count += 1
            end = y
        counts.append(count)
    if min(gaps) <= 0 or max(gaps) > pitch or max(gaps) - min(gaps) > .35:
        return None
    return counts, median(gaps)


def _page_spacing(pages, entries, matches, column, widths, report):
    """Bound a single reflowable gap when TeX stretches each page differently."""
    if (report['line_rule'] != 'exact' or report['after_twips'] != DEFAULT_AFTER_TWIPS
            or not isinstance(pages, Sequence) or len(matches) != len(entries)):
        return
    for rows in matches.values():
        if rows[0].begin or any(a.page != b.page or a.end > b.begin for a, b in zip(rows, rows[1:])):
            return  # Ambiguous anchors or an entry spanning a page break.
    size, pitch = report['half_points'] / 2, report['pitch_pt']
    indent = report['hanging_twips'] / 20
    starts = [(entry, matches[i][0]) for i, entry in entries.items()]
    first = starts[0][1]
    gaps, limits = [], []
    total = extra = 0
    for number, group in groupby(starts, key=lambda pair: pair[1].page):
        batch = list(group)
        if number != first.page + len(gaps) or len(batch) < 4:
            return
        measured = _page_lines(pages[number], batch, first.x, indent, pitch, size)
        if measured is None:
            return
        counts, gap = measured
        overflow = 0
        for (entry, _), count in zip(batch, counts):
            words = _words(entry, widths, size)
            if not words or max(w for w, _ in words) > column - indent:
                return
            estimate = _wrap(words, column, indent, widths[' '] * size,
                             report['tracking_twips'], report['width_percent'])
            overflow += max(0, estimate - count)
        # Pay for extra wraps locally and leave one line free for natural
        # pagination. Never transfer spare space from a looser page.
        limits.append(gap - pitch * (overflow + 1) / (len(batch) - 1))
        gaps.append(gap)
        total += sum(counts)
        extra += overflow
    if len(gaps) < 3 or body._consensus(gaps, .35) is not None:
        return
    report['gap_profile'] = dict(pages=len(gaps), reference_lines=total, extra_lines=extra,
                                 min_gap_pt=round(min(gaps), 3), max_gap_pt=round(max(gaps), 3))
    # A word-width estimate cannot predict the start of each page after
    # repagination. Split the remaining slack between spacing and reflow.
    spare = max(0, int(min(limits) * 20) - report['after_twips'])
    report['gap_profile']['spare_twips'] = spare
    report['after_twips'] += spare // 2


def _update(p, report, after, hanging, *, last):
    pp = p.find(W + 'pPr')
    if report['line_rule'] == 'exact':
        spacing = body._property(pp, 'spacing')
        spacing.set(W + 'lineRule', 'exact')
        spacing.set(W + 'line', str(report['line_twips']))
    if report['after_twips'] < after or (not last and report['after_twips'] > after):
        body._property(pp, 'spacing').set(W + 'after', str(report['after_twips']))
    if report['hanging_twips'] != hanging:
        ind = body._property(pp, 'ind')
        for tag in ('left', 'hanging'):
            ind.set(W + tag, str(report['hanging_twips']))
    substitute = report['family'] != report['default_family']
    if not substitute and not report['tracking_twips']:
        return
    if substitute:
        # The paragraph mark can otherwise keep the fallback font's line box.
        mark = etree.SubElement(pp, W + 'rPr')
        etree.SubElement(mark, W + 'rFonts', {W + k: report['family'] for k in ('ascii', 'hAnsi')})
    for run in p.findall(W + 'r'):
        rp = run.find(W + 'rPr')
        if rp is None:
            rp = etree.Element(W + 'rPr')
            run.insert(0, rp)
        if substitute:
            rp.insert(0, etree.Element(W + 'rFonts', {W + k: report['family'] for k in ('ascii', 'hAnsi')}))
        if report['tracking_twips']:
            etree.SubElement(rp, W + 'spacing', {W + 'val': str(report['tracking_twips'])})
        if report['width_percent'] != 100:
            etree.SubElement(rp, W + 'w', {W + 'val': str(report['width_percent'])})


def apply(document, styles, pages, *, exact=True):
    """Edit only native entry properties. Pass exact=False to retain expandable leading."""
    report = dict(status='skipped', layout_verified=False, changed_paragraphs=0)
    style = _style(styles)
    controls = document.xpath('./w:body/w:sdt[w:sdtPr/w:tag/@w:val="tex2word:bibliography"]',
                              namespaces={'w': W[1:-1]})
    if not style or len(controls) != 1:
        return {**report, 'reason': 'missing or custom calibrated bibliography'}
    family, half, line, after, hanging = style
    control = controls[0]
    ps = [p for p in control.findall(f'{W}sdtContent/{W}p') if body._style(p) == 'Bibliography']
    entries = {i: body._Paragraph(p, _key(_text(p)), [], None) for i, p in enumerate(ps) if _eligible(p)}
    # Retain calibrated size and leading. Only promote the floor to a fixed
    # height after checking both uniform baselines and the installed outlines.
    report.update(entries=len(ps), eligible_entries=len(entries), default_family=family, half_points=half,
                  line_twips=line, line_rule='atLeast', line_updates=0, after_twips=after, hanging_twips=hanging,
                  tracking_twips=0, width_percent=100)
    if (len(entries) < 5 or not 12 <= half <= 28 or not 120 <= line <= 480
            or not 0 <= hanging <= 720 or not 0 <= after <= 480):
        return {**report, 'reason': 'insufficient plain calibrated entries'}
    try:
        matches = body._match(pages, entries)
        accepted = _measure(matches, entries, report)
    except Exception as error:  # PDF resources are resolved lazily by pdfplumber.
        return {**report, 'reason': 'unavailable reference', 'error': type(error).__name__}
    if not accepted:
        return {**report, 'reason': 'insufficient uniform reference evidence'}
    try:
        report['family'], widths = _font(entries, accepted, report, exact)
    except Exception as error:
        report.update(family=family, font_error=type(error).__name__)
        widths = None
    sections = control.xpath('following::w:sectPr[1]', namespaces={'w': W[1:-1]})
    column = body._column(sections[0]) if sections else None
    if widths and column and 120 <= column <= 700:
        _width(entries, accepted, column, widths, report)
        if (after == DEFAULT_AFTER_TWIPS and _value(sections[0], W + 'cols', 'num') in (None, '1')
                and control.find(f'{W}sdtPr/{W}lock') is None
                and control.find(W + 'sdtContent')[-len(ps):] == ps):
            _page_spacing(pages, entries, matches, column, widths, report)
    if (not report['line_updates'] and after == report['after_twips'] and hanging == report['hanging_twips']
            and family == report['family'] and not report['tracking_twips']):
        return {**report, 'reason': 'no supported adjustment'}
    for i, entry in entries.items():
        _update(entry.node, report, after, hanging, last=i == len(ps) - 1)
    return {**report, 'status': 'applied', 'changed_paragraphs': len(entries)}
