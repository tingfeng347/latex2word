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
