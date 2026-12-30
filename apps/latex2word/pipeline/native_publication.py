"""Read-only evidence for an ACM citation omitted from an editable document.

Supply the native document root and an open same-build pdfplumber PDF. This is
not a layout pass. It never inserts text or fields, nor reconstructs a citation
from metadata. Only the printed glyphs supply the returned text.
"""
import re
import unicodedata

from lxml import etree
import pdfplumber

from . import native_front as front
from .native_front import W

_DC = '{http://purl.org/dc/elements/1.1/}'
_PRISM = '{http://prismstandard.org/namespaces/basic/3.0/}'
_RDF = '{http://www.w3.org/1999/02/22-rdf-syntax-ns#}'


class _Mismatch(ValueError):
    pass


def _require(condition, reason):
    if not condition:
        raise _Mismatch(reason)


def _one(items, reason):
    _require(len(items) == 1, reason)
    return items[0]


def _clean(text):
    return ' '.join(unicodedata.normalize('NFC', text).replace('’', "'").split())


def _metadata(pdf):
    _require(re.search(r'\bacmart\b', pdf.metadata.get('Creator', '')), 'not an acmart build')
    data = pdf.doc.catalog['Metadata'].resolve().get_data()
    root = etree.fromstring(data, etree.XMLParser(resolve_entities=False, no_network=True))

    def values(path):
        return [_clean(n.text) for n in root.findall('.//' + path) if n.text and n.text.strip()]

    title = _one(values(_DC + 'title//' + _RDF + 'li'), 'ambiguous title')
    authors = values(_DC + 'creator/' + _RDF + 'Seq/' + _RDF + 'li')
    terms = values(_DC + 'subject//' + _RDF + 'li')
    venue = _one(values(_PRISM + 'publicationName'), 'ambiguous venue')
    doi = _one(values(_PRISM + 'doi'), 'ambiguous DOI')
    _require(values(_DC + 'identifier') == ['info:doi/' + doi] and re.fullmatch(r'[\w.()/;:+-]+', doi),
             'conflicting DOI metadata')
    _require(values(_PRISM + 'pageCount') == [str(len(pdf.pages))], 'conflicting page count')
    _require(title == _clean(pdf.metadata.get('Title', '')) and authors and terms, 'incomplete metadata')
    return title, authors, terms, venue, doi


def _text(p):
    return ''.join(n.text or '' for n in p.iter(W + 't'))


def _authors(grid):
    names = []
    for row in grid:
        for p, lines in row:
            _require(lines[0].size > lines[-1].size + .5, 'ambiguous byline')
            for runs, line in zip(front._rows(p), lines):
                if abs(line.size - lines[0].size) > .25:
                    break
                names.append(_clean(''.join(front._text(r) for r in runs
                                            if front._val(r, 'rPr/vertAlign') != 'superscript')))
    return names


