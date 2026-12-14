# Contributing & development rules

Thanks for working on tex2word (Rust). This document is the rulebook; the
[architecture guide](../ARCHITECTURE.md) manual explains the architecture, the
golden tests and how behavior changes flow from the Python reference.

## Ground rules

1. **Review behavior against the appropriate baseline.** For Python compatibility
   changes, confirm the reference behavior. Record intentional fork-specific
   changes in the associated feature guide and cover them with regression tests.
2. **Dependencies need discussion.** Keep the ordinary conversion path
   deterministic and small. Adding a crate or native/runtime dependency is a
   design decision: document why it is needed, how it affects offline builds
   and runtime installation, and cover the new path with tests.
3. **Deterministic output.** The same input and `SOURCE_DATE_EPOCH` must
   give the same `.docx` bytes for a fixed build and environment. Don't
   introduce timestamps, hash-map iteration order or other nondeterminism.
4. **Never abort where Python doesn't.** Degrade the same way: drop or
   approximate the construct and log it to the conversion report.
5. **Don't edit generated files.** Regenerate them with the scripts in
   `tools/golden/`.

## Before you commit

CI checks formatting on stable. The workspace build, Clippy and tests run on
stable and the minimum supported Rust version (1.82).

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-fail-fast
```

For workbench changes, also run the [Python tests](../ARCHITECTURE.md#local-workbench)
from the repository root. Cover regressions at the entry point affected by the
change. For Python compatibility changes, check the recorded golden behavior.

## Commits & branches

- Work on a feature branch; do not commit directly to `main`.
- Write focused [Conventional Commits](https://www.conventionalcommits.org/).
- Reference the issue or the Python change you are porting.

## Pull requests

- Describe what changed and why, and which Python version or commit it
  matches.
- Include the test evidence (`fmt`/`clippy`/`test` green, goldens
  re-recorded if needed).
- Keep PRs reviewably small.

## Versioning

The project follows [Semantic Versioning](https://semver.org). The version is
set once in the workspace (`[workspace.package].version`, plus the matching
`version` on each entry of `[workspace.dependencies]`) and inherited by every
crate. Bump it there and add a [changelog](../CHANGELOG.md) entry.

## Code style

- Idiomatic Rust; let `rustfmt` and `clippy` decide the small stuff.
- Mirror the structure of the Python function you are porting, and name the
  Python function in the doc comment, so the next port is a small diff.
- Comment the *why*, especially where Python semantics differ from Rust's
  (code points vs bytes, `str.isdigit` vs `char::is_ascii_digit`, ...).
