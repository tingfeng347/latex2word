"""Calibrate the native document's inherited Latin face, never individual runs.

A PDF subset name is evidence about the source, not a font installation. Match
plain prose first, then compare registered, style-linked faces at the *existing*
Word size. Widths and line metrics are reflow proxies, not a pagination test.
"""
from collections import Counter, defaultdict
from itertools import groupby
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import unicodedata

from fontTools.ttLib import TTCollection, TTFont

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
_ASCII = frozenset(map(chr, range(32, 127)))
_VARIANTS = ('regular', 'bold', 'italic', 'bolditalic')
_SNIPPET = 14
# Only regular text faces. In particular CMMI, CMSY, CMTT and Libertine's
# italic / bold / display cuts do not identify the default roman face.
_SOURCES = (
    (r'CMR\d+|CMUSerif-Roman|LMRoman\d+-Regular', ('CMU Serif', 'Latin Modern Roman')),
    (r'LinLibertineT|LinLibertineO|LinuxLibertineO(?:-Regular)?|LibertinusSerif-Regular',
     ('Linux Libertine O', 'Linux Libertine', 'Libertinus Serif')),
    (r'TeXGyreTermesX?-Regular', ('TeX Gyre TermesX', 'TeX Gyre Termes')),
    (r'Times-Roman', ('Times',)),
    (r'TimesNewRomanPSMT', ('Times New Roman',)),
    (r'NimbusRom(?:an-Regular|No9L-Regu)', ('Nimbus Roman',)),
    (r'TeXGyrePagella-Regular|Palatino-Roman', ('TeX Gyre Pagella', 'Palatino')),
)
# Restrict substitutes to real text serifs. The list establishes no ranking.
_SERIFS = ('Times New Roman', 'Liberation Serif', 'Nimbus Roman', 'Cochin', 'Baskerville',
           'Charter', 'Georgia', 'Palatino', 'Athelas', 'STIX Two Text')


def _mac_fonts():
    """Read active PostScript names and file URLs, including the user's fonts.

    Fontconfig on macOS also lists files not in the available font collection.
    Use CoreText directly so this does not require PyObjC or register any fonts.
    """
    import ctypes as c

    cf = c.CDLL('/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation')
    ct = c.CDLL('/System/Library/Frameworks/CoreText.framework/CoreText')
    ptr, index = c.c_void_p, c.c_long

    def bind(lib, name, result, *args):
        function = getattr(lib, name)
        function.restype, function.argtypes = result, args
        return function

    available = bind(ct, 'CTFontCollectionCreateFromAvailableFonts', ptr, ptr)
    descriptors = bind(ct, 'CTFontCollectionCreateMatchingFontDescriptors', ptr, ptr)
    attribute = bind(ct, 'CTFontDescriptorCopyAttribute', ptr, ptr, ptr)
    count = bind(cf, 'CFArrayGetCount', index, ptr)
    item = bind(cf, 'CFArrayGetValueAtIndex', ptr, ptr, index)
    string = bind(cf, 'CFStringGetCString', c.c_bool, ptr, c.c_char_p, index, c.c_uint32)
    path = bind(cf, 'CFURLGetFileSystemRepresentation', c.c_bool, ptr, c.c_bool, c.c_char_p, index)
    release = bind(cf, 'CFRelease', None, ptr)
    keys = [ptr.in_dll(ct, f'kCTFont{key}Attribute') for key in ('FamilyName', 'Name', 'URL')]
    buffer = c.create_string_buffer(4096)
    collection = available(None)
    if not collection:
        return
    try:
        faces = descriptors(collection)
    finally:
        release(collection)
    if not faces:
        return
    try:
        for i in range(count(faces)):
            descriptor = item(faces, i)
            fields = []
            for key in keys:
                value = attribute(descriptor, key)
                if not value:
                    break
                try:
                    ok = (path(value, True, buffer, len(buffer)) if key is keys[-1]
                          else string(value, buffer, len(buffer), 0x08000100))  # UTF-8
                    if not ok:
                        break
                    fields.append(buffer.value.decode('utf-8'))
                finally:
                    release(value)
            if len(fields) == 3:
                yield tuple(fields)
    finally:
        release(faces)