def _anchors(document, page, title, authors, terms):
    body = document.find(W + 'body')
    matched = front._measure(document, None, page)
    _require(isinstance(matched, dict) and matched['grid'] and matched['summary'], 'unmatched front matter')
    _require(_clean(_text(body[0])) == title, 'title mismatch')
    _require(_authors(matched['grid']) == authors, 'author order mismatch')
    summary = matched['summary']
    block = summary[-1][0].getparent().getparent()
    _require(front._tag(block) == 'tex2word:abstract-section:1:abstract'
             and summary[-1][0].getnext() is None, 'incomplete abstract')
    geo = front.opening_columns(block, page)
    _require(geo, 'unrecognized opening columns')
    left, right = geo.starts
    lines = front._lines(page)
    chapter = next((p for p in block.itersiblings() if front._style(p) == 'Heading1'), None)
    _require(chapter is not None and re.fullmatch('[1-9][0-9]*', front._val(chapter, 'pPr/numPr/numId')),
             'missing numbered heading')
    nodes = body[body.index(block) + 1:body.index(chapter)]
    _require(all(p.tag == W + 'p' and len(front._rows(p)) == 1 for p in nodes)
             and not any('acmreferenceformat' in front._key(_text(n)) for n in nodes), 'unexpected or existing block')
    ccs = None
    if nodes and front._style(nodes[0]) == 'UnnumberedHeading1':
        _require(len(nodes) >= 3 and _clean(_text(nodes[0])) == 'CCS Concepts'
                 and front._style(nodes[1]) == 'Normal', 'unrecognized material before keywords')
        ccs = _one(front._matches(nodes[0], lines), 'ambiguous CCS heading')[0], nodes[1]
        nodes = nodes[2:]
    _require(nodes and front._style(nodes[0]) == 'Normal' and _clean(_text(nodes[0])) == 'Keywords: ' + ', '.join(terms),
             'keyword mismatch')
    words = _one(front._matches(nodes[0], lines), 'ambiguous keywords')
    _require(len(words) >= 2 and words[0].key == 'keywords' and all(abs(n.left - right) <= 2 for n in words),
             'unexpected keyword layout')
    if ccs:
        # CCS prose can continue at the top right. Ignore the smaller author note at the left foot.
        start, concepts = ccs
        _require(abs(start.left - left) <= 2 and start.y > summary[-1][1][-1].y, 'unexpected CCS position')
        fragments = [n.key for n in lines if n.y > start.y and abs(n.left - left) <= 2
                     and abs(n.size - words[-1].size) < .3]
        fragments += [n.key for n in lines if summary[0][1][0].y <= n.y < words[0].y and abs(n.left - right) <= 2]
        _require(fragments and ''.join(fragments) == front._key(_text(concepts)), 'unmatched CCS material')
    for note in nodes[1:]:
        hit = _one(front._matches(note, lines), 'unmatched author note')
        _require(front._style(note) == 'Normal' and front._val(note, 'r/rPr/vertAlign') == 'superscript'
                 and all(abs(n.left - left) < 6 and n.size < words[-1].size for n in hit), 'not a left author note')
    lead = chapter.getnext()
    _require(lead is not None and front._style(lead) == 'Normal', 'missing opening paragraph')
    prose = _one(front._matches(lead, lines), 'unmatched opening paragraph')
    key = front._key(_text(chapter))
    heading = _one([n for n in lines if key and n.key.endswith(key) and n.key[:-len(key)].isdecimal()],
                   'ambiguous first heading')
    label = _one([n for n in lines if n.key == 'acmreferenceformat'], 'ambiguous citation label')
    _require(summary[0][1][0].y <= words[0].y < words[-1].y < label.y < heading.y
             and abs(heading.left - right) <= 2 and all(abs(n.left - right) <= 2 for n in prose)
             and len(prose) >= 2 and abs(heading.size - words[0].size) < .3
             and heading.size <= prose[0].y - heading.y <= 2 * heading.size, 'unexpected reading order')
    rows = [n for n in lines if words[-1].y < n.y < heading.y and n.right > right - 2]
    _require(3 <= len(rows) <= 12 and rows[0] == label and 6 <= label.size < words[-1].size < heading.size
             and all(abs(n.left - right) <= 2 and n.right <= right + geo.column + 2
                     and abs(n.size - label.size) < .2 for n in rows), 'unexpected citation geometry')
    pitch = front._pitch(rows)
    _require(label.size < pitch < 1.6 * label.size and all(abs(b.y - a.y - pitch) < .4
             for a, b in zip(rows, rows[1:])) and pitch <= label.y - words[-1].y <= 3 * pitch
             and pitch <= heading.y - rows[-1].y <= 4 * pitch, 'nonadjacent citation')
    return rows, words[-1], pitch


def _glyphs(page, row):
    return [c for c in page.chars if row.left <= c['x0'] < row.right
            and abs(page.height - c['matrix'][5] - row.y) <= 2]


