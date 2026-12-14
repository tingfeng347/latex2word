"""Rebuild the native figure fork deltas solely from the 5f2007b replay.

See crates/tex2word-goldens/README.md for the parent export. This migration
writes two candidate files to a fresh directory and never runs the new writer.
"""
import argparse
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import subprocess
from zipfile import ZipFile

from gen_fork_deltas import ROOT, load, save

PARENT = '5f2007b1522ee1dd3e6cf88b72582614af1e432a'
DOCUMENT = 'word/document.xml'
PART = ['docx', 'parts', DOCUMENT]

# Byte offsets in the parent's booktabs-normalized document.xml. Each pair
# specifies the required preceding bytes and the entire insertion at that site.
GRAPHIC = (b'<w:pPr><w:pStyle w:val="Normal"/>', b'<w:keepNext/>')
CAPTION = (b'<w:pPr><w:pStyle w:val="Caption"/>', b'<w:keepLines/>')
PANEL = (CAPTION[0], b'<w:keepNext/><w:keepLines/>')
ROW = (b'<w:tr>', b'<w:trPr><w:cantSplit/></w:trPr>')
INSERTIONS = {
    '14297e2dc6183e9b': {764: GRAPHIC, 917: CAPTION},
    '2419835e3a4ee1cd': {1444: CAPTION},
    '2b452f00bdcd3ace': {764: GRAPHIC, 917: CAPTION},
    '31f1572f388f1f55': {4382: CAPTION, 9542: CAPTION},
    '3344b93ac88e3dad': {764: GRAPHIC, 1560: CAPTION},
    '3b5fbb35cbbe6b79': {2234: CAPTION},
    '3b8daf7fa5fe9f63': {764: GRAPHIC, 917: CAPTION},
    '5f6ce30ab6268853': {4091: CAPTION, 8401: CAPTION},
    '63f3ee3027db2c28': {858: ROW, 949: GRAPHIC, 1745: PANEL, 1973: GRAPHIC, 2769: PANEL, 2961: CAPTION},
    '689a15eb574f212c': {764: GRAPHIC, 1566: CAPTION},
    '6e2fede3948f0515': {11380: ROW, 11471: GRAPHIC, 11624: PANEL, 11851: GRAPHIC, 12004: PANEL, 12195: CAPTION},
    '713e72c23718026d': {858: ROW, 1108: PANEL, 1491: PANEL, 1678: CAPTION},
    '7b278a4cf9ff7ccc': {765: CAPTION},
    '7be9d6822816a407': {764: GRAPHIC, 1564: CAPTION, 2180: GRAPHIC, 2980: CAPTION},
    '7ca3a3fbc1324450': {858: ROW, 949: GRAPHIC, 1745: PANEL, 1973: GRAPHIC, 2769: PANEL, 2961: CAPTION},
    '8f479b2b962bd13f': {877: CAPTION},
    '93a6a743b13ed3a0': {764: GRAPHIC, 917: CAPTION},
    '958f8d063ec962a6': {764: GRAPHIC, 1560: CAPTION},
    'a0a095df29722110': {20149: GRAPHIC, 20313: CAPTION},
    'ae50eda8fdfd5bd9': {765: CAPTION},
    'af9408d45bee6acb': {765: CAPTION},
    'b12a7abbb9ccae38': {971: GRAPHIC, 1782: CAPTION, 2404: GRAPHIC, 3215: CAPTION},
    'b17f2c687bcb2444': {858: ROW, 1108: PANEL, 1494: PANEL, 1685: CAPTION},
    'ba0beacc1b0cd1b6': {765: CAPTION},
    'bed4112fa09cad5f': {1263: CAPTION},
    'c2b493b622bf061f': {764: GRAPHIC, 1562: CAPTION},
    'c4f0c1988220ecc8': {764: GRAPHIC, 917: CAPTION},
    'dad80dd33344b20f': {1412: CAPTION},
    'dc28c7055333d09e': {1630: GRAPHIC, 2426: CAPTION, 2971: GRAPHIC, 3767: CAPTION},
    'e60ac8ae6df933b3': {11380: ROW, 11471: GRAPHIC, 11624: PANEL, 11851: GRAPHIC, 12004: PANEL, 12195: CAPTION},
    'f1b2c971c6da8b02': {10115: CAPTION, 10925: CAPTION},
    'f5227a594da18dea': {764: GRAPHIC, 1552: CAPTION},
    'fda9abacf2cb85e0': {765: CAPTION},
}


def parent_edits(stage):
    path = f'crates/tex2word-goldens/tests/fork/{stage}.json'
    return json.loads(subprocess.check_output(['git', 'show', f'{PARENT}:{path}'], cwd=ROOT))


def repack(package, xml):
    result = BytesIO()
    with ZipFile(BytesIO(package)) as src, ZipFile(result, 'w') as dst:
        for member in src.infolist():
            dst.writestr(member, xml if member.filename == DOCUMENT else src.read(member))
    return result.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('packages', type=Path, help='comparable DOCX files from 5f2007b')
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    convert = parent_edits('convert')
    reverse = parent_edits('reverse_all')
    for key, sites in INSERTIONS.items():
        package = (args.packages / f'{key}.docx').read_bytes()
        if reverse[key][0] != [['docx'], sha256(package).hexdigest()]:
            raise ValueError(f'{key}: wrong parent DOCX or missing booktabs normalization')
        with ZipFile(BytesIO(package)) as archive:
            xml = archive.read(DOCUMENT)
        if repack(package, xml) != package:
            raise ValueError(f'{key}: ZIP compression differs from the pinned parent')

        # Seven cases already override this part. The others inherit its
        # digest from the capture. Keep a single sorted edit for each part.
        edits = convert[key]
        if edits[0][0] != PART:
            original = load(ROOT / 'cases' / key / 'out.json')
            edits.insert(0, [PART, original['docx']['parts'][DOCUMENT]])
        if edits[0][1] != sha256(xml).hexdigest() or any(e[0] == PART for e in edits[1:]):
            raise ValueError(f'{key}: unexpected parent document digest or duplicate path')
        for offset, (prefix, marker) in sorted(sites.items(), reverse=True):
            if not xml[:offset].endswith(prefix):
                raise ValueError(f'{key}: wrong figure property at byte {offset}')
            xml = xml[:offset] + marker + xml[offset:]
        edits[0][1] = sha256(xml).hexdigest()
        reverse[key][0][1] = sha256(repack(package, xml)).hexdigest()

    args.out.mkdir(parents=True, exist_ok=False)
    save(args.out, 'convert', convert.items())
    save(args.out, 'reverse_all', reverse.items())


if __name__ == '__main__':
    main()
