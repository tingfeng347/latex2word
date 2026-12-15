"""Fast diagnostics for comparing native exports against one fixed PDF.

Reference phrases are chosen before examining the export. Check text loss,
anchor coverage and same_page_coverage (both divide by reference anchors)
before comparing distances or font errors, which require unique matches.
The formal visual, searchable-text and DOCX checks remain in verify_pdf_replica.
"""
from __future__ import annotations

from collections import Counter
from contextlib import closing
from ctypes import addressof, c_double, c_float, create_string_buffer
from dataclasses import asdict, dataclass, replace
from functools import lru_cache
from itertools import zip_longest
from math import ceil, hypot, isfinite
from pathlib import Path
import re
from statistics import fmean, median
from threading import Lock
import unicodedata

import pypdfium2 as pdfium
import pypdfium2.raw as pdf


# Same paper tolerance as verify_pdf_replica. No verdict is issued here.
_SIZE_TOLERANCE_PT = 0.05
_PDF_LOCK = Lock()  # Serialize PDFium calls even when comparing candidates in threads.
_CJK = r'\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff\U00020000-\U000323af'
_WORD = re.compile(fr'[{_CJK}]|[^\W_{_CJK}]+')
_IDEOGRAPH = re.compile(fr'[{_CJK}]')
_SUBSET = re.compile(r'^[A-Z]{6}\+')
_MAX_GAP_EM = 2.0  # A wide blank on a common baseline can be a column gutter.
# These names only identify candidates for a live outline comparison.
# In particular CMR9, CMMI10 and the bold/italic cuts are different designs.
_PROBE_FACES = {('CMR10', 'Computer Modern'), ('CMUSerif-Roman', 'CMU Serif')}


@dataclass(frozen=True, slots=True)
class _Face:
    full_name: str | None
    name: str | None
    family: str | None
    embedded: bool | None


def _font_name(getter, font):
    length = getter(font, None, 0)
    if not 1 < length <= 4096:
        return None
    buf = create_string_buffer(length)
    if getter(font, buf, length) != length:
        return None
    try:
        name = buf.raw[:-1].decode('utf-8')
    except UnicodeDecodeError:
        return None
    return name if name.strip() and name.isprintable() else None


def _face(font):
    if not font:
        return _Face(None, None, None, None)
    full = _font_name(pdf.FPDFFont_GetBaseFontName, font)
    family = _font_name(pdf.FPDFFont_GetFamilyName, font)
    embedded = pdf.FPDFFont_GetIsEmbedded(font)
    return _Face(full, _SUBSET.sub('', full or '') or None, family,
                 bool(embedded) if embedded in (0, 1) else None)


def _outline(font, code):
    """Compare advances and directed contours in PDFium's em coordinates.

    Contour order and the starting vertex can differ after subsetting. Keep
    every control point, direction and coordinate. No geometric tolerance.
    """
    advance, x, y = c_float(), c_float(), c_float()
    path = pdf.FPDFFont_GetGlyphPath(font, code, 1000)
    if (not path or not pdf.FPDFFont_GetGlyphWidth(font, code, 1000, advance)
            or not isfinite(advance.value) or advance.value <= 0):
        return None
    count = pdf.FPDFGlyphPath_CountGlyphSegments(path)
    if not 2 <= count <= 1024:
        return None
    contours, edges, controls = [], [], []
    start = None
    for i in range(count):
        seg = pdf.FPDFGlyphPath_GetGlyphPathSegment(path, i)
        if not seg or not pdf.FPDFPathSegment_GetPoint(seg, x, y):
            return None
        point = (x.value, y.value)
        if not all(map(isfinite, point)):
            return None
        kind = pdf.FPDFPathSegment_GetType(seg)
        if kind == pdf.FPDF_SEGMENT_MOVETO and start is None:
            start = prev = point
        elif start is None:
            return None
        elif kind == pdf.FPDF_SEGMENT_BEZIERTO and len(controls) < 2:
            controls.append(point)
        elif ((kind == pdf.FPDF_SEGMENT_LINETO and not controls)
              or (kind == pdf.FPDF_SEGMENT_BEZIERTO and len(controls) == 2)):
            edges.append((prev, *controls, point))
            controls.clear()
            prev = point
        else:
            return None
        if pdf.FPDFPathSegment_GetClose(seg):
            if controls or not edges:
                return None
            if prev != start:
                edges.append((prev, start))
            first = min(edges)
            contours.append(min(tuple(edges[j:] + edges[:j])
                                for j, edge in enumerate(edges) if edge == first))
            edges.clear()
            start = None
    if contours and start is None:
        return advance.value, tuple(sorted(contours))
    return None