def _read_line(page, row):
    """Keep printed punctuation. Reject ambiguous gaps, overlaps and mixed font families."""
    text, styles, end = '', [], row.left
    for c in _glyphs(page, row):
        glyph = c['text']
        family = c['fontname'].split('+')[-1]
        _require(c['upright'] and family in ('LinLibertineT', 'LinLibertineTI', 'LinLibertineTB')
                 and abs(c['size'] - row.size) < .2 and glyph.isprintable() and '\ufffd' not in glyph
                 and (len(glyph) == 1 or glyph in ('fi', 'fl', 'ff', 'ffi', 'ffl')), 'unreliable glyph')
        gap = (c['x0'] - end) / row.size
        _require(-.12 <= gap <= .07 or .15 <= gap <= .55, 'ambiguous word boundary')
        if gap >= .15:
            text += ' '
            styles.append(styles[-1])
        text += glyph
        styles.extend([family] * len(glyph))
        end = c['x1']
    _require(front._key(text) == row.key and not text.endswith(('-', '‐')), 'unresolved line ending')
    return text, styles


def _citation(page, rows, title, authors, venue, doi, count):
    label, weight = _read_line(page, rows[0])
    _require(label == 'ACM Reference Format:' and set(weight) == {'LinLibertineTB'}, 'unexpected citation label')
    parts = [_read_line(page, r) for r in rows[1:]]
    text = ' '.join(t for t, _ in parts)
    styles = [s for _, flags in parts for s in flags + [None]][:-1]
    url = 'https://doi.org/' + doi
    link = _one([a for a in page.hyperlinks if a['top'] <= rows[-1].y <= a['bottom'] and a['x1'] > rows[-1].left],
                'missing or ambiguous DOI link')
    linked = ''.join(c['text'] for c in _glyphs(page, rows[-1]) if link['x0'] <= c['x0'] < link['x1'])
    _require(link['uri'] == linked == url and abs(link['x1'] - rows[-1].right) <= 2 and parts[-1][0].endswith(url),
             'unconfirmed DOI')
    names = authors[-1]
    if len(authors) > 1:
        names = ', '.join(authors[:-1]) + (', and ' if len(authors) > 2 else ' and ') + names
    # Check the complete printed sequence, including the italic publication title.
    pattern = (re.escape(names) + r'\. [0-9]{4}\. ' + re.escape(title) + r'\. In (' + re.escape(venue)
               + r'\.) ACM, [\w -]+(?:, [\w -]+){1,3}, ([0-9]+) pages?\. ' + re.escape(url))
    match = re.fullmatch(pattern, text.replace('’', "'"))
    _require(match and match[2] == str(count), 'inconsistent citation text or page count')
    a, b = match.span(1)
    _require(all(s == ('LinLibertineTI' if a <= i < b else 'LinLibertineT')
                 for i, s in enumerate(styles) if not text[i].isspace()), 'unexpected emphasis')
    return label, text, match.span(1), match.span(2)


def measure(document, pdf):
    """Return measured text, emphasis and page-count span, or a rejection reason."""
    try:
        page = pdf.pages[0]
        title, authors, terms, venue, doi = _metadata(pdf)
        rows, previous, pitch = _anchors(document, page, title, authors, terms)
        label, text, italic, pages = _citation(page, rows, title, authors, venue, doi, len(pdf.pages))
    except _Mismatch as exc:
        return dict(status='skipped', reason=str(exc))
    except (KeyError, IndexError, AttributeError, TypeError, ValueError, etree.XMLSyntaxError,
            pdfplumber.utils.exceptions.PdfminerException) as exc:
        return dict(status='skipped', reason='unavailable evidence: ' + type(exc).__name__)
    return dict(status='measured', label=label, text=text, italic_span=italic, page_count_span=pages,
                authors=len(authors), keywords=len(terms), printed_doi=doi, page_count=len(pdf.pages),
                baselines_pt=[round(n.y, 3) for n in rows], left_pt=round(rows[0].left, 3),
                size_pt=round(rows[0].size, 3), pitch_pt=round(pitch, 3),
                before_pt=round(front._gap(previous, rows[0], pitch), 3))
