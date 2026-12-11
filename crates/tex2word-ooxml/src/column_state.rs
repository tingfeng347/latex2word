//! Bind source-only column declarations to their current native section layout.
//! Prose and XML serialization details deliberately do not participate.

use std::collections::{BTreeMap, BTreeSet};

use crate::xml::{el, qn, Element};

pub const COLUMN_CHANGE_SDT_PREFIX: &str = "tex2word:column-change:1:";
pub const INITIAL_COLUMNS_SDT_PREFIX: &str = "tex2word:initial-columns:1:";

const CHANGED: &str =
    "native column layout changed; source column declarations cannot be recovered safely";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const PARAGRAPH_BOOKMARK_PREFIX: &str = "_Tex2WordColumnP2_";
const STABLE_BINDING_PREFIX: &str = "v2:";

fn paragraph_key(name: &str) -> Option<u32> {
    let suffix = name.strip_prefix(PARAGRAPH_BOOKMARK_PREFIX)?;
    (suffix.len() == 8 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(suffix, 16).ok())
        .flatten()
        .filter(|key| *key != 0)
}

/// These zero-width native bookmarks identify paragraph ownership, not labels.
pub fn is_paragraph_bookmark(name: &str) -> bool {
    paragraph_key(name).is_some()
}

enum Marker {
    Initial(i64, Option<String>),
    Change(i64, String),
}

impl Marker {
    fn event(&self) -> String {
        match self {
            Self::Initial(number, _) => format!("I{number}"),
            Self::Change(number, kinds) => format!("C{number}:{kinds}"),
        }
    }
}

fn marker(element: &Element) -> Result<Option<Marker>, String> {
    if !element.is(&qn("w:sdt")) {
        return Ok(None);
    }
    let tag = element
        .find(&qn("w:sdtPr"))
        .and_then(|properties| properties.find(&qn("w:tag")))
        .and_then(|tag| tag.get(&qn("w:val")));
    let Some(tag) = tag.filter(|tag| {
        tag.starts_with(INITIAL_COLUMNS_SDT_PREFIX) || tag.starts_with(COLUMN_CHANGE_SDT_PREFIX)
    }) else {
        return Ok(None);
    };
    let content = element
        .find(&qn("w:sdtContent"))
        .ok_or_else(|| CHANGED.to_string())?;
    if !content.children.is_empty()
        || content
            .text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
    {
        return Err("column metadata must not contain document content".into());
    }
    if let Some(initial) = tag.strip_prefix(INITIAL_COLUMNS_SDT_PREFIX) {
        let (number, signature) = initial
            .split_once('|')
            .map_or((initial, None), |(number, signature)| {
                (number, Some(signature.to_string()))
            });
        let number = integer(Some(number), 1)?;
        if !(1..=45).contains(&number) {
            return Err(CHANGED.into());
        }
        Ok(Some(Marker::Initial(number, signature)))
    } else {
        let change = tag
            .strip_prefix(COLUMN_CHANGE_SDT_PREFIX)
            .ok_or_else(|| CHANGED.to_string())?;
        let (number, kinds) = change.split_once(':').ok_or_else(|| CHANGED.to_string())?;
        let number = integer(Some(number), 1)?;
        if !matches!(number, 1 | 2)
            || (!kinds.is_empty()
                && !kinds
                    .split(',')
                    .all(|kind| matches!(kind, "newpage" | "clearpage")))
        {
            return Err(CHANGED.into());
        }
        Ok(Some(Marker::Change(number, kinds.into())))
    }
}

#[derive(Default)]
struct State {
    events: Vec<String>,
    initial: Vec<(i64, Option<String>)>,
    changes: usize,
    paragraphs: usize,
}

impl State {
    fn signature(&self) -> String {
        format!("{}|P{}", self.events.join("|"), self.paragraphs)
    }
}

fn integer(value: Option<&str>, default: i64) -> Result<i64, String> {
    value.map_or(Ok(default), |value| {
        value.parse::<i64>().map_err(|_| CHANGED.into())
    })
}

fn boolean(value: Option<&str>, default: bool) -> Result<bool, String> {
    match value {
        None => Ok(default),
        Some("1" | "true" | "on") => Ok(true),
        Some("0" | "false" | "off") => Ok(false),
        _ => Err(CHANGED.into()),
    }
}