class _PageFonts:
    """Borrowed PDFium handles are only valid while this page is open."""

    def __init__(self):
        self.objects = {}
        self.fonts = {}
        self.outlines = {}

    def glyph(self, obj, code):
        key = addressof(obj.contents)
        if key not in self.objects:
            font = pdf.FPDFTextObj_GetFont(obj)
            ident = addressof(font.contents) if font else None
            if ident not in self.fonts:
                self.fonts[ident] = _face(font)
            self.objects[key] = (ident, font, self.fonts[ident])
        ident, font, face = self.objects[key]
        proof = None
        if (face.embedded and (face.name, face.family) in _PROBE_FACES
                and code < 128 and chr(code).isalpha()):
            if (ident, code) not in self.outlines:
                self.outlines[ident, code] = _outline(font, code)
            proof = self.outlines[ident, code]
        return face, proof


@dataclass(frozen=True, slots=True, eq=False)
class _Word:
    text: str
    page: int
    x: float
    y: float
    size: float
    raw: str
    glyphs: tuple
    before: str
    gap_before: float
    justified: bool = False

    def point(self):
        return dict(page=self.page, x_pt=round(self.x, 4), y_pt=round(self.y, 4),
                    font_pt=round(self.size, 4))


@dataclass
class _Page:
    size: tuple[float, float]
    paper: tuple[float, float]
    offset: float
    chars: Counter
    words: list[_Word]
    trailing: str


def _text(handle, count, bounds, rotation):
    """Preserve the PDFium character index through Unicode and ligature expansion."""
    left, bottom, right, top = bounds
    box = pdf.FS_RECTF()
    fonts = _PageFonts()
    letters, indices, glyphs, gaps, objects = [], [], [], [], []
    last_end = None
    for i in range(count):
        code = pdf.FPDFText_GetUnicode(handle, i)
        if code == 0xad or (code == 2 and pdf.FPDFText_IsHyphen(handle, i) == 1):
            continue  # discretionary line break inside a word
        if 0xd800 <= code <= 0xdbff and i + 1 < count:
            low = pdf.FPDFText_GetUnicode(handle, i + 1)
            if 0xdc00 <= low <= 0xdfff:
                code = 0x10000 + ((code - 0xd800) << 10) + low - 0xdc00
        elif 0xdc00 <= code <= 0xdfff:
            continue
        char = chr(code) if code <= 0x10ffff else ' '
        obj = None
        if not char.isprintable() or char.isspace() or char == '\ufffd':
            char = ' '
        else:
            obj = pdf.FPDFText_GetTextObject(handle, i)
            if (not obj or pdf.FPDFText_HasUnicodeMapError(handle, i)
                    or pdf.FPDFTextObj_GetTextRenderMode(obj) in
                    (pdf.FPDF_TEXTRENDERMODE_INVISIBLE, pdf.FPDF_TEXTRENDERMODE_CLIP)
                    or not pdf.FPDFText_GetLooseCharBox(handle, i, box)
                    or box.right <= left or box.left >= right or box.top <= bottom or box.bottom >= top):
                char = ' '
        char = unicodedata.normalize('NFKC', char)
        letters.append(char)
        glyph, gap = None, 0.0
        if char != ' ':
            glyph = fonts.glyph(obj, code)
            # Measure empty space between adjacent printed boxes, including
            # punctuation. Word length is a poor proxy in a proportional face.
            start, end = (box.bottom, box.top) if rotation % 2 else (box.left, box.right)
            if rotation >= 2:
                start, end = -end, -start
            if last_end is not None:
                gap = start - last_end
            last_end = end
        objects.extend([addressof(obj.contents) if obj else None] * len(char))
        indices.append(i)
        glyphs.append(glyph)
        gaps.append(gap)
        if len(char) > 1:
            indices.extend([i] * (len(char) - 1))
            glyphs.extend([glyph] * (len(char) - 1))
            gaps.extend([0.0] * (len(char) - 1))
    return ''.join(letters), indices, glyphs, gaps, objects


