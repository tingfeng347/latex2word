"""Create reviewable fork expectations from independent, normalized replay captures.

Writes candidates to a new directory only. See crates/tex2word-goldens/README.md.
The parent for this migration is 3a53cf9. Only the two documented table repairs
and the two fixed-column re-exports can differ from that parent.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2] / 'crates/tex2word-goldens/goldens'
MERGES = {'288f646280205b09', '9c54d4133dbf0679'}
COLUMNS = {'2573f469abc38941', '536908783c71be6a'}
NOR = '<m:rPr><m:nor/></m:rPr>'
RELATION = re.compile(r'<m:t xml:space="preserve">(?:=|∈|≤|&gt;|→|←|≥|≠|&lt;|≅|≡|↔|∼|⟺|⊆)</m:t></m:r>')


def load(path):
    return json.loads(path.read_text(encoding='utf-8'))


def compact(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False)


def edits(old, new, path=()):
    """Typed paths. A pair sets one value, a singleton removes one object key."""
    if type(old) is type(new) and old == new:
        return
    if isinstance(old, dict) and isinstance(new, dict):
        for key in sorted(old.keys() | new.keys()):
            branch = (*path, key)
            if key not in new:
                yield [branch]
            elif key not in old:
                yield [branch, new[key]]
            else:
                yield from edits(old[key], new[key], branch)
    elif isinstance(old, list) and isinstance(new, list):
        if len(old) == len(new):
            for index, (left, right) in enumerate(zip(old, new, strict=True)):
                yield from edits(left, right, (*path, index))
        else:
            start, end = 0, 0
            while start < min(len(old), len(new)) and old[start] == new[start]:
                start += 1
            while end < min(len(old), len(new)) - start and old[-1-end] == new[-1-end]:
                end += 1
            yield [path, start, len(old) - end, new[start:len(new)-end]]
    else:
        yield [path, new]


def relation_ordinals(old, new):
    """Record only the exact normal-text properties removed on infix relations."""
    if old.replace(NOR, '') != new.replace(NOR, ''):
        return None
    pieces = old.split(NOR)
    result, indices = pieces[0], []
    for n, piece in enumerate(pieces[1:]):
        if RELATION.match(piece) and new.startswith(result + piece):
            indices.append(n)
        else:
            result += NOR
        result += piece
    return indices if indices and result == new else None


def function_edits(directory):
    rows = (ROOT / 'fn.jsonl').read_text().splitlines()
    for f in sorted((directory / 'functions').glob('*/out'), key=lambda x: int(x.parent.name)):
        n = f.parent.name
        row = json.loads(rows[int(n)-1])
        got = load(f)
        if row['f'].startswith('omml_'):
            old, new = json.loads(row['out']), json.loads(got)
            if set(old) != {'ok'} or set(new) != {'ok'} or len(old['ok']) != len(new['ok']):
                raise ValueError(f'Unexpected formula status at {n}')
            indices = relation_ordinals(''.join(old['ok']), ''.join(new['ok']))
            if indices:
                yield n, indices
                continue
            if not any(token in row['in'] for token in (r'\lim', r'\binom', r'\mathop')):
                raise ValueError(f'Unclassified OMML change {n}')
            yield n, new
        elif row['f'] == 'expand_macros' and got == row['in']:
            yield n, 'verbatim'
        else:
            raise ValueError(f'Unclassified function change {n}')


def save(out, name, items):
    rows = [f'  {compact(key)}: {compact(value)}' for key, value in items if value]
    print(name, len(rows))
    (out / (name + '.json')).write_text('{\n' + ',\n'.join(rows) + '\n}\n', encoding='utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('parent', type=Path)
    parser.add_argument('candidate', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    parent, candidate = args.parent, args.candidate
    save(args.out, 'functions', function_edits(parent))
    originals = {p.parent.name: load(p) for p in ROOT.glob('cases/*/out.json')}
    for stage, count in [('parse', 671), ('convert', 496), ('reverse', 82), ('reverse_all', 496)]:
        source = originals.copy()
        if stage in ('parse', 'reverse_all'):
            filename = 'parse.jsonl' if stage == 'parse' else 'reverse.jsonl'
            for line in (ROOT / filename).read_text().splitlines():
                row = json.loads(line)
                source[row.pop('case')] = row
        ids = set(p.name for p in (parent / stage).iterdir())
        permitted = MERGES if stage == 'convert' else MERGES | COLUMNS if stage == 'reverse_all' else set()
        if permitted:
            ids.update(MERGES)
        if len(ids) != count:
            raise ValueError(f'Incomplete capture for {stage}: {len(ids)}')
        patches = {}
        for key in sorted(ids):
            before = parent / stage / key
            after = candidate / stage / key
            if after.exists() and key not in permitted:
                if {p.name: p.read_bytes() for p in after.iterdir()} != {p.name: p.read_bytes() for p in before.iterdir()}:
                    raise ValueError(f'Unreviewed parent difference {stage}/{key}')
            root = after if key in permitted else before
            new = {p.name: load(p) for p in root.iterdir()}
            old = source[key]
            if stage == 'reverse_all':
                new = new['checks']
                if old.keys() != new.keys():
                    raise ValueError(f'Missing or extra reverse stages {key}')
                for name, value in new.items():
                    if not isinstance(value, str) and (name not in ('edit_delete', 'edit_insert') or 'error' not in value):
                        raise ValueError(f'Unexpected reverse error {key} {name}')
            elif stage == 'reverse':
                old = {'read_docx': old['value']['@ir']} if 'read_docx' in new else {'to_latex': old['value']}
            elif stage == 'convert' and new['docx']['order'] != old['docx']['order']:
                raise ValueError(f'ZIP order changed for {key}')
            patches[key] = list(edits(old, new))
        save(args.out, stage, patches.items())
    paths = [ROOT / f for f in ('fn.jsonl', 'parse.jsonl', 'reverse.jsonl')]
    paths += sorted(ROOT.glob('cases/*/*.json'))
    fingerprint = hashlib.sha256()
    for path in paths:
        fingerprint.update(path.relative_to(ROOT).as_posix().encode() + b'\0')
        fingerprint.update(hashlib.sha256(path.read_bytes()).hexdigest().encode())
    (args.out / 'capture.sha256').write_text(fingerprint.hexdigest() + '\n')


if __name__ == '__main__':
    main()