def _installed():
    if sys.platform == 'darwin':
        return list(_mac_fonts())
    result = subprocess.run(['fc-list', '--format', '%{family[0]}\t%{postscriptname}\t%{file}\n'],
                            check=True, timeout=8, capture_output=True, text=True)
    return [tuple(row.split('\t')) for row in result.stdout.splitlines() if row.count('\t') == 2]


def _face(font, family, registered, required):
    names = font['name']
    ps = names.getDebugName(6)
    if (ps not in registered or names.getDebugName(1) != family or 'fvar' in font
            or font['post'].isFixedPitch or not any(t in font for t in ('glyf', 'CFF ', 'CFF2'))):
        return None
    style = (names.getBestSubFamilyName() or '').lower().replace(' ', '')
    if style in ('roman', 'normal', 'book'):
        style = 'regular'
    os2, head, hhea = font['OS/2'], font['head'], font['hhea']
    weights = (600, 800) if 'bold' in style else (350, 500)
    if (style not in _VARIANTS or os2.usWidthClass != 5 or not weights[0] <= os2.usWeightClass <= weights[1]
            or bool(head.macStyle & 1 or os2.fsSelection & 32) != ('bold' in style)
            or bool(head.macStyle & 2 or os2.fsSelection & 1) != ('italic' in style)):
        return None
    em = head.unitsPerEm
    cmap, advances = font.getBestCmap(), font['hmtx']
    widths = {}
    for char in required:
        glyph = cmap.get(ord(char))
        if glyph and 0 < font.getGlyphID(glyph) < font['maxp'].numGlyphs:
            width = advances[glyph][0] / em
            if 0 < width < 4 or (width == 0 and unicodedata.combining(char)):
                widths[char] = width
    # An alias to a single placeholder can pass a simple cmap membership test.
    if len({cmap.get(ord(c)) for c in _ASCII if c in widths}) != len(_ASCII & widths.keys()):
        return None
    return style, ps, widths, (hhea.ascent - hhea.descent + hhea.lineGap) / em


def _family(family, files, required):
    """Cross-check registration against the actual SFNT face, not its filename."""
    record = {'family': family, 'faces': {}, 'risks': []}
    if not files:
        record['risks'].append('not_registered')
        return record, None
    regular = None
    for file, registered in sorted(files.items()):
        try:
            collection = file.suffix.lower() in ('.ttc', '.otc')
            reader = TTCollection if collection else TTFont
            # Keep ownership if the font constructor raises before __enter__.
            with file.open('rb') as stream, reader(stream, lazy=True) as fonts:
                for font in (fonts.fonts if collection else [fonts]):
                    face = _face(font, family, registered, required)
                    if face is None:
                        continue
                    style, ps, widths, height = face
                    if style in record['faces']:
                        record['risks'].append('ambiguous_face')
                        continue
                    missing = required - widths.keys()
                    record['faces'][style] = {
                        'postscript': ps, 'file': file.name, 'line_em': round(height, 5),
                        'ascii': len(_ASCII - missing), 'missing': len(missing),
                        'missing_sample': [f'U+{ord(ch):04X}' for ch in sorted(missing)[:8]],
                    }
                    if style == 'regular' and not missing.intersection(_ASCII):
                        regular = widths
        except Exception as error:  # corrupt, stale or unsupported local font file
            record['risks'].append(f'unreadable_font:{type(error).__name__}')
    faces = record['faces']
    if set(faces) != set(_VARIANTS) or len({f['postscript'] for f in faces.values()}) != len(_VARIANTS):
        record['risks'].append('incomplete_family')
    if any(face['missing'] for face in faces.values()):
        record['risks'].append('missing_glyphs')
    return record, regular