def _page(page, number, offset, trailing):
    bounds = page.get_bbox()
    left, bottom, right, top = bounds
    rotation = page.get_rotation() // 90
    x0, y0, x1, y1 = page.get_mediabox()
    paper = (x1 - x0, y1 - y0)
    if rotation % 2:
        paper = paper[::-1]
    size = page.get_size()
    if not all(isfinite(v) and v > 0 for v in size + paper):
        raise ValueError(f'Invalid PDF dimensions on page {number}')
    x, y, matrix = c_double(), c_double(), pdf.FS_MATRIX()
    words, owners = [], []
    with closing(page.get_textpage()) as tp:
        handle = tp.raw
        text, indices, glyphs, gaps, objects = _text(handle, tp.count_chars(), bounds, rotation)
        previous = 0
        for token in _WORD.finditer(text):
            i = indices[token.start()]
            if not (pdf.FPDFText_GetCharOrigin(handle, i, x, y)
                    and pdf.FPDFText_GetMatrix(handle, i, matrix)):
                continue
            # WPS often uses Tf ~200 with a 0.05 transform. Project the em
            # perpendicular to the baseline so italic shear adds no height.
            width = hypot(matrix.a, matrix.b)
            if not width:
                continue
            height = abs(matrix.a * matrix.d - matrix.b * matrix.c) / width
            font = pdf.FPDFText_GetFontSize(handle, i) * height
            if font <= 0 or not all(map(isfinite, (font, x.value, y.value))):
                continue
            # Baseline origin in displayed points from the crop's top left.
            u, v = x.value, y.value
            px, py = ((u - left, top - v), (v - bottom, u - left),
                      (right - u, v - bottom), (top - v, right - u))[rotation]
            before = (trailing if previous == 0 else '') + ''.join(text[previous:token.start()].split())
            gap = max(gaps[previous:token.start() + 1])
            previous = token.end()
            ids = set(objects[token.start():previous])
            owners.append(ids.pop() if len(ids) == 1 else None)
            words.append(_Word(token[0].casefold(), number, px, py, font, token[0],
                               tuple(glyphs[token.start():previous]), before, gap))
    chars = Counter(c for c in text if not c.isspace())
    _mark_justification(words, owners)
    return _Page(size, paper, offset, chars, words, ''.join(text[previous:].split()))


def _read(source):
    pages, offset = [], 0.0
    with _PDF_LOCK, pdfium.PdfDocument(source) as doc:
        for number, page in enumerate(doc, 1):
            with closing(page):
                item = _page(page, number, offset, pages[-1].trailing if pages else '')
                pages.append(item)
                offset += item.size[1]
    return pages


def _index(pages):
    """Index all windows, even overlapping ones and those rewrapped onto another page."""
    words = [word for page in pages for word in page.words]
    index = {}
    for start, word in enumerate(words):
        cjk = _IDEOGRAPH.fullmatch(word.text)
        length = 6 if cjk else 3
        span = words[start:start + length]
        if len(span) != length or span[-1].page - word.page > 1:
            continue
        key = tuple(w.text for w in span)
        if not cjk and (sum(map(len, key)) < 10 or sum(any(map(str.isalpha, t)) for t in key) < 2):
            continue
        # A duplicate anywhere, including the same page, destroys uniqueness.
        index[key] = None if key in index else span
    return index


def _same_baseline(a, b):
    return a.page == b.page and abs(a.y - b.y) <= 0.4 * max(a.size, b.size)


