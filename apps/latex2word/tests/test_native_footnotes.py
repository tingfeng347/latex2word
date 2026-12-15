"""Only measured, uniquely numbered notes may receive paragraph formatting."""
from copy import deepcopy
from types import SimpleNamespace
import unittest

from lxml import etree

from pipeline.native_footnotes import W, apply


def xml(name, children):
    return etree.fromstring(f'<w:{name} xmlns:w="{W[1:-1]}">{children}</w:{name}>')


class FootnotesTests(unittest.TestCase):
    def setUp(self):
        self.doc = xml('document', ''.join(f'<w:footnoteReference w:id="{i}"/>' for i in range(1, 4)) +
                       '<w:sectPr><w:pgSz w:w="12240"/><w:pgMar w:left="2160" w:right="2160"/></w:sectPr>')
        self.styles = xml('styles', '<w:style w:styleId="FootnoteText"><w:basedOn w:val="Normal"/>'
                          '<w:pPr><w:spacing w:after="0" w:line="200" w:lineRule="atLeast"/></w:pPr>'
                          '<w:rPr><w:sz w:val="18"/></w:rPr></w:style>')
        self.notes = xml('footnotes', '<w:footnote w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>')
        self.page = SimpleNamespace(width=612, height=792, chars=[])
        for i in range(1, 4):
            url = f'https://example.test/{i}'
            self.notes.append(xml('footnote', '<w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr>'
                                  '<w:r><w:footnoteRef/></w:r><w:r><w:t> </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                                  f'<w:r><w:instrText>HYPERLINK "{url}"</w:instrText></w:r>'
                                  '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                                  f'<w:r><w:t>{url}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>'))
            self.notes[-1].set(W + 'id', str(i))
            for j, char in enumerate(str(i) + url):
                self.page.chars.append(dict(text=char, x0=121 + j * 4, x1=125 + j * 4, size=9,
                                            matrix=(1, 0, 0, 1, 0, 105 - 9.6 * i)))

    def run_pass(self):
        return apply(self.notes, self.doc, self.styles, [self.page])

    def test_notes_remain_real_fields_and_can_be_reapplied(self):
        original = etree.tostring(self.notes)
        result = self.run_pass()
        self.assertEqual((result['line_twips'], result['first_line_twips'], result['notes']), (192, 260, 3))
        calibrated = etree.tostring(self.notes)
        self.assertEqual(self.run_pass()['status'], 'skipped')
        self.assertEqual(etree.tostring(self.notes), calibrated)
        for i in range(1, 4):
            pp = self.notes[i][0][0]
            self.assertEqual(pp[1].get(W + 'lineRule'), 'exact')
            del pp[1:]
        self.assertEqual(etree.tostring(self.notes), original)

    def test_missing_duplicate_or_unreliable_rows_do_not_change_package(self):
        for change in ('duplicate', 'missing', 'shifted', 'oversize', 'short_pitch', 'number', 'rotation'):
            with self.subTest(change=change):
                page = deepcopy(self.page)
                if change == 'shifted':
                    page.chars[0]['x0'] -= 4
                elif change == 'oversize':
                    page.chars[1]['size'] = 12
                elif change == 'short_pitch':
                    for c in page.chars:
                        c['matrix'] = (*c['matrix'][:-1], c['matrix'][-1] * .8)
                elif change == 'number':
                    page.chars[0]['text'] = '8'
                elif change == 'missing':
                    page.chars.pop()
                elif change == 'rotation':
                    page.rotation = 90
                original = etree.tostring(self.notes)
                result = apply(self.notes, self.doc, self.styles, [page] * (2 if change == 'duplicate' else 1))
                self.assertEqual(result['status'], 'skipped')
                self.assertEqual(etree.tostring(self.notes), original)

    def test_custom_properties_and_unsupported_content_are_preserved(self):
        for parent, tag in [(self.notes[1][0][0], 'ind'), (self.notes[1][0][1], 'br'),
                            (self.notes[2][0], 'hyperlink'), (self.notes[3], 'p'),
                            (self.styles[0][1], 'ind'), (self.notes[1][0][1], 'drawing')]:
            node = etree.SubElement(parent, W + tag)
            original = etree.tostring(self.notes)
            self.assertEqual(self.run_pass()['status'], 'skipped')
            self.assertEqual(etree.tostring(self.notes), original)
            parent.remove(node)
        etree.SubElement(self.doc[-1], W + 'cols', {W + 'num': '2'})
        self.assertEqual(self.run_pass()['status'], 'skipped')