def _letters(text):
    return re.sub('[^a-zA-Z]', '', text).lower()


def _snippets(text, step=1):
    letters = _letters(text)
    return (letters[i:i+_SNIPPET] for i in range(0, len(letters) - _SNIPPET + 1, step))


def _has_latin_font(properties):
    slots = properties.find(W + 'rFonts') if properties is not None else None
    return (slots is not None and any(W + attr in slots.attrib for attr in ('ascii', 'asciiTheme'))
            and any(W + attr in slots.attrib for attr in ('hAnsi', 'hAnsiTheme')))


def _prose(document, styles):
    # Measure only the direct story's unformatted prose. Also check character
    # coverage outside the sample because other styles may inherit docDefaults.
    extra = set()
    explicit = {s.get(W + 'styleId') for s in styles.findall(W + 'style')
                if _has_latin_font(s.find(W + 'rPr'))}
    anchors, body = set(), Counter()
    for paragraph in document.iter(W + 'p'):
        style = paragraph.find(f'{W}pPr/{W}pStyle')
        sid = style.get(W + 'val') if style is not None else 'Normal'
        if sid in explicit:
            continue
        plain = sid == 'Normal' and paragraph.getparent().tag == W + 'body'
        for run in paragraph.iterfind(f'.//{W}r'):
            prop = run.find(W + 'rPr')
            if prop is not None:
                rs = prop.find(W + 'rStyle')
                if _has_latin_font(prop) or (rs is not None and rs.get(W + 'val') in explicit):
                    continue
            text = ''.join(t.text or '' for t in run.findall(W + 't'))
            extra.update(char for char in text if ord(char) > 126)
            if not plain or run.getparent() is not paragraph or (prop is not None and len(prop)):
                continue
            body.update(char for char in text if ord(char) >= 32)
            anchors.update(_snippets(text, _SNIPPET))
    return anchors, body, _ASCII | extra


def _key(char):
    size = char.get('size', 0)
    if not char.get('upright', True) or not 5 <= size <= 24:
        return None
    return re.sub(r'^[A-Z]{6}\+', '', char.get('fontname', '')), round(size * 2) / 2


def _reference(pages, anchors, report):
    # A repeated header or a long bibliography cannot outvote unique snippets
    # from the native body. Spaces and ligature expansion vary across PDFs.
    matches = defaultdict(set)
    widths, pitches, expected = defaultdict(Counter), defaultdict(Counter), Counter()
    for page in pages:
        for key, group in groupby(page.chars, key=_key):
            if not key:
                continue
            chars = list(group)
            hits = anchors.intersection(_snippets(''.join(c['text'] for c in chars)))
            if not hits:
                continue
            matches[key].update(hits)
            previous = None
            for c in chars:
                # width is in page points including the text matrix. adv may
                # be in untransformed space, especially in office exports.
                width = c.get('width', c.get('adv', 0))
                if c['text'] in _ASCII and c['text'] != ' ':
                    expected[key] += 1
                    if 0.05 * key[1] < width < 1.6 * key[1]:
                        widths[key][c['text'], round(width, 4)] += 1
                top = c.get('top')
                if top is not None and previous is not None and 0.9 * key[1] < top - previous < 1.8 * key[1]:
                    pitches[key][round(top - previous, 2)] += 1
                previous = top
    if not matches:
        return None
    key = max(matches, key=lambda k: len(matches[k]))
    votes, total = len(matches[key]), sum(map(len, matches.values()))
    report.update(source_font=key[0], source_size_pt=key[1], matched=votes, votes=total,
                  measured_glyphs=widths[key].total())
    if (votes < max(10, 0.5 * len(anchors), 0.75 * total)
            or widths[key].total() < max(150, 0.95 * expected[key])
            or len({c for c, _ in widths[key]}) < 15 or len({w for _, w in widths[key]}) < 5):
        return None
    gaps = pitches[key]
    if gaps:
        mode = gaps.most_common(1)[0][0]
        cluster = [v for v in gaps.elements() if abs(v - mode) <= 0.1]
        if len(cluster) >= max(5, 0.6 * gaps.total()):
            report['reference_pitch_pt'] = median(cluster)
    return widths[key]