def _mark_justification(words, owners):
    """Only treat regular gaps within the same PDF text object as word spacing."""
    for i in range(3, len(words)):
        end = words[i]
        if not _MAX_GAP_EM < end.gap_before / end.size <= 3:
            continue
        if owners[i] is None or len(set(owners[i - 3:i + 1])) != 1:
            continue  # Separate cells can have identical spacing and baselines.
        run = words[i - 3:i + 1]
        gaps = [w.gap_before / w.size for w in run[1:]]
        if (min(gaps) > _MAX_GAP_EM and max(gaps) <= 3 and max(gaps) - min(gaps) <= 0.1
                and all(_same_baseline(w, end) for w in run[:-1])):
            for j in range(i - 2, i + 1):
                words[j] = replace(words[j], justified=True)


def _column_gap(a, b):
    return b.x < a.x or (not b.justified and b.gap_before > _MAX_GAP_EM * max(a.size, b.size))


def _one_line(span):
    """Do not manufacture reference phrases from adjacent columns or page numbers."""
    return all(_same_baseline(a, b) and not _column_gap(a, b)
               for a, b in zip(span, span[1:]))


@lru_cache(maxsize=1)
def _reference(data: bytes):
    # Cache by content, so overwriting a reference in place cannot reuse old anchors.
    pages = _read(data)
    anchors = [[] for _ in pages]
    candidates = {k: s for k, s in _index(pages).items() if s and _one_line(s)}
    # Changing folios can make otherwise repeated running heads appear unique.
    # Only collapse digits for this exclusion, never to manufacture matches.
    marginal = {}
    for key, span in candidates.items():
        word = span[0]
        y = word.y / pages[word.page - 1].size[1]
        if (y < 0.1 or y > 0.9) and any(t.isdecimal() for t in key):
            marginal[key] = tuple('#' if t.isdecimal() else t for t in key)
    repeats = Counter(marginal.values())
    for key, span in candidates.items():
        if key not in marginal or repeats[marginal[key]] == 1:
            anchors[span[0].page - 1].append((key, span))
    return pages, anchors


def _distance(a, b, ref, out):
    # Lay pages end to end using their actual heights. Separately retain the
    # ordinal page delta: crossing a page break may cost very little distance.
    dy = out[b.page - 1].offset + b.y - (ref[a.page - 1].offset + a.y)
    return hypot(b.x - a.x, dy)


def _sample(key, span, index, ref, out):
    a = span[0]
    sample = {'phrase': ' '.join(key), 'reference': a.point()}
    target = index.get(key)
    if not target:
        sample['status'] = 'ambiguous' if key in index else 'missing'
        return sample
    if any(_same_baseline(x, y) and _column_gap(x, y) for x, y in zip(target, target[1:])):
        sample.update(status='missing', reason='column_gap')
        return sample
    # A bag of characters cannot distinguish "a + b - c" from "a - b + c".
    # Check internal non-space separators without using them to break ties.
    if any(x.before != y.before for x, y in zip(span[1:], target[1:])):
        sample.update(status='missing', reason='changed_separator',
                      reference_separators=[x.before for x in span[1:]],
                      exported_separators=[y.before for y in target[1:]])
        return sample
    b = target[0]
    distances = [_distance(x, y, ref, out) for x, y in zip(span, target)]
    sizes = [y.size - x.size for x, y in zip(span, target)]
    sample.update(status='matched', exported=b.point(), exported_end_page=target[-1].page,
                  page_delta=b.page - a.page, distance_pt=round(distances[0], 4),
                  mean_word_distance_pt=_mean(distances),
                  local_distance_pt=round(hypot(b.x - a.x, b.y - a.y), 4),
                  font_mae_pt=_mean([abs(value) for value in sizes]), font_bias_pt=_mean(sizes))
    return sample


def _ratio(count, total):
    return count / total if total else None


def _mean(values):
    return round(fmean(values), 4) if values else None


