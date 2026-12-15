# Golden baseline provenance

This crate replays cases originally captured from the Python tex2word 1.1.0
reference by `tools/golden/capture_plugin.py`. The capture layout is documented
in `src/lib.rs`: inputs and expected outputs are stored under
`goldens/cases/<id>/`, and binary payloads under `goldens/blobs/<sha256>`.

The current expected values are a maintained regression baseline, not an
untouched Python capture. Earlier reviewed Rust snapshot updates are described
under “Regression snapshots” in [`docs/CHANGELOG.md`](../../docs/CHANGELOG.md). Some updates replaced
expected hashes without storing their corresponding payload blobs. For example,
the expected hash
`fa16fadebf1295773649d188935617e26675a8967c8cff84811ecdb96b796f8d` has no
matching file under `goldens/blobs/`. Its SHA-256 can still be checked strictly,
but the absent payload cannot be inspected or presented as a stored Python
output. `T2W_GOLDEN_DUMP` reports this limitation instead of inventing a blob.

## Reviewed booktabs repair

The frontend repair that attaches `\toprule`, `\midrule`, and `\bottomrule`
to their intended rows changes 14 of the 496 recorded conversion cases. The
reviewed conversion differences are enumerated in
`tests/booktabs_deviations.json`: 48 exact IR flag paths and 16 exact DOCX
table positions. The other 482 conversions use the direct comparison. The
same list also records 13 parse-only cases with 38 exact IR flag paths. No
existing captured fixture is changed by this compatibility layer.

`tests/support/booktabs.rs` reverses only those listed differences before the
existing strict comparisons:

- Every listed IR path must belong to a `booktabs=true` Table and must change
  from expected `false` to actual `true`. Missing paths, reverted repairs, and
  other values fail. All remaining IR fields and reports compare normally.
- Only the approved cell-border fragments and the table-level grid borders
  are reversed in `word/document.xml`. XML is edited as exact raw spans, so
  unrelated bytes, including explicit empty text tags, remain visible to the
  SHA-256 comparison.
- Only the same approved IR paths are reversed in the embedded manifest. The
  incoming bytes must already use the original serialization settings; the
  normalized result must match the existing expected SHA-256. Every other
  package part and ZIP member order remain strict.
- Parse tests use the same exact IR path list. Reverse tests compare the
  digest of a package reconstructed from the normalized parts, while all
  reader, LaTeX, reconciliation, and deterministic-edit checks still run on
  the actual repaired DOCX and retain their original expectations.

The helper's negative tests verify that unrelated rule flags, cell text, XML
text, and unexpected border sizes cannot be hidden by the compatibility
layer. A passing suite therefore means agreement with this maintained
baseline after the listed repair is reversed; it does not establish pure
byte-for-byte agreement with every original Python artifact.

## Native figure pagination in the fork

`tests/fork` stores sparse edits to the frozen expectations. For the figure
change between `5f2007b` and `3e988c9`, only two digests per affected case
change. `convert.json` pins `docx.parts["word/document.xml"]` and
`reverse_all.json` pins the entire `docx`. The existing booktabs handling
still applies, including to four of these cases. The tests compare the
pagination bytes directly and retain all other checks.

Of the 496 raw DOCX pairs, 463 were identical. In the remaining 33, all
278 other members and the member order matched. Inserting the following
properties into the old XML and repacking reproduced each new DOCX byte
for byte.

| Reviewed site | Count | Inserted properties |
| --- | ---: | --- |
| Graphic or image fallback before a caption | 25 | `w:keepNext` |
| Figure caption | 39 | `w:keepLines` |
| Panel caption with a following group caption | 12 | `w:keepNext`, `w:keepLines` |
| Subfigure row | 6 | `w:trPr` containing `w:cantSplit` |

The [migration script](../../tools/golden/gen_figure_deltas.py) lists the
exact insertion offsets in the old XML after booktabs normalization. It
checks both parent digests and requires byte-identical ZIP recompression
before applying the edits. It takes no candidate output as input.

To reproduce this migration from the repository root, export the comparable
packages from an archived copy of the parent test. The extra write below
runs only in that copy. The parent commit must be available locally.

```sh
mkdir -p target
audit=$(mktemp -d "$PWD/target/figure-replay.XXXXXX")
git archive 5f2007b Cargo.toml Cargo.lock crates | tar -xf - -C "$audit"
export FIGURE_DOCX_DIR="$audit/packages"
mkdir "$FIGURE_DOCX_DIR"
tests="$audit/crates/tex2word-goldens/tests"
sed '/if let Some(docx) = comparable_docx {/a\
            std::fs::write(std::path::Path::new(\&std::env::var_os("FIGURE_DOCX_DIR").unwrap()).join(format!("{}.docx", case.id)), \&docx).unwrap();
' "$tests/reverse_all.rs" > "$tests/figure_packages.rs"
cargo test --manifest-path "$audit/Cargo.toml" --locked -p tex2word-goldens --test figure_packages
python3 tools/golden/gen_figure_deltas.py "$FIGURE_DOCX_DIR" "$audit/generated"
for stage in convert reverse_all; do
    cmp "$audit/generated/$stage.json" "crates/tex2word-goldens/tests/fork/$stage.json"
done
```

## Inline nested cells on DOCX readback

The reader now keeps the inner table in the first cell of `228fe155a133d923`
(`Zeta` beside `B`) and the second cell of `4acf7d957fa31b5c` (`outer` beside
a two-by-two table containing `a` through `d`). The list item in the former
still reads as paragraph text. Only the `read` and `foreign` digests change.
All package, reconciliation and edit expectations remain pinned. The migration
uses explicit expected trees and LaTeX, with no calls to the implementation.

```sh
review=$(mktemp -d)
git show b737f2e^:crates/tex2word-goldens/tests/fork/reverse_all.json > "$review/parent.json"
python3 tools/golden/gen_nested_readback_deltas.py "$review/parent.json" "$review/out"
cmp "$review/out/reverse_all.json" crates/tex2word-goldens/tests/fork/reverse_all.json
```