def _measure(record, advances, widths, body, size):
    # Absolute error prevents a wide 'm' cancelling a narrow 'i'. Signed
    # error and the DOCX total (including spaces) estimate wrapping pressure.
    total = sum(width * n for (_, width), n in widths.items())
    errors = [(advances[char] * size - width) * n for (char, width), n in widths.items()]
    record.update(width_error=round(sum(map(abs, errors)) / total, 6),
                  width_bias=round(sum(errors) / total, 6),
                  line_pt=round(record['faces']['regular']['line_em'] * size, 4),
                  max_line_pt=round(max(f['line_em'] for f in record['faces'].values()) * size, 4))
    if body.keys() <= advances.keys():
        record['body_advance_pt'] = round(sum(advances[c] * size * n for c, n in body.items()), 3)


def _evaluate(candidate, default, pitch):
    risks = candidate['risks']
    if 'width_error' not in candidate:
        return
    # Conservative tolerances for selection, not guarantees about any renderer.
    if not pitch:
        risks.append('unknown_line_budget')
    elif candidate['max_line_pt'] > pitch * 1.05 or candidate['line_pt'] <= 0:
        risks.append('line_height_risk')
    if candidate['width_error'] > 0.04 or abs(candidate['width_bias']) > 0.02:
        risks.append('width_mismatch')
    if default.get('body_advance_pt') and candidate.get('body_advance_pt'):
        change = candidate['body_advance_pt'] / default['body_advance_pt'] - 1
        candidate['body_width_change'] = round(change, 6)
        if change > 0.02:
            risks.append('reflow_risk')
    if candidate['same_source']:
        if 'width_error' in default and candidate['width_error'] > default['width_error'] + 0.005:
            risks.append('worse_than_default')
    elif not default.get('body_advance_pt') or set(default['risks']) - {'missing_glyphs'}:
        risks.append('unverified_default')
    elif (candidate['width_error'] > 0.8 * default['width_error']
          or candidate['width_error'] > default['width_error'] - 0.005
          or abs(candidate['width_bias']) > abs(default['width_bias'])):
        risks.append('insufficient_improvement')


def _select(report, required, body, widths, installed):
    files = defaultdict(lambda: defaultdict(set))
    source, current = report['source_font'], report['default_family']
    direct = set()
    for family, ps, file in installed:
        if family and ps and file and not family.startswith('.'):
            files[family][Path(file)].add(ps)
            if ps == source:
                direct.add(family)
    origin = next((names for pattern, names in _SOURCES if re.fullmatch(pattern, source, re.I)), ())
    if len(direct) > 1 or not (origin or direct):
        report['reason'] = 'unknown_source_font'
        return None
    # Never infer lookalikes for an unknown face. Only a verified exact match
    # to the family's regular PostScript name may extend the curated mappings.
    names = dict.fromkeys([current, *sorted(direct), *origin])
    if origin:
        names.update(dict.fromkeys(f for f in _SERIFS if f in files))
    candidates = report['candidates'] = []
    for name in names:
        record, regular = _family(name, files.get(name), required)
        exact = record['faces'].get('regular', {}).get('postscript') == source
        record.update(same_source=exact or name in origin, exact_name=exact)
        if name != current and not origin and not exact:
            record['risks'].append('not_regular_source')
        if regular:
            _measure(record, regular, widths, body, report['size_pt'])
        candidates.append(record)
    default = candidates[0]
    if 'width_error' not in default or set(default['risks']) - {'missing_glyphs'}:
        report['default_fallback_unknown'] = True
    budgets = [report[k] for k in ('reference_pitch_pt', 'doc_line_pt') if k in report]
    for candidate in candidates[1:]:
        _evaluate(candidate, default, min(budgets) if budgets else None)
    if default['same_source'] and not default['risks']:
        report.update(reason='already_same_source', uncertain=False)
        return None
    choices = [c for c in candidates[1:] if not c['risks']]
    if not choices:
        report['reason'] = 'no_safe_improvement'
        return None
    return min(choices, key=lambda c: (not c['exact_name'], not c['same_source'], c['width_error']))


