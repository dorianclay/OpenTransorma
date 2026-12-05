//! Turning the editor's changes into a field-level patch on top of what a file holds
//! now (docs/spec/tag-editing.md, "Saving", step 1, and "Multi-value fields"). Pure: no
//! file and no database.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::{Conflict, FieldChange, Keep};
use crate::facets::{Splitter, fold};
use crate::housekeeping::variant_key;
use crate::tags::FileTags;
use crate::tags::write::{CoverEdit, FieldEdit, TagEdit};

/// How a multi-value field that feeds a Facet is split into chips and joined again for
/// one Song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRule {
    /// The Song's own Separators for the field, else the Library's, in order.
    pub separators: Vec<String>,
    /// The Library's Separator for the field (its first), for a field that had no value.
    pub library_first: String,
    /// Split Exceptions.
    pub exceptions: Vec<String>,
}

impl JoinRule {
    fn splitter(&self) -> Splitter {
        Splitter::new(&self.separators, &self.exceptions)
    }

    /// The Separator `value` is joined with: the first one in it, if splitting it gives
    /// several values (a Split Exception alone isn't joined).
    fn used_in(&self, value: &str) -> Option<&str> {
        if self.splitter().split(value).len() < 2 {
            return None;
        }
        self.separators
            .iter()
            .filter_map(|s| value.find(s.as_str()).map(|at| (at, s)))
            .min_by(|(a, x), (b, y)| a.cmp(b).then(y.len().cmp(&x.len())))
            .map(|(_, s)| s.as_str())
    }

    /// Writes `chips` the way the field was written (docs/spec/tag-editing.md,
    /// "Multi-value fields"): several native values stay native; a value joined with a
    /// Separator is joined with that one again (or the Song's or Library's first, if it
    /// held one value); a field that had no value gets one string joined with the
    /// Library's Separator.
    fn encode(&self, chips: &[String], before: &[String]) -> Vec<String> {
        if chips.len() < 2 || before.len() > 1 {
            return chips.to_vec();
        }
        let separator = match before {
            [] => self.library_first.as_str(),
            [value] => self.used_in(value).unwrap_or_else(|| {
                self.separators
                    .first()
                    .map_or(self.library_first.as_str(), String::as_str)
            }),
            _ => unreachable!(),
        };
        vec![chips.join(separator)]
    }
}

/// Values without blanks, trimmed.
pub(super) fn clean(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The chips of a multi-value field's values: native values as they are, else split the
/// way its Facet is.
pub(super) fn chips(values: &[String], rule: Option<&JoinRule>) -> Vec<String> {
    match rule {
        Some(rule) => {
            let refs: Vec<&str> = values.iter().map(String::as_str).collect();
            rule.splitter().values(&refs, values.len() > 1)
        }
        None => clean(values),
    }
}

fn encode(chips: &[String], before: &[String], rule: Option<&JoinRule>) -> Vec<String> {
    match rule {
        Some(rule) => rule.encode(chips, before),
        None => chips.to_vec(),
    }
}

/// Adds `value` unless a chip already is it (compared folded).
fn add_chip(chips: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !chips.iter().any(|c| fold(c) == fold(value)) {
        chips.push(value.to_owned());
    }
}

/// One Song's share of a save, with field names as its file has them.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    pub changes: Vec<FieldChange>,
    /// The tag cache's values of each changed field: what the editor showed when it
    /// showed `‹keep›`.
    pub cached: BTreeMap<String, Vec<String>>,
    /// Fields that feed a Facet.
    pub rules: HashMap<String, JoinRule>,
    pub resolutions: HashMap<String, Keep>,
    /// The editor's name of each field (`DATE` for `YEAR`), for conflicts and the Crate.
    pub names: HashMap<String, String>,
    /// Values written as they are (an Undo, a retried Undo).
    pub exact: Vec<FieldEdit>,
    pub cover: Option<Arc<CoverEdit>>,
    /// The file's values are the base, whatever was shown (Retry write).
    pub trust_disk: bool,
}

