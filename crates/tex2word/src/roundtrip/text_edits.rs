//! Narrow text-only updates for blocks whose source structure must survive.

use super::prose_text;
use tex2word_ir::{Block, Document, Inline, Table};
use tex2word_ooxml::xml::{qn, Element};

// Word splits nested emphasis into runs and may add layout font sizes. Compare
// their leaves, never transplant the native wrappers into the source.
fn leaves<'a>(inlines: &'a [Inline], out: &mut Vec<&'a Inline>) -> Option<()> {
    for inline in inlines {
        match inline {
            Inline::Text(t) if t.value.is_empty() => (),
            Inline::Text(_) | Inline::Ref(_) => out.push(inline),
            Inline::Emphasis(e) => leaves(&e.inlines, out)?,
            Inline::FontSize(f) => leaves(&f.inlines, out)?,
            _ => return None,
        }
    }
    Some(())
}

/// At most one changed text leaf. All other leaves must agree, including
/// the position and resolved target of every ordinary REF field. The caller
/// works on a copy and discards it on any mismatch.
pub(super) fn update_run(source: &mut [Inline], current: &[Inline]) -> Option<bool> {
    fn visit(
        source: &mut [Inline],
        runs: &mut std::vec::IntoIter<&Inline>,
        changed: &mut bool,
    ) -> Option<()> {
        for inline in source {
            match inline {
                Inline::Text(t) if t.value.is_empty() => (),
                Inline::Text(t) => {
                    let Inline::Text(new) = runs.next()? else {
                        return None;
                    };
                    if t.value != new.value {
                        if *changed || t.value.trim().is_empty() || new.value.trim().is_empty() {
                            return None;
                        }
                        t.value.clone_from(&new.value);
                        *changed = true;
                    }
                }
                Inline::Ref(old)
                    if old.style == "plain"
                        && matches!(
                            old.ref_kind.as_str(),
                            "generic" | "section" | "table" | "figure"
                        ) =>
                {
                    let Inline::Ref(new) = runs.next()? else {
                        return None;
                    };
                    if old.key.is_empty()
                        || old.key != new.key
                        || new.ref_kind != "generic"
                        || new.style != "plain"
                    {
                        return None;
                    }
                }
                Inline::Emphasis(e) => visit(&mut e.inlines, runs, changed)?,
                Inline::FontSize(f) => visit(&mut f.inlines, runs, changed)?,
                _ => return None,
            }
        }
        Some(())
    }
    let mut runs = Vec::new();
    leaves(current, &mut runs)?;
    let mut runs = runs.into_iter();
    let mut changed = false;
    visit(source, &mut runs, &mut changed)?;
    runs.next().is_none().then_some(changed)
}

fn visible_text(node: &Element) -> String {
    node.iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|text| text.text.as_deref())
        .collect()
}

// Ordinary trailing captions do not populate Table.label in the reader.
// Bind a unique native caption to the adjacent grid by its actual bookmark,
// including the case where both are inside one sidecar cell.
pub(super) fn reconcile_tables(root: &Element, source: &mut Document, current: &Document) {
    let Some(body) = root.find(&qn("w:body")) else {
        return;
    };
    let bookmarks = body.iter(Some(&qn("w:bookmarkStart")));
    // The reader validates these carriers. Do not promote an arbitrary
    // nested table or a deleted revision to a top-level source owner.
    let sidecars = body.findall(&qn("w:tbl")).into_iter().filter_map(|table| {
        let marker = table.find_path(&[&qn("w:tblPr"), &qn("w:tblCaption")])?;
        if marker.get(&qn("w:val"))? != "tex2word:sidecar" {
            return None;
        }
        table.find_path(&[&qn("w:tr"), &qn("w:tc")])
    });
    for parent in std::iter::once(body).chain(sidecars) {
        for pair in parent.children.windows(2) {
            if pair[0].is(&qn("w:tbl")) && pair[1].is(&qn("w:p")) {
                reconcile_table(&pair[0], &pair[1], &bookmarks, source, current);
            }
        }
    }
}

