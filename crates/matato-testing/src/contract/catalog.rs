use super::{Selector, identity, load, validate_id};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

const SUITES: &str = ".matato-testing/suites";
const SCENARIOS: &str = ".matato-testing/scenarios";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Suite,
    Scenario,
}

impl Layout {
    fn parent(self) -> &'static str {
        match self {
            Self::Suite => SUITES,
            Self::Scenario => SCENARIOS,
        }
    }

    pub(super) fn directory(self, id: &str) -> String {
        format!("{}/{id}", self.parent())
    }
}

pub(crate) fn suite_dir(id: &str) -> String {
    Layout::Suite.directory(id)
}

const LAYOUTS: &[Layout] = &[Layout::Suite, Layout::Scenario];

fn parents(root: &Path, layouts: &[Layout]) -> Result<Vec<(Layout, PathBuf)>, &'static str> {
    let mut parents = Vec::new();
    for &layout in layouts {
        match load::real_path(root, layout.parent(), true) {
            Ok(path) => parents.push((layout, path)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err("cannot read suite directory"),
        }
    }
    Ok(parents)
}

pub(super) fn locate(root: &Path, id: &str) -> Result<Option<Layout>, &'static str> {
    validate_id(id).map_err(|_| "invalid selector ID")?;
    let mut found = None;
    for (layout, path) in parents(root, LAYOUTS)? {
        match fs::symlink_metadata(path.join(id)) {
            Ok(meta) if meta.is_dir() || meta.is_symlink() => {
                if found.replace(layout).is_some() {
                    return Err("ambiguous suite ID");
                }
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err("cannot inspect selected suite directory"),
        }
    }
    Ok(found)
}

pub(crate) fn suite_ids(root: &Path) -> Result<BTreeSet<String>, &'static str> {
    discover(root, &[Layout::Suite])
}

fn discover(root: &Path, layouts: &[Layout]) -> Result<BTreeSet<String>, &'static str> {
    let mut ids = BTreeSet::new();
    for (_, path) in parents(root, layouts)? {
        for entry in fs::read_dir(path).map_err(|_| "cannot read suite directory")? {
            let entry = entry.map_err(|_| "cannot read suite entry")?;
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            let kind = entry
                .file_type()
                .map_err(|_| "cannot inspect suite entry")?;
            if !kind.is_dir() || validate_id(&id).is_err() {
                continue;
            }
            match fs::symlink_metadata(entry.path().join("suite.json")) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => {
                    ids.insert(id);
                }
            }
        }
    }
    Ok(ids)
}

pub struct Selection {
    pub suite: String,
    pub scenario: Option<String>,
}

pub(crate) fn lookup(root: &Path, selector: &Selector) -> Result<Vec<Selection>, &'static str> {
    if let Selector::Id(id) = selector
        && locate(root, id)?.is_some()
    {
        // An explicit directory, even with no readable manifest, wins.
        return Ok(vec![Selection {
            suite: id.clone(),
            scenario: None,
        }]);
    }
    let ids = discover(root, LAYOUTS)?;
    match selector {
        Selector::All => Ok(ids
            .into_iter()
            .map(|suite| Selection {
                suite,
                scenario: None,
            })
            .collect()),
        Selector::Id(id) => {
            let mut hits = ids.into_iter().filter(|suite| {
                load::manifest(root, suite)
                    .ok()
                    .and_then(|(bytes, _)| identity(&bytes, suite).ok())
                    .is_some_and(|header| header.scenarios.contains(id))
            });
            let suite = hits.next().ok_or("unknown suite or scenario ID")?;
            if hits.next().is_some() {
                return Err("ambiguous scenario ID");
            }
            Ok(vec![Selection {
                suite,
                scenario: Some(id.clone()),
            }])
        }
    }
}