impl Work {
    pub fn name(&self, field: &str) -> String {
        self.names
            .get(field)
            .cloned()
            .unwrap_or_else(|| field.to_owned())
    }

    /// The editor's names of every field this edit tries to change, and `COVER`.
    pub fn fields_tried(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |f: String| {
            if !out.contains(&f) {
                out.push(f);
            }
        };
        for change in &self.changes {
            add(self.name(change.field()));
            if let FieldChange::Rename { to, .. } = change {
                add(self.name(to));
            }
        }
        for f in &self.exact {
            add(f.field.clone());
        }
        if self.cover.is_some() {
            add("COVER".into());
        }
        out
    }
}

/// The patch for a file that now holds `disk`: only the fields the changes alter, each
/// expected to still hold what was just read. A field set to new values that changed on
/// disk since the editor showed it is a conflict, unless the user already chose which
/// wins; with any conflict nothing is written to the file.
pub(crate) fn patch(work: &Work, disk: &FileTags) -> Result<TagEdit, Vec<Conflict>> {
    let on_disk = |field: &str| -> Vec<String> { disk.get(field).map(str::to_owned).collect() };
    let mut working: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut held: HashSet<String> = HashSet::new();
    let mut conflicts = Vec::new();

    for change in &work.changes {
        let field = change.field().to_owned();
        if held.contains(&field) {
            continue;
        }
        let before = on_disk(&field);
        let current = working
            .get(&field)
            .cloned()
            .unwrap_or_else(|| before.clone());
        let rule = work.rules.get(&field);
        let multi = rule.is_some() || before.len() > 1;
        let as_chips = |values: &[String]| {
            if multi {
                chips(values, rule)
            } else {
                clean(values)
            }
        };
        match change {
            FieldChange::Set { values, shown, .. } => {
                let new = encode(&clean(values), &before, rule);
                let expected = shown
                    .clone()
                    .unwrap_or_else(|| work.cached.get(&field).cloned().unwrap_or_default());
                if !work.trust_disk && before != expected && new != before {
                    match work.resolutions.get(&field) {
                        Some(Keep::Mine) => {}
                        Some(Keep::Theirs) => {
                            working.remove(&field);
                            held.insert(field);
                            continue;
                        }
                        None => {
                            conflicts.push(Conflict {
                                field: work.name(&field),
                                on_disk: before,
                                shown: expected,
                                mine: new,
                            });
                            working.remove(&field);
                            held.insert(field);
                            continue;
                        }
                    }
                }
                working.insert(field, new);
            }
            FieldChange::Add { value, .. } => {
                let mut list = as_chips(&current);
                add_chip(&mut list, value);
                working.insert(field, encode(&list, &before, rule));
            }
            FieldChange::Remove { value, .. } => {
                let mut list = as_chips(&current);
                list.retain(|c| fold(c) != fold(value.trim()));
                working.insert(field, encode(&list, &before, rule));
            }
            FieldChange::Respell { key, to, .. } => {
                let mut list = Vec::new();
                for chip in as_chips(&current) {
                    let chip = if variant_key(&chip) == *key {
                        to.clone()
                    } else {
                        chip
                    };
                    add_chip(&mut list, &chip);
                }
                working.insert(field, encode(&list, &before, rule));
            }
            FieldChange::Rename { to, .. } => {
                if current.is_empty() || *to == field {
                    continue;
                }
                working.insert(field, Vec::new());
                working.insert(to.clone(), current);
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(conflicts);
    }

    let mut fields: Vec<FieldEdit> = working
        .into_iter()
        .filter_map(|(field, values)| {
            let before = on_disk(&field);
            (values != before).then_some(FieldEdit {
                field,
                values,
                expected: Some(before),
            })
        })
        .collect();
    for exact in &work.exact {
        if !fields.iter().any(|f| f.field == exact.field) {
            fields.push(exact.clone());
        }
    }
    Ok(TagEdit {
        fields,
        cover: work.cover.as_deref().cloned(),
    })
}
