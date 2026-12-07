# Roundtrip regression fixtures

These small DOCX packages are checked in so Cargo tests work without local diagnostics or a running office application. The original diagnostic files are retained locally.

The note and equation packages exercise active content versus deleted revisions. The figure package was saved by WPS 12.1.29697 on 2026-12-06 after editing document text, two OMML equations and native shape text. WPS removed the converter manifest; the SDT owner, caption and bookmarks remain. These tests replay that saved package; they do not claim to repeat GUI editing.

| Fixture | Original diagnostic path | SHA-256 |
| --- | --- | --- |
| note-active.docx | diagnostics/repair-052-planning/roundtrip-repro/note-051.docx | 8749aa7d7881d1697ada05e733aca8df013c3f5268e6c5c5eb7cb2796df75eb6 |
| note-deleted-reference.docx | diagnostics/repair-052-planning/roundtrip-repro/note-deleted-reference.docx | 7c11817f812452cf5e36ccb4fb9a5ea56e7478df04294f78aecb754be65aec46 |
| equation-deleted-before-current.docx | diagnostics/repair-052-planning/roundtrip-repro/equation-deleted-before-current.docx | 5e55d78bf5b7525da51bb7580de501100b9da5387e92ee9440d48cad3eb24504 |
| wps-edited-native-figure.docx | diagnostics/repair-051-wps-edit-recovery/tex2word-wps-e81bf969f0774244a30229ce50b1e835.docx | 00921dd6940520214f728ddbcfe285a375dc768956ee0471237c15d1617c195d |