def apply(document, styles, pages):
    """Return JSON diagnostics. The caller owns the PDF and writes the package."""
    report = {'status': 'skipped', 'uncertain': True, 'layout_verified': False}
    defaults = styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr')
    normal = styles.find(f'{W}style[@{W}styleId="Normal"]')
    if (defaults is None or normal is None or normal.find(W + 'basedOn') is not None
            or normal.get(W + 'type', 'paragraph') != 'paragraph'
            or any(s is not normal and s.get(W + 'type') == 'paragraph'
                   and s.get(W + 'default') in ('1', 'true', 'on') for s in styles.findall(W + 'style'))
            or normal.find(W + 'rPr') is not None or normal.find(f'{W}pPr/{W}spacing') is not None
            or any(defaults.find(W + prop) is not None for prop in ('b', 'i', 'w', 'spacing', 'position'))):
        return {**report, 'reason': 'custom_or_missing_normal'}
    fonts = defaults.find(W + 'rFonts')
    family = fonts.get(W + 'ascii') if fonts is not None else None
    if (family not in ('Calibri', 'Times New Roman') or fonts.get(W + 'hAnsi') != family
            or len(defaults.findall(W + 'rFonts')) != 1
            or any(W + attr in fonts.attrib for attr in ('asciiTheme', 'hAnsiTheme'))):
        return {**report, 'reason': 'custom_or_missing_font'}
    size = defaults.find(W + 'sz')
    value = size.get(W + 'val', '') if size is not None else ''
    if not re.fullmatch(r'\d{2}', value) or not 10 <= int(value) <= 48:
        return {**report, 'reason': 'unknown_body_size'}
    report.update(default_family=family, size_pt=int(value) / 2,
                  width_metric='sum(abs(hmtx_pt - pdf_width_pt)) / sum(pdf_width_pt)',
                  line_metric='hhea ascent - descent + lineGap')
    spacing = styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr/{W}spacing')
    if spacing is not None and spacing.get(W + 'lineRule') in ('atLeast', 'exact'):
        line = spacing.get(W + 'line', '')
        if re.fullmatch(r'\d{1,4}', line):
            report['doc_line_pt'] = int(line) / 20
    anchors, body, required = _prose(document, styles)
    report.update(anchors=len(anchors), body_chars=body.total(), required_glyphs=len(required))
    if len(anchors) < 10:
        return {**report, 'reason': 'insufficient_plain_prose'}
    try:
        widths = _reference(pages, anchors, report)
    except Exception as error:  # pdfplumber resolves page resources lazily
        return {**report, 'reason': 'pdf_unavailable', 'error': type(error).__name__}
    if not widths:
        return {**report, 'reason': 'weak_or_ambiguous_reference'}
    if report['source_size_pt'] != report['size_pt']:
        return {**report, 'reason': 'size_mismatch'}
    report['registry'] = 'CoreText' if sys.platform == 'darwin' else 'fontconfig'
    try:
        installed = _installed()
    except (OSError, subprocess.SubprocessError, AttributeError, ValueError) as error:
        return {**report, 'reason': 'registry_unavailable', 'error': type(error).__name__}
    chosen = _select(report, required, body, widths, installed)
    if chosen:
        for slot in ('ascii', 'hAnsi'):
            fonts.set(W + slot, chosen['family'])
        report.update(status='applied', selected_family=chosen['family'],
                      reason='same_source' if chosen['same_source'] else 'measured_substitute',
                      uncertain=not chosen['same_source'] or report.get('default_fallback_unknown', False))
    return report