fn section_event(section: &Element) -> Result<String, String> {
    let start = match section.find(&qn("w:type")) {
        Some(kind) => kind.get(&qn("w:val")).ok_or_else(|| CHANGED.to_string())?,
        None => "nextPage",
    };
    if !matches!(
        start,
        "nextPage" | "continuous" | "evenPage" | "oddPage" | "nextColumn"
    ) {
        return Err(CHANGED.into());
    }
    let columns = section.find(&qn("w:cols"));
    let attr = |name| columns.and_then(|columns| columns.get(&qn(name)));
    let number = integer(attr("w:num"), 1)?;
    if !(1..=45).contains(&number) {
        return Err(CHANGED.into());
    }
    let equal = boolean(attr("w:equalWidth"), true)?;
    let separator = boolean(attr("w:sep"), false)?;
    // A single column has no inter-column gap. Word commonly materializes
    // its otherwise irrelevant default space when saving a document.
    let space = if number == 1 {
        0
    } else {
        integer(attr("w:space"), 720)?
    };
    if space < 0 {
        return Err(CHANGED.into());
    }
    let mut widths = Vec::new();
    if let Some(columns) = columns {
        for column in columns.findall(&qn("w:col")) {
            let width = integer(column.get(&qn("w:w")), 0)?;
            let gap = integer(column.get(&qn("w:space")), 0)?;
            if width < 0 || gap < 0 {
                return Err(CHANGED.into());
            }
            widths.push(format!("{width},{gap}"));
        }
    }
    Ok(format!(
        "S{start}/{number}/{}/{}/{space}/{}",
        u8::from(equal),
        u8::from(separator),
        widths.join(";")
    ))
}

fn scan(
    element: &Element,
    state: &mut State,
    carrier: Option<usize>,
    parent: Option<&Element>,
) -> Result<(), String> {
    // Old properties inside tracked formatting changes are not active sections.
    if element.ns.as_deref() == Some(W) && element.local.ends_with("PrChange") {
        return Ok(());
    }
    let carrier = if element.is(&qn("w:p")) {
        state.paragraphs += 1;
        Some(state.paragraphs)
    } else {
        carrier
    };
    let position = carrier.map_or_else(
        || format!("b{}", state.paragraphs),
        |number| format!("p{number}"),
    );
    if element.is(&qn("w:sectPr")) {
        if !parent.is_some_and(|parent| {
            (parent.is(&qn("w:pPr")) && carrier.is_some())
                || (parent.is(&qn("w:body")) && carrier.is_none())
        }) {
            return Err(CHANGED.into());
        }
        state
            .events
            .push(format!("{}@{position}", section_event(element)?));
        return Ok(());
    }
    if let Some(marker) = marker(element)? {
        state.events.push(format!("{}@{position}", marker.event()));
        match marker {
            Marker::Initial(number, signature) => state.initial.push((number, signature)),
            Marker::Change(_, _) => state.changes += 1,
        }
        return Ok(());
    }
    for child in &element.children {
        scan(child, state, carrier, Some(element))?;
    }
    Ok(())
}

fn set_binding(element: &mut Element, value: &str) -> bool {
    if element.is(&qn("w:sdt")) {
        if let Some(tag) = element
            .find_mut(&qn("w:sdtPr"))
            .and_then(|properties| properties.find_mut(&qn("w:tag")))
        {
            if tag
                .get(&qn("w:val"))
                .is_some_and(|tag| tag.starts_with(INITIAL_COLUMNS_SDT_PREFIX))
            {
                tag.set(&qn("w:val"), value);
                return true;
            }
        }
    }
    element
        .children
        .iter_mut()
        .any(|child| set_binding(child, value))
}