fn reconcile_table(
    grid: &Element,
    caption: &Element,
    bookmarks: &[&Element],
    source: &mut Document,
    current: &Document,
) -> Option<()> {
    let markers: Vec<_> = caption
        .iter(None)
        .into_iter()
        .filter(|node| {
            node.is(&qn("w:bookmarkStart"))
                || node.is(&qn("w:instrText"))
                || node.is(&qn("w:bookmarkEnd"))
        })
        .collect();
    let [start, sequence, end] = markers.as_slice() else {
        return None;
    };
    if !start.is(&qn("w:bookmarkStart"))
        || !sequence.is(&qn("w:instrText"))
        || sequence.text.as_deref()?.trim() != r"SEQ Table \* ARABIC"
        || !end.is(&qn("w:bookmarkEnd"))
        || start.get(&qn("w:id"))? != end.get(&qn("w:id"))?
        || caption
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])?
            .get(&qn("w:val"))?
            != "Caption"
    {
        return None;
    }
    let name = start.get(&qn("w:name"))?;
    if name.is_empty()
        || bookmarks
            .iter()
            .filter(|b| b.get(&qn("w:name")) == Some(name))
            .count()
            != 1
    {
        return None;
    }
    let mut owners = source
        .labels
        .iter()
        .filter(|(_, info)| info.bookmark == name);
    let (key, info) = owners.next()?;
    if owners.next().is_some() || info.kind != "table" {
        return None;
    }
    let mut tables = source
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, b)| match b {
            Block::Table(t) if t.label.as_ref() == Some(key) => Some((index, t)),
            _ => None,
        });
    let (index, original) = tables.next()?;
    if tables.next().is_some() || original.layout || !original.caption_numbered {
        return None;
    }
    let text = visible_text(caption);
    let (prefix, title) = text.split_once(": ")?;
    prefix.strip_prefix("Table ")?.parse::<usize>().ok()?;
    let mut matches = current.blocks.iter().filter_map(|b| match b {
        Block::Table(t) if t.caption.as_ref().is_some_and(|c| prose_text(c) == title) => {
            Some((b, t))
        }
        _ => None,
    });
    let (block, native) = matches.next()?;
    if matches.next().is_some()
        || native.label.is_some()
        || native.layout
        || !native.caption_numbered
    {
        return None;
    }
    let mut edited = original.clone();
    let caption_changed = update_run(edited.caption.as_mut()?, native.caption.as_ref()?)?;
    if update_grid(&mut edited, native, grid)? {
        // Never introduce a competing anchor for a different table.
        let signature = super::block_signature(block);
        let same_grid =
            |b: &Block| matches!(b, Block::Table(_)) && super::block_signature(b) == signature;
        if current.blocks.iter().filter(|b| same_grid(b)).count() != 1
            || source
                .blocks
                .iter()
                .enumerate()
                .any(|(i, b)| i != index && same_grid(b))
        {
            return None;
        }
    } else if !caption_changed {
        return Some(());
    }
    source.blocks[index] = Block::Table(edited);
    Some(())
}

// Do not infer moves, merges or replacements of a whole grid. Verify all
// cells against both the native IR and the table beside the bookmarked caption.
fn update_grid(edited: &mut Table, native: &Table, grid: &Element) -> Option<bool> {
    if edited.rows.len() != native.rows.len() {
        return None;
    }
    let mut cells = grid.iter(Some(&qn("w:tc"))).into_iter();
    let mut changed = 0;
    for (old, new) in edited.rows.iter_mut().zip(&native.rows) {
        if old.cells.len() != new.cells.len() {
            return None;
        }
        for (a, b) in old.cells.iter_mut().zip(&new.cells) {
            if (a.colspan, a.rowspan, b.colspan, b.rowspan) != (1, 1, 1, 1) {
                return None;
            }
            let ([Block::Paragraph(p)], [Block::Paragraph(q)]) =
                (a.blocks.as_mut_slice(), b.blocks.as_slice())
            else {
                return None;
            };
            if visible_text(cells.next()?) != prose_text(&q.inlines) {
                return None;
            }
            changed += usize::from(update_run(&mut p.inlines, &q.inlines)?);
            if changed > 1 {
                return None;
            }
        }
    }
    cells.next().is_none().then_some(changed == 1)
}
