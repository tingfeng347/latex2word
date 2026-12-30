"""The citation experiment may report evidence but must never mutate either input."""
from copy import deepcopy
import json
from types import SimpleNamespace
import unittest

from lxml import etree

from pipeline import native_layout, native_publication
from .test_native_front import SECTION, W, document, grid, line, page, paragraph, sdt


class CitationTests(unittest.TestCase):
    def setUp(self):
        self.title = 'Ocean Birds'
        author_table = grid('Eva Lake\neva@example.org', 'Kim Vu\nkim@example.org')
        one_column = SECTION.replace('<w:cols w:num="2"/>', '')
        summary = sdt('abstract-section:1:abstract',
                      sdt('abstract-section-title:1', paragraph('ArticleAbstractHeading', 'Summary'))
                      + paragraph('Normal', 'Our survey measures tides.'))
        self.doc = document(paragraph('Title', self.title), author_table,
                            f'<w:p><w:pPr>{one_column}</w:pPr></w:p>', summary,
                            paragraph('UnnumberedHeading1', 'CCS Concepts'),
                            paragraph('Normal', 'Habitat and migration'),
                            paragraph('Normal', 'Keywords: Water, Sand'),
                            paragraph('Heading1', 'Stations', props='<w:numPr><w:numId w:val="7"/></w:numPr>'),
                            paragraph('Normal', 'We measured tidal range with a local survey.'))

        def flush(text, y, size, x=324):
            return line(text, y, size, x + len(text) * size / 4)

        self.page = page(line(self.title, 78, 16), line('Eva Lake', 100, 12, 195),
                         line('Kim Vu', 100, 12, 417), line('eva@example.org', 113, 10, 195),
                         line('kim@example.org', 113, 10, 417), flush('Summary', 250, 11, 72),
                         flush('Our survey measures tides.', 264, 9, 72), flush('CCS Concepts', 286, 11, 72),
                         flush('Habitat and', 300, 9, 72), flush('migration', 250, 9),
                         flush('Keywords', 273, 11), flush('Water, Sand', 287, 9),
                         flush('1 Stations', 375, 11), flush('We measured tidal range', 389, 9),
                         flush('with a local survey.', 400, 9))
        self.url = 'https://doi.org/10.1234/birds'
        self.body = ['Eva Lake and Kim Vu. 2021. Ocean Birds. In', 'Coastal Survey ’21.',
                     'ACM, Oslo, NO, 3 pages. ' + self.url]
        for i, text in enumerate(['ACM Reference Format:', *self.body]):
            x, y = 324, 305 + i * 10
            face = 'LinLibertineT' + ('B' if i == 0 else 'I' if i == 2 else '')
            for c in text:
                if c != ' ':
                    self.page.chars.append(dict(text=c, x0=x, x1=x+3.4, upright=True, size=8,
                                                fontname='ABCDE+' + face, matrix=(1, 0, 0, 1, x, 792-y)))
                x += 1.8 if c == ' ' else 3.4
        self.page.hyperlinks = [dict(uri=self.url, top=y-7, bottom=y+2, x0=x-len(self.url)*3.4-.5, x1=x+.5)]
        self.xmp = '''<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
            xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:p="http://prismstandard.org/namespaces/basic/3.0/">
            <dc:title><rdf:Alt><rdf:li>Ocean Birds</rdf:li></rdf:Alt></dc:title>
            <dc:creator><rdf:Seq><rdf:li>Eva Lake</rdf:li><rdf:li>Kim Vu</rdf:li></rdf:Seq></dc:creator>
            <dc:subject><rdf:Bag><rdf:li>Water</rdf:li><rdf:li>Sand</rdf:li></rdf:Bag></dc:subject>
            <p:publicationName>Coastal Survey '21</p:publicationName>
            <p:pageCount>3</p:pageCount><p:doi>10.1234/birds</p:doi>
            <dc:identifier>info:doi/10.1234/birds</dc:identifier></rdf:RDF>'''
        stream = SimpleNamespace(get_data=lambda: self.xmp.encode())
        doc = SimpleNamespace(catalog={'Metadata': SimpleNamespace(resolve=lambda: stream)})
        self.pdf = SimpleNamespace(pages=[self.page, None, None], doc=doc,
                                   metadata={'Title': self.title, 'Creator': 'LaTeX with acmart'})

    def check(self, status='skipped'):
        original = etree.tostring(self.doc)
        before = native_layout._invariants(self.doc)
        chars = deepcopy(self.page.chars)
        result = native_publication.measure(self.doc, self.pdf)
        native_layout._check(before, self.doc, 'front', {})
        self.assertEqual(original, etree.tostring(self.doc))
        self.assertEqual(chars, self.page.chars)
        self.assertEqual(result['status'], status, result)
        json.dumps(result, allow_nan=False)
        if status == 'skipped':
            self.assertNotIn('text', result)
        return result

    def test_visible_glyphs_and_editable_field_span(self):
        result = self.check('measured')
        self.assertEqual(result['text'], ' '.join(self.body))
        self.assertEqual(result['text'][slice(*result['italic_span'])], self.body[1])
        self.assertEqual(result['text'][slice(*result['page_count_span'])], '3')
        self.assertEqual(result['baselines_pt'], [305, 315, 325, 335])
        self.assertEqual(result, self.check('measured'))

    def test_conflicting_or_absent_metadata(self):
        original = self.xmp
        for a, b in [('Eva Lake</rdf:li><rdf:li>Kim Vu', 'Kim Vu</rdf:li><rdf:li>Eva Lake'),
                     ('Ocean Birds', 'Other Birds'), ('Coastal', 'Sea'), ('Water', 'Air'),
                     ('10.1234/birds', '10.1234/fish'), ('>3<', '>5<'), ('<rdf:RDF', '<')]:
            with self.subTest(a=a):
                self.xmp = original.replace(a, b)
                self.check()
        self.pdf.doc.catalog.clear()
        self.check()

    def test_wrong_doi_link_or_rectangle(self):
        link = self.page.hyperlinks[0]
        self.page.hyperlinks = [{**link, 'uri': self.url + '2'}]
        self.check()
        self.page.hyperlinks = [{**link, 'x0': link['x0'] + 9}]
        self.check()
        self.page.hyperlinks = [link, link]
        self.check()

    def test_different_native_edition_or_duplicate_block(self):
        body = self.doc[0]
        for p in (body[0], body[1], body[5], body[6], body[7], body[8]):
            with self.subTest(index=body.index(p)):
                t = next(p.iter(W + 't'))
                original = t.text
                t.text += 'X'
                self.check()
                t.text = original
        body[7].addprevious(etree.fromstring(f'<w:p xmlns:w="{W[1:-1]}"><w:r><w:t>ACM Reference Format:</w:t></w:r></w:p>'))
        self.check()

    def test_ambiguous_gap_wrong_emphasis_bad_count_and_wrong_column(self):
        original = self.page.chars
        for y, change in [(315, 'gap'), (305, 'bold'), (325, 'italics'), (335, 'count'),
                          (335, 'doi'), (375, 'column'), (305, 'duplicate')]:
            with self.subTest(change=change):
                self.page.chars = deepcopy(original)
                row = [c for c in self.page.chars if 792-c['matrix'][5] == y]
                if change == 'gap':
                    row[1]['x0'] += .9
                elif change == 'count':
                    next(c for c in row if c['text'] == '3')['text'] = '9'
                elif change == 'doi':
                    row[-1]['text'] = 'X'
                elif change == 'column':
                    for c in row:
                        c['x0'] -= 252
                        c['x1'] -= 252
                elif change == 'duplicate':
                    self.page.chars += [dict(c, x0=c['x0']-252, x1=c['x1']-252) for c in row]
                else:
                    row[0]['fontname'] = 'LinLibertineT'
                self.check()
