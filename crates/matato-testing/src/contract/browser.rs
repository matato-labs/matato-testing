use crate::evidence::Diagnostic;
use serde::Deserialize;
use std::collections::BTreeSet;
use url::Url;

pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserSuite {
    version: u32,
    kind: Kind,
    pub id: String,
    pub origin: String,
    pub fixture: String,
    pub fixture_check_path: String,
    pub scenarios: Vec<BrowserScenario>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Browser,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserScenario {
    pub id: String,
    #[serde(default, rename = "description")]
    _description: serde::de::IgnoredAny,
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
pub struct Step {
    pub id: String,
    #[serde(default, rename = "description")]
    _description: serde::de::IgnoredAny,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Navigate { path: String },
    Fill { selector: Selector, value: String },
    Click { selector: Selector },
    AssertVisible { selector: Selector },
    AssertText { selector: Selector, text: String },
    AssertUrl { path: String },
}

#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Selector {
    TestId { test_id: String },
    Role { role: Role, name: String },
}

// Fixed role vocabulary. Keep this independent of the optional browser dependency.
macro_rules! roles {
    ($($role:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum Role { $($role),+ }
        #[cfg(feature = "browser")]
        impl From<Role> for playwright_rs::AriaRole {
            fn from(role: Role) -> Self {
                match role { $(Role::$role => Self::$role),+ }
            }
        }
    };
}
roles!(
    Alert,
    Alertdialog,
    Application,
    Article,
    Banner,
    Blockquote,
    Button,
    Caption,
    Cell,
    Checkbox,
    Code,
    Columnheader,
    Combobox,
    Complementary,
    Contentinfo,
    Definition,
    Deletion,
    Dialog,
    Directory,
    Document,
    Emphasis,
    Feed,
    Figure,
    Form,
    Generic,
    Grid,
    Gridcell,
    Group,
    Heading,
    Img,
    Insertion,
    Link,
    List,
    Listbox,
    Listitem,
    Log,
    Main,
    Marquee,
    Math,
    Meter,
    Menu,
    Menubar,
    Menuitem,
    Menuitemcheckbox,
    Menuitemradio,
    Navigation,
    None,
    Note,
    Option,
    Paragraph,
    Presentation,
    Progressbar,
    Radio,
    Radiogroup,
    Region,
    Row,
    Rowgroup,
    Rowheader,
    Scrollbar,
    Search,
    Searchbox,
    Separator,
    Slider,
    Spinbutton,
    Status,
    Strong,
    Subscript,
    Superscript,
    Switch,
    Tab,
    Table,
    Tablist,
    Tabpanel,
    Term,
    Textbox,
    Time,
    Timer,
    Toolbar,
    Tooltip,
    Tree,
    Treegrid,
    Treeitem
);

impl BrowserSuite {
    /// Approval verification belongs to the common loader, not this parser.
    pub fn parse(bytes: &[u8], expected_id: &str) -> Result<Self, Diagnostic> {
        let suite: Self = serde_json::from_slice(bytes).map_err(|_| Diagnostic::InvalidManifest)?;
        suite.validate(expected_id)?;
        Ok(suite)
    }

    pub(crate) fn verified(&self) -> bool {
        self.version == 4
    }

    pub(crate) fn navigation_paths(&self) -> impl Iterator<Item = &str> {
        self.scenarios
            .iter()
            .flat_map(BrowserScenario::navigation_paths)
    }

    fn verified_scope(&self) -> bool {
        super::http::literal_path(&self.fixture_check_path)
            && self
                .scenarios
                .iter()
                .flat_map(|s| &s.steps)
                .all(|step| match &step.action {
                    Action::Navigate { path } | Action::AssertUrl { path } => {
                        super::http::literal_path(path)
                    }
                    Action::AssertVisible { .. } | Action::AssertText { .. } => true,
                    _ => false,
                })
    }

    pub fn validate(&self, expected_id: &str) -> Result<(), Diagnostic> {
        let invalid = Diagnostic::InvalidManifest;
        let _ = self.kind;
        if !matches!(self.version, 3 | 4)
            || self.id != expected_id
            || self.scenarios.is_empty()
            || self.verified() && !self.verified_scope()
        {
            return Err(invalid);
        }
        let mut ids = BTreeSet::new();
        unique(&mut ids, &self.id)?;
        unique(&mut BTreeSet::new(), &self.fixture)?;
        let origin = parse_origin(&self.origin).ok_or(invalid)?;
        relative_url(&origin, &self.fixture_check_path).ok_or(invalid)?;
        ids.clear();
        for scenario in &self.scenarios {
            unique(&mut ids, &scenario.id)?;
            scenario.validate(&origin)?;
        }
        Ok(())
    }

    pub fn resolve_binding(
        &self,
        url: Option<&str>,
        fixture: Option<&str>,
    ) -> Result<BrowserBinding, Diagnostic> {
        let (url, fixture) = url.zip(fixture).ok_or(Diagnostic::MissingBinding)?;
        let origin = parse_origin(url).ok_or(Diagnostic::BindingMismatch)?;
        if parse_origin(&self.origin).as_ref() != Some(&origin) || fixture != self.fixture {
            return Err(Diagnostic::BindingMismatch);
        }
        Ok(BrowserBinding {
            origin,
            fixture: fixture.into(),
        })
    }
}

#[derive(Debug)]
pub struct BrowserBinding {
    origin: Url,
    fixture: String,
}

impl BrowserBinding {
    pub fn origin(&self) -> &Url {
        &self.origin
    }
    pub fn fixture(&self) -> &str {
        &self.fixture
    }
}

impl BrowserScenario {
    pub(crate) fn navigation_paths(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().filter_map(|step| match &step.action {
            Action::Navigate { path } => Some(path.as_str()),
            _ => None,
        })
    }

    fn validate(&self, origin: &Url) -> Result<(), Diagnostic> {
        let mut ids = BTreeSet::new();
        if self.steps.is_empty() {
            return Err(Diagnostic::InvalidManifest);
        }
        for step in &self.steps {
            unique(&mut ids, &step.id)?;
            if !(1..=super::MAX_TIMEOUT_MS).contains(&step.timeout_ms) || !step.action.valid(origin)
            {
                return Err(Diagnostic::InvalidManifest);
            }
        }
        Ok(())
    }
}

impl Action {
    fn valid(&self, origin: &Url) -> bool {
        match self {
            Self::Navigate { path } | Self::AssertUrl { path } => {
                relative_url(origin, path).is_some()
            }
            Self::Fill { selector, .. }
            | Self::Click { selector }
            | Self::AssertVisible { selector }
            | Self::AssertText { selector, .. } => match selector {
                Selector::TestId { test_id } => !test_id.is_empty(),
                Selector::Role { .. } => true,
            },
        }
    }
}

pub fn parse_origin(input: &str) -> Option<Url> {
    let (scheme, authority) = input.split_once("://")?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if !matches!(scheme, "http" | "https")
        || !clean(input)
        || authority.is_empty()
        || authority.contains(['/', '@', '?', '#'])
    {
        return None;
    }
    let url = Url::parse(input).ok()?;
    (url.host().is_some() && url.path() == "/").then_some(url)
}

pub fn relative_url(origin: &Url, path: &str) -> Option<Url> {
    if !path.starts_with('/') || path.starts_with("//") || !clean(path) {
        return None;
    }
    let url = origin.join(path).ok()?;
    (url.origin() == origin.origin()).then_some(url)
}

fn clean(value: &str) -> bool {
    !value.contains('\\') && !value.bytes().any(|b| b.is_ascii_control() || b == b' ')
}

fn unique<'a>(ids: &mut BTreeSet<&'a str>, id: &'a str) -> Result<(), Diagnostic> {
    if id.split(['.', '-', '_']).all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    }) && ids.insert(id)
    {
        Ok(())
    } else {
        Err(Diagnostic::InvalidManifest)
    }
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_MS
}
