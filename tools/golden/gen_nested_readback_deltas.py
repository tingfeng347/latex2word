"""Rebuild the two reviewed inline-table expectations from hand-written trees.

No reader or writer is invoked. Pass the parent's reverse_all.json and a new
output directory. All existing checks outside these four digests are retained.
"""
import argparse
import hashlib
import json
from pathlib import Path

from gen_fork_deltas import save


PARENT = '2217c87c959f1c13206841eea517a51fc4db16558b86e175a3ade6406ba96316'


def paragraph(text, align=None):
    return {'@type': 'Paragraph', 'align': align,
            'inlines': [{'@type': 'Text', 'value': text}] if text else []}


def table(*rows):
    def cell(blocks):
        return {'@type': 'TableCell', 'align': 'left', 'blocks': blocks, 'border_bottom': False,
                'colspan': 1, 'rowspan': 1, 'shade': None}

    return {'@type': 'Table', 'booktabs': False, 'caption': None, 'caption_numbered': True,
            'colspec': ['left'] * len(rows[0]), 'colwidths': [], 'label': None, 'layout': False,
            'rows': [{'@type': 'TableRow', 'cells': [cell(blocks) for blocks in row],
                      'is_header': False, 'rule_above': False, 'rule_below': False} for row in rows],
            'spanning': False}


def document(block):
    return {'@type': 'Document', 'blocks': [block], 'book': False, 'label_aliases': {}, 'labels': {},
            'meta': {'@type': 'DocumentMeta', 'abstract': None, 'affiliations': [], 'authors': [],
                     'cjk_main_font': None, 'cjk_mono_font': None, 'cjk_sans_font': None, 'columns': 1,
                     'date': None, 'front_notes': [], 'keywords': None, 'language': None,
                     'main_font': None, 'running_head': None, 'subtitle': None, 'title': None}}


def reviewed():
    single = table([[paragraph('Zeta'), paragraph('')]])
    yield '228fe155a133d923', table([[single], [paragraph('B', 'center')]]), r'''\begin{tabular}{l}
Zeta

 \\
\end{tabular} & \multicolumn{1}{c}{B} \\'''
    square = table(*[[[paragraph(c, 'center')] for c in row] for row in ('ab', 'cd')])
    yield '4acf7d957fa31b5c', table([[paragraph('outer')], [square]]), r'''outer & \begin{tabular}{ll}
\multicolumn{1}{c}{a} & \multicolumn{1}{c}{b} \\
\multicolumn{1}{c}{c} & \multicolumn{1}{c}{d} \\
\end{tabular} \\'''


def digest(text):
    return hashlib.sha256(text.encode('utf-8')).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('parent', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    data = args.parent.read_bytes()
    if hashlib.sha256(data).hexdigest() != PARENT:
        raise ValueError('Expected the fork snapshot preceding nested-cell readback')
    edits = json.loads(data)
    for key, block, row in reviewed():
        tex = '\n'.join([r'\documentclass{article}', r'\usepackage[utf8]{inputenc}', r'\begin{document}',
                         r'\begin{tabular}{ll}', row, r'\end{tabular}', r'\end{document}'])
        checks = {path[0]: value for path, value in edits.get(key, [])}
        checks.update(read=digest(json.dumps(document(block), sort_keys=True)), foreign=digest(tex))
        edits[key] = [[[k], v] for k, v in sorted(checks.items())]
    args.out.mkdir(exist_ok=False)
    save(args.out, 'reverse_all', sorted(edits.items()))


if __name__ == '__main__':
    main()