def _stats(samples):
    hits = [s for s in samples if s['status'] == 'matched']
    same = [s for s in hits if s['page_delta'] == 0
            and s['exported_end_page'] == s['reference']['page']]
    distances = sorted(s['distance_pt'] for s in hits)
    return {
        'reference': len(samples), 'matched': len(hits),
        'missing': sum(s['status'] == 'missing' for s in samples),
        'missing_reasons': dict(Counter(s.get('reason', 'not_found') for s in samples
                                        if s['status'] == 'missing')),
        'ambiguous': sum(s['status'] == 'ambiguous' for s in samples),
        'coverage': _ratio(len(hits), len(samples)),
        'same_page': len(same), 'same_page_rate': _ratio(len(same), len(hits)),
        'same_page_coverage': _ratio(len(same), len(samples)),
        'split': sum(s['exported']['page'] != s['exported_end_page'] for s in hits),
        'mean_abs_page_delta': _mean([abs(s['page_delta']) for s in hits]),
        'mean_distance_pt': _mean(distances),
        'mean_word_distance_pt': _mean([s['mean_word_distance_pt'] for s in hits]),
        'median_distance_pt': round(median(distances), 4) if hits else None,
        'p90_distance_pt': distances[ceil(0.9 * len(hits)) - 1] if hits else None,
        'mean_same_page_distance_pt': _mean([s['local_distance_pt'] for s in same]),
        'font_mae_pt': _mean([s['font_mae_pt'] for s in hits]),
        'font_bias_pt': _mean([s['font_bias_pt'] for s in hits]),
    }


def _coverage(ref, out):
    expected, actual = ref.total(), out.total()
    common = (ref & out).total()
    return {'reference_characters': expected, 'exported_characters': actual,
            'missing_characters': expected - common, 'extra_characters': actual - common,
            'coverage': _ratio(common, expected), 'precision': _ratio(common, actual)}


def _word_pairs(anchors, samples, index):
    """Word identity is its extracted position, even for identical printed text."""
    forward, reverse = {}, {}
    for (key, span), sample in zip(anchors, samples, strict=True):
        for word in span:
            forward.setdefault(word, set())
        if sample['status'] == 'matched':
            for a, b in zip(span, index[key], strict=True):
                forward[a].add(b)
                reverse.setdefault(b, set()).add(a)
    return forward, reverse


def _face_pair(src, dst):
    # The family reported for an unembedded font may belong to a fallback.
    family = 'unknown'
    if src.embedded and dst.embedded and src.family and dst.family:
        family = 'same' if src.family == dst.family else 'different'
    return dict(reference=asdict(src), exported=asdict(dst), family_relation=family,
                characters=0, exact_name=0, same_design=0, substitute=0, unknown=0,
                equal_outlines=set(), different_outlines=set(), different_advances=set())


def _glyph_relation(src, dst, p, q):
    if not (src.name and dst.name and src.embedded and dst.embedded):
        return 'unknown'
    if src.name == dst.name:
        return 'exact_name'
    if (src.name, src.family) in _PROBE_FACES and (dst.name, dst.family) in _PROBE_FACES:
        if not p or not q:
            return 'unknown'
        if p == q:
            return 'same_design'
    return 'substitute'


def _font_faces(anchors, samples, index):
    """Count each reference position once, rejecting conflicting overlaps in either PDF."""
    forward, reverse = _word_pairs(anchors, samples, index)

    pairs = {}
    total = sum(len(a.raw) for a in forward)
    conflicts = 0
    for a, targets in forward.items():
        if not targets:
            continue
        if len(targets) != 1 or any(len(reverse[b]) != 1 for b in targets):
            conflicts += len(a.raw)
            continue
        b, = targets
        # Casefold can change length (e.g. ß -> ss). It is not a glyph map.
        if len(a.raw) != len(b.raw):
            continue
        for left, right, (src, p), (dst, q) in zip(a.raw, b.raw, a.glyphs, b.glyphs, strict=True):
            if left != right:
                continue
            key = src, dst
            if key not in pairs:
                pairs[key] = _face_pair(src, dst)
            row = pairs[key]
            row['characters'] += 1
            relation = _glyph_relation(src, dst, p, q)
            row[relation] += 1
            if src.name != dst.name and p and q:
                row['equal_outlines' if p[1] == q[1] else 'different_outlines'].add(left)
                if p[0] != q[0]:
                    row['different_advances'].add(left)

    rows = sorted(pairs.values(), key=lambda row: -row['characters'])
    for row in rows:
        for name in ('equal_outlines', 'different_outlines', 'different_advances'):
            row[name] = ''.join(sorted(row[name]))
    paired = sum(row['characters'] for row in rows)
    counts = {name: sum(row[name] for row in rows)
              for name in ('exact_name', 'same_design', 'substitute', 'unknown')}
    families = {kind: sum(row['characters'] for row in rows if row['family_relation'] == kind)
                for kind in ('same', 'different', 'unknown')}
    return dict(reference_characters=total, paired_characters=paired,
                unpaired_characters=total - paired, conflicting_characters=conflicts,
                coverage=_ratio(paired, total), family=families, **counts,
                exact_name_rate=_ratio(counts['exact_name'], paired),
                exact_or_design_rate=_ratio(counts['exact_name'] + counts['same_design'], paired),
                pairs=rows)


