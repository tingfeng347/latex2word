//! Proven source ownership for local displayed heading glue.
use std::collections::{HashMap, HashSet};
use tex2word_frontend::heading_layout::{self, Site};
use tex2word_ir::{json::Value, Block, Document};

#[derive(Debug)]
pub(crate) struct Headings {
    owners: Vec<(Site, String)>,
    spacing: HashMap<String, (i64, i64)>,
    book: bool,
}

fn string<'a>(v: &'a Value, name: &str) -> Result<&'a str, String> {
    v.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing heading {name}"))
}
fn integer(v: &Value, name: &str) -> Result<i64, String> {
    v.get(name)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("missing heading {name}"))
}
fn twips(sp: i64) -> Result<i64, String> {
    let value = (sp as f64 / 65536.0 * 72.0 / 72.27 * 20.0).round() as i64;
    if !(0..=31680).contains(&value) {
        return Err("source heading glue exceeds native paragraph range".into());
    }
    Ok(value)
}

impl Headings {
    pub fn load(
        value: Option<&Value>,
        source: &str,
        relative: &str,
        source_sha: &str,
    ) -> Result<Option<Self>, String> {
        let Some(value) = value else { return Ok(None) };
        if string(value, "status")? == "unavailable" {
            return Ok(None);
        }
        if string(value, "status")? != "collected"
            || string(value, "method")? != "direct-main-source-native-startsection-v1"
            || value
                .get("noninterference")
                .and_then(|v| v.get("passed"))
                .and_then(Value::as_bool)
                != Some(true)
        {
            return Err("unsupported or unverified source heading layout".into());
        }
        let sites = heading_layout::source_sites(source)?;
        let owners = value
            .get("source_owners")
            .and_then(Value::as_array)
            .ok_or("missing source heading owners")?;
        if owners.len() != sites.len() {
            return Err("source heading owner coverage mismatch".into());
        }
        let mut bound = Vec::new();
        let mut ids = HashSet::new();
        for (site, owner) in sites.into_iter().zip(owners) {
            let expected_id = format!("h{}x{}x{}", &source_sha[..16], site.start, site.end);
            if string(owner, "owner_id")? != expected_id
                || string(owner, "path")? != relative
                || string(owner, "source_sha256")? != source_sha
                || integer(owner, "start")? != site.start as i64
                || integer(owner, "end")? != site.end as i64
                || string(owner, "role")? != site.role
                || owner.get("starred").and_then(Value::as_bool) != Some(site.starred)
                || !ids.insert(expected_id.clone())
            {
                return Err(
                    "source heading owner identity does not match the immutable source site".into(),
                );
            }
            bound.push((site, expected_id));
        }
        let records = value
            .get("executions")
            .and_then(Value::as_array)
            .ok_or("missing source heading executions")?;
        if records.len() != bound.len() {
            return Err("source heading execution coverage mismatch".into());
        }
        let mut spacing = HashMap::new();
        for record in records {
            let id = string(record, "owner_id")?;
            let (site, _) = bound
                .iter()
                .find(|(_, key)| key == id)
                .ok_or("unknown source heading execution owner")?;
            if integer(record, "instance")? != 1
                || string(record, "role")? != site.role
                || integer(record, "starred")? != i64::from(site.starred)
            {
                return Err("source heading execution does not match its typed owner".into());
            }
            for prefix in ["before", "after"] {
                for field in ["natural_sp", "stretch_sp", "shrink_sp"] {
                    let n = integer(record, &format!("{prefix}_{field}"))?;
                    if !(0..=1073741823).contains(&n) {
                        return Err("invalid source heading glue dimension".into());
                    }
                }
                for field in ["stretch_order", "shrink_order"] {
                    if !(0..=3).contains(&integer(record, &format!("{prefix}_{field}"))?) {
                        return Err("invalid source heading glue order".into());
                    }
                }
            }
            if integer(record, "after_natural_sp")? <= 0 {
                return Err("run-in heading is not vertical paragraph spacing".into());
            }
            let before = match integer(record, "nobreak")? {
                0 => twips(integer(record, "before_natural_sp")?)?,
                1 => 0,
                _ => return Err("invalid source heading nobreak state".into()),
            };
            let after = twips(integer(record, "after_natural_sp")?)?;
            if spacing.insert(id.to_string(), (before, after)).is_some() {
                return Err("duplicate source heading execution".into());
            }
        }
        Ok(Some(Self {
            owners: bound,
            spacing,
            book: crate::typography::book_source(source),
        }))
    }

    pub fn annotated(&self, source: &str) -> String {
        heading_layout::annotate(source, &self.owners)
    }
    pub fn ids(&self) -> Vec<String> {
        self.owners.iter().map(|(_, id)| id.clone()).collect()
    }

    pub fn apply(&self, document: &mut Document) -> Result<(), String> {
        let mut seen = HashSet::new();
        for block in &mut document.blocks {
            let Block::Heading(heading) = block else {
                continue;
            };
            let Some(layout) = &mut heading.source_layout else {
                continue;
            };
            let (site, _) = self
                .owners
                .iter()
                .find(|(_, id)| id == &layout.owner_id)
                .ok_or("unbound IR source heading owner")?;
            let expected_level = match site.role.as_str() {
                "section" => 1,
                "subsection" => 2,
                "subsubsection" => 3,
                _ => 0,
            } + i64::from(self.book);
            if heading.level != expected_level
                || heading.numbered == site.starred
                || !seen.insert(layout.owner_id.clone())
            {
                return Err("IR source heading ownership is incomplete or ambiguous".into());
            }
            let (before, after) = self.spacing[&layout.owner_id];
            layout.before_twips = Some(before);
            layout.after_twips = Some(after);
        }
        if seen.len() != self.owners.len() {
            return Err("source heading owners were lost during native parsing".into());
        }
        Ok(())
    }
}