fn has_markers(element: &Element) -> bool {
    if element.ns.as_deref() == Some(W) && element.local.ends_with("PrChange") {
        return false;
    }
    if element.is(&qn("w:sdt"))
        && element
            .find(&qn("w:sdtPr"))
            .and_then(|properties| properties.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            .is_some_and(|tag| {
                tag.starts_with(INITIAL_COLUMNS_SDT_PREFIX)
                    || tag.starts_with(COLUMN_CHANGE_SDT_PREFIX)
            })
    {
        return true;
    }
    element.children.iter().any(has_markers)
}

/// A stable identity lives in the paragraph itself, so editing its prose or
/// inserting another paragraph does not renumber any section carrier. A pair
/// of ordinary, empty bookmarks adds neither runs nor visible layout.
fn identify_paragraphs(body: &mut Element) -> Result<(), String> {
    let mut used = BTreeSet::new();
    for bookmark in body.iter(Some(&qn("w:bookmarkStart"))) {
        if bookmark
            .get(&qn("w:name"))
            .is_some_and(|name| name.starts_with(PARAGRAPH_BOOKMARK_PREFIX))
        {
            return Err(CHANGED.into());
        }
        if let Some(id) = bookmark
            .get(&qn("w:id"))
            .and_then(|id| id.parse::<u64>().ok())
        {
            used.insert(id);
        }
    }
    fn visit(
        element: &mut Element,
        next_key: &mut u32,
        next_id: &mut u64,
        used: &mut BTreeSet<u64>,
    ) -> Result<(), String> {
        if element.ns.as_deref() == Some(W) && element.local.ends_with("PrChange") {
            return Ok(());
        }
        if element.is(&qn("w:p")) {
            while used.contains(next_id) {
                *next_id = next_id.checked_add(1).ok_or_else(|| CHANGED.to_string())?;
            }
            let id = next_id.to_string();
            used.insert(*next_id);
            let name = format!("{PARAGRAPH_BOOKMARK_PREFIX}{:08X}", *next_key);
            *next_key = next_key.checked_add(1).ok_or_else(|| CHANGED.to_string())?;
            let index = usize::from(
                element
                    .children
                    .first()
                    .is_some_and(|child| child.is(&qn("w:pPr"))),
            );
            element.insert(
                index,
                el("w:bookmarkStart", &[("w:id", &id), ("w:name", &name)]),
            );
            element.insert(index + 1, el("w:bookmarkEnd", &[("w:id", &id)]));
        }
        for child in &mut element.children {
            visit(child, next_key, next_id, used)?;
        }
        Ok(())
    }
    visit(body, &mut 1, &mut 1, &mut used)
}

fn paragraph_keys(paragraph: &Element) -> Result<Vec<u32>, String> {
    let mut keys = Vec::new();
    for (index, bookmark) in paragraph
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| child.is(&qn("w:bookmarkStart")))
    {
        let Some(name) = bookmark
            .get(&qn("w:name"))
            .filter(|name| name.starts_with(PARAGRAPH_BOOKMARK_PREFIX))
        else {
            continue;
        };
        let key = paragraph_key(name).ok_or_else(|| CHANGED.to_string())?;
        let id = bookmark
            .get(&qn("w:id"))
            .and_then(|id| id.parse::<u64>().ok())
            .ok_or_else(|| CHANGED.to_string())?;
        let ends = paragraph
            .children
            .iter()
            .enumerate()
            .filter(|(_, child)| {
                child.is(&qn("w:bookmarkEnd"))
                    && child.get(&qn("w:id")).and_then(|id| id.parse::<u64>().ok()) == Some(id)
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if ends.len() != 1 || ends[0] <= index {
            return Err(CHANGED.into());
        }
        keys.push(key);
    }
    Ok(keys)
}

#[derive(Default)]
struct StableState {
    events: Vec<String>,
    /// The active control events immediately before/after each surviving
    /// original paragraph. Missing ordinary paragraphs are intentional edits.
    paragraphs: BTreeMap<u32, (usize, usize)>,
    inserted: Vec<(usize, usize)>,
}

impl StableState {
    fn signature(&self) -> String {
        let paragraphs = self
            .paragraphs
            .iter()
            .map(|(key, (before, after))| format!("{key:08X}@{before},{after}"))
            .collect::<Vec<_>>()
            .join(";");
        format!(
            "{STABLE_BINDING_PREFIX}{}|B{paragraphs}",
            self.events.join("|")
        )
    }
}

fn stable_scan(
    element: &Element,
    state: &mut StableState,
    carrier: Option<&[u32]>,
    parent: Option<&Element>,
) -> Result<(), String> {
    if element.ns.as_deref() == Some(W) && element.local.ends_with("PrChange") {
        return Ok(());
    }
    let keys = element
        .is(&qn("w:p"))
        .then(|| paragraph_keys(element))
        .transpose()?;
    let before = state.events.len();
    let carrier = keys.as_deref().or(carrier);
    let position = || match carrier {
        None => Ok("b".to_string()),
        Some([key]) => Ok(format!("p{key:08X}")),
        _ => Err(CHANGED.to_string()),
    };
    if element.is(&qn("w:sectPr")) {
        if !parent.is_some_and(|parent| {
            (parent.is(&qn("w:pPr")) && carrier.is_some())
                || (parent.is(&qn("w:body")) && carrier.is_none())
        }) {
            return Err(CHANGED.into());
        }
        state
            .events
            .push(format!("{}@{}", section_event(element)?, position()?));
        return Ok(());
    }
    if let Some(marker) = marker(element)? {
        state
            .events
            .push(format!("{}@{}", marker.event(), position()?));
        return Ok(());
    }
    if element.is(&qn("w:bookmarkStart"))
        && element
            .get(&qn("w:name"))
            .is_some_and(|name| name.starts_with(PARAGRAPH_BOOKMARK_PREFIX))
        && !parent.is_some_and(|parent| parent.is(&qn("w:p")))
    {
        return Err(CHANGED.into());
    }
    for child in &element.children {
        stable_scan(child, state, carrier, Some(element))?;
    }
    if let Some(keys) = keys {
        if keys.is_empty() {
            state.inserted.push((before, state.events.len()));
        }
        for key in keys {
            if state
                .paragraphs
                .insert(key, (before, state.events.len()))
                .is_some()
            {
                return Err(CHANGED.into());
            }
        }
    }
    Ok(())
}

fn validate_stable(body: &Element, signature: &str) -> Result<(), String> {
    let (events, paragraphs) = signature
        .strip_prefix(STABLE_BINDING_PREFIX)
        .and_then(|signature| signature.split_once("|B"))
        .ok_or_else(|| CHANGED.to_string())?;
    let mut expected = BTreeMap::new();
    for paragraph in paragraphs
        .split(';')
        .filter(|paragraph| !paragraph.is_empty())
    {
        let (key, scope) = paragraph
            .split_once('@')
            .ok_or_else(|| CHANGED.to_string())?;
        let key = u32::from_str_radix(key, 16)
            .ok()
            .filter(|key| *key != 0)
            .ok_or_else(|| CHANGED.to_string())?;
        let (before, after) = scope.split_once(',').ok_or_else(|| CHANGED.to_string())?;
        let before = before.parse::<usize>().map_err(|_| CHANGED.to_string())?;
        let after = after.parse::<usize>().map_err(|_| CHANGED.to_string())?;
        if before > after || expected.insert(key, (before, after)).is_some() {
            return Err(CHANGED.into());
        }
    }
    let mut current = StableState::default();
    stable_scan(body, &mut current, None, None)?;
    if current.events.join("|") != events
        || current
            .paragraphs
            .iter()
            .any(|(key, scope)| expected.get(key) != Some(scope))
    {
        return Err(CHANGED.into());
    }
    // New prose must stay in an existing content region, including just before
    // its section carrier. A formerly empty gap between a native section and
    // its source declaration has no unambiguous source column side. Likewise,
    // appending after a trailing metadata-only declaration cannot activate its
    // column count: that section never existed natively. Original regions stay
    // editable even after all their ordinary paragraphs have been deleted.
    if current.inserted.iter().any(|scope| {
        !expected.values().any(|original| {
            original == scope
                || (scope.0 == scope.1
                    && original.0 == scope.0
                    && current
                        .events
                        .get(scope.0)
                        .is_some_and(|event| event.starts_with('S')))
        })
    }) {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// Record normalized section properties and marker order after all layout work.
pub fn bind(body: &mut Element) -> Result<(), String> {
    if !has_markers(body) {
        return Ok(());
    }
    let mut state = State::default();
    scan(body, &mut state, None, None)?;
    if state.initial.is_empty() && state.changes == 0 {
        return Ok(());
    }
    if state.initial.len() != 1 || state.changes == 0 {
        return Err(CHANGED.into());
    }
    // Binding is a writer operation, never a repair path for edited controls.
    if state.initial[0].1.is_some() {
        return validate(body);
    }
    identify_paragraphs(body)?;
    let mut stable = StableState::default();
    stable_scan(body, &mut stable, None, None)?;
    let value = format!(
        "{INITIAL_COLUMNS_SDT_PREFIX}{}|{}",
        state.initial[0].0,
        stable.signature()
    );
    if !set_binding(body, &value) {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// Fail before source recovery if native layout or its controlled markers drift.
pub fn validate(body: &Element) -> Result<(), String> {
    if !has_markers(body) {
        return Ok(());
    }
    let mut state = State::default();
    scan(body, &mut state, None, None)?;
    if state.initial.is_empty() && state.changes == 0 {
        return Ok(());
    }
    if state.initial.len() != 1 || state.changes == 0 {
        return Err(CHANGED.into());
    }
    let signature = state.initial[0]
        .1
        .as_deref()
        .ok_or_else(|| CHANGED.to_string())?;
    if signature.starts_with(STABLE_BINDING_PREFIX) {
        return validate_stable(body, signature);
    }
    // Existing v1 documents keep their original strict positional contract.
    // There is no reliable identity with which to migrate an already edited v1.
    if signature != state.signature() {
        return Err(CHANGED.into());
    }
    Ok(())
}