def compare(reference: Path, exported: Path) -> dict:
    """Compare already-rendered PDFs, returning only JSON data, never an acceptance flag.

    Pages are 1-based. Size deltas include both paper and visible bounds.
    Text counts compare case-sensitive NFKC character bags by ordinal page
    and globally. Distances follow the first word of each unique casefolded
    phrase. Internal non-space separators must agree. An isolated same-baseline
    gap over two em breaks a phrase. missing_reasons counts these losses
    separately from absent word sequences. Word distances and font errors
    average all words within a phrase.
    Same-page requires the whole phrase to stay put. Edges are the first/last
    eligible reference phrases in extraction order, even when lost. Null means
    no evidence or an empty denominator, not zero error.

    font_faces uses deduplicated, case-sensitive NFKC word characters from
    unique pairs. full_name is the PDFium base name. exact_name compares
    embedded names minus PDF subset tags. family compares embedded family
    strings independently of style. Unembedded fonts remain unknown.
    same_design counts only differently named, individually verified glyphs
    (identical outline and advance), never an entire font by association.
    substitute covers other different embedded names. Both rates divide
    by paired_characters, including unknown faces.
    """
    ref, anchors = _reference(reference.read_bytes())
    out = _read(exported)
    index = _index(out)
    pages, samples, edges, deltas, mismatches = [], [], [], [], []
    ref_chars, out_chars = Counter(), Counter()
    for number, (a, b) in enumerate(zip_longest(ref, out), 1):
        if a and b:
            delta = max(abs(x - y) for x, y in zip(a.size + a.paper, b.size + b.paper))
            deltas.append(delta)
            if delta > _SIZE_TOLERANCE_PT:
                mismatches.append(number)
        ca, cb = a.chars if a else Counter(), b.chars if b else Counter()
        ref_chars.update(ca)
        out_chars.update(cb)
        page_samples = [_sample(key, span, index, ref, out) for key, span in
                        (anchors[number - 1] if a else [])]
        samples.extend(page_samples)
        edges.extend(page_samples[:1])
        if len(page_samples) > 1:
            edges.append(page_samples[-1])
        pages.append({
            'page': number, 'reference_size_pt': list(a.size) if a else None,
            'exported_size_pt': list(b.size) if b else None,
            'reference_paper_pt': list(a.paper) if a else None,
            'exported_paper_pt': list(b.paper) if b else None,
            'text': _coverage(ca, cb), 'anchors': _stats(page_samples),
            'first': page_samples[0] if page_samples else None,
            'last': page_samples[-1] if page_samples else None,
            'samples': page_samples,
        })
    return {
        'reference_pages': len(ref), 'exported_pages': len(out), 'page_delta': len(out) - len(ref),
        'size_tolerance_pt': _SIZE_TOLERANCE_PT, 'size_mismatch_pages': mismatches,
        'max_size_delta_pt': max(deltas, default=None),
        'text': _coverage(ref_chars, out_chars), 'anchors': _stats(samples),
        'font_faces': _font_faces((item for page in anchors for item in page), samples, index),
        'edges': _stats(edges), 'pages': pages,
    }
