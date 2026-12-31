use anyhow::{bail, Context, Result};
use kanata_tcp_protocol::FakeKeyActionMessage;
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::wm::Window;

pub fn parent_or_current(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    default_layer: Option<String>,
    kanata_config: Option<PathBuf>,
    composer_source: Option<PathBuf>,
    composer: Option<RawComposer>,
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawComposer {
    source: Option<PathBuf>,
    paste_command: Option<RawCommand>,
    leaders: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawCommand {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    class: Option<String>,
    title: Option<String>,
    layer: Option<String>,
    on_enter: Option<Actions>,
    on_leave: Option<Actions>,
    #[serde(default)]
    keys: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    pub cmd: Option<String>,
    pub virtual_key: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerConfig {
    pub source: Option<PathBuf>,
    pub paste_command: Vec<String>,
    pub leaders: Vec<String>,
}

impl Default for ComposerConfig {
    fn default() -> Self {
        Self {
            source: None,
            paste_command: vec!["wtype".to_owned(), "--".to_owned()],
            leaders: vec!["S-scln".to_owned()],
        }
    }
}

pub struct Config {
    pub default_layer: Option<String>,
    pub kanata_config: Option<PathBuf>,
    pub composer: ComposerConfig,
    pub rules: Vec<Rule>,
}

pub struct Rule {
    class: Option<Regex>,
    title: Option<Regex>,
    pub layer: Option<String>,
    pub on_enter: Option<Actions>,
    pub on_leave: Option<Actions>,
    pub keys: BTreeMap<String, BTreeMap<String, String>>,
}

pub fn action(input: &str) -> Result<FakeKeyActionMessage> {
    use FakeKeyActionMessage::*;
    match input.to_ascii_lowercase().as_str() {
        "press" => Ok(Press),
        "release" => Ok(Release),
        "tap" => Ok(Tap),
        "toggle" => Ok(Toggle),
        _ => bail!("invalid action '{input}', use Press, Release, Tap or Toggle"),
    }
}

fn pattern(p: Option<String>) -> Result<Option<Regex>> {
    match p.as_deref() {
        None | Some("*") => Ok(None),
        Some(p) => Ok(Some(Regex::new(p)?)),
    }
}

pub fn parse(text: &str, layers: &[String]) -> Result<Config> {
    let raw: RawConfig = toml::from_str(text).context("expected TOML with [[rules]] entries")?;
    if !layers.is_empty() {
        if let Some(layer) = &raw.default_layer {
            if !layers.contains(layer) {
                bail!("default_layer '{layer}' is not defined in kanata (see --layers)");
            }
        }
    }
    let has_key_overrides = raw.rules.iter().any(|rule| !rule.keys.is_empty());
    let kanata_config = raw.kanata_config.map(expand_home).transpose()?;
    let mut composer = ComposerConfig::default();
    if let Some(source) = raw.composer_source {
        composer.source = Some(expand_home(source)?);
    }
    if let Some(raw_composer) = raw.composer {
        if let Some(source) = raw_composer.source {
            if composer.source.is_some() {
                bail!("set either composer.source or legacy composer_source, not both");
            }
            composer.source = Some(expand_home(source)?);
        }
        if let Some(paste_command) = raw_composer.paste_command {
            composer.paste_command = match paste_command {
                RawCommand::One(command) => vec![command],
                RawCommand::Many(commands) => commands,
            };
        }
        if let Some(leaders) = raw_composer.leaders {
            composer.leaders = leaders;
        }
    }
    if composer.paste_command.is_empty()
        || composer
            .paste_command
            .iter()
            .any(|arg| arg.trim().is_empty())
    {
        bail!("[composer] paste_command must contain non-blank command arguments");
    }
    if composer.leaders.is_empty()
        || composer
            .leaders
            .iter()
            .any(|leader| leader.trim().is_empty())
    {
        bail!("[composer] leaders must contain at least one non-blank key sequence");
    }
    if (has_key_overrides || composer.source.is_some()) && kanata_config.is_none() {
        bail!("kanata_config is required when using key overrides or composer generation");
    }
    let rules = raw
        .rules
        .into_iter()
        .enumerate()
        .map(|(i, r)| rule(r, layers).with_context(|| format!("invalid config: rule #{}", i + 1)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Config {
        default_layer: raw.default_layer,
        kanata_config,
        composer,
        rules,
    })
}

fn rule(r: RawRule, layers: &[String]) -> Result<Rule> {
    if r.class.is_none()
        && r.title.is_none()
        && r.layer.is_none()
        && r.on_enter.is_none()
        && r.on_leave.is_none()
        && r.keys.is_empty()
    {
        bail!("must define at least one rule field");
    }
    for value in [&r.class, &r.title, &r.layer].into_iter().flatten() {
        if value.trim().is_empty() {
            bail!("string fields must not be blank");
        }
    }
    for actions in [&r.on_enter, &r.on_leave].into_iter().flatten() {
        validate_actions(actions)?;
    }
    if let Some(l) = &r.layer {
        if !layers.is_empty() && !layers.contains(l) {
            bail!("layer '{l}' is not defined in kanata (see --layers)");
        }
    }
    for (layer, keys) in &r.keys {
        if !layers.is_empty() && !layers.contains(layer) {
            bail!("key override layer '{layer}' is not defined in kanata (see --layers)");
        }
        if layer.trim().is_empty() {
            bail!("key override layer must not be blank");
        }
        if keys.is_empty() {
            bail!("key override table for layer '{layer}' must not be empty");
        }
        for (key, action) in keys {
            if key.trim().is_empty() || action.trim().is_empty() {
                bail!("key names and Kanata actions must not be blank");
            }
        }
    }
    Ok(Rule {
        class: pattern(r.class)?,
        title: pattern(r.title)?,
        layer: r.layer,
        on_enter: r.on_enter,
        on_leave: r.on_leave,
        keys: r.keys,
    })
}

fn validate_actions(actions: &Actions) -> Result<()> {
    if actions.cmd.is_none() && actions.virtual_key.is_none() {
        bail!("action block must define cmd or virtual_key");
    }
    if actions
        .cmd
        .as_ref()
        .is_some_and(|cmd| cmd.trim().is_empty())
    {
        bail!("command must not be blank");
    }
    if let Some((name, action_name)) = &actions.virtual_key {
        if name.trim().is_empty() {
            bail!("virtual key name must not be blank");
        }
        action(action_name)?;
    }
    Ok(())
}

pub fn expand_home(path: PathBuf) -> Result<PathBuf> {
    if path == Path::new("~") {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .context("cannot expand '~' because HOME is not set");
    }
    if let Some(rest) = path.to_str().and_then(|value| value.strip_prefix("~/")) {
        let home = std::env::var_os("HOME").context("cannot expand '~' because HOME is not set")?;
        return Ok(PathBuf::from(home).join(rest));
    }
    Ok(path)
}

fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "config {} does not exist; run `kanman init` to create a starter config",
                path.display()
            );
        }
        Err(error) => Err(error).with_context(|| format!("cannot read config {}", path.display())),
    }
}

pub struct ConfigFile {
    config: Config,
    text: String,
    layers: Vec<String>,
}

impl ConfigFile {
    pub fn load(path: &Path, layers: &[String]) -> Result<Self> {
        let text = read(path)?;
        let config = parse(&text, layers)?;
        Ok(Self {
            config,
            text,
            layers: layers.to_vec(),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Reload when the file contents change; invalid content keeps the previous config.
    pub fn refresh(&mut self, path: &Path) -> Result<bool> {
        let text = read(path)?;
        if text == self.text {
            return Ok(false);
        }
        // NOTE: Record observed text before parsing so repeated polls do not re-log errors.
        self.text = text;
        self.config = parse(&self.text, &self.layers)?;
        Ok(true)
    }
}

/// NOTE: Return all matching rule indices in declaration order.
pub fn matching(rules: &[Rule], win: &Window) -> Vec<usize> {
    let ok = |re: &Option<Regex>, s: &str| re.as_ref().is_none_or(|re| re.is_match(s));
    rules
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| {
            (ok(&rule.class, &win.class) && ok(&rule.title, &win.title)).then_some(index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_has_no_rules_or_default_layer() {
        let config = parse("# empty config\\n", &[]).unwrap();
        assert!(config.rules.is_empty());
        assert!(config.default_layer.is_none());
    }

    #[test]
    fn missing_config_is_an_error() {
        let path =
            std::env::temp_dir().join(format!("kanman-missing-config-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let Err(error) = ConfigFile::load(&path, &[]) else {
            panic!("missing config should return an error");
        };
        assert!(error.to_string().contains("kanman init"));
    }

    #[test]
    fn reload_keeps_old_config_on_invalid_file() {
        let layers = vec!["base".to_string(), "web".to_string()];
        let path =
            std::env::temp_dir().join(format!("kanman-reload-config-{}.toml", std::process::id()));
        std::fs::write(&path, "default_layer = \"base\"\n").unwrap();
        let mut file = ConfigFile::load(&path, &layers).unwrap();
        assert_eq!(file.config().default_layer.as_deref(), Some("base"));
        assert!(!file.refresh(&path).unwrap());

        std::fs::write(&path, "[[rules]]\nlayer = \"missing\"\n").unwrap();
        assert!(file.refresh(&path).is_err());
        assert_eq!(file.config().default_layer.as_deref(), Some("base"));
        assert!(!file.refresh(&path).unwrap());

        std::fs::write(&path, "default_layer = \"web\"\n").unwrap();
        assert!(file.refresh(&path).unwrap());
        assert_eq!(file.config().default_layer.as_deref(), Some("web"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn parses_key_overrides_in_dotted_and_table_forms() {
        let config = parse(
            r#"
                kanata_config = "~/.config/kanata/config.kbd"
                [[rules]]
                class = "firefox"
                keys.vim_layer = { d = "pgdn", h = "(unmod lsft left)" }
                [rules.keys.command_layer]
                w = "(unmod lctl bspc)"
            "#,
            &["vim_layer".to_owned(), "command_layer".to_owned()],
        )
        .unwrap();
        assert_eq!(config.rules[0].keys["vim_layer"]["d"], "pgdn");
        assert_eq!(
            config.rules[0].keys["command_layer"]["w"],
            "(unmod lctl bspc)"
        );
        assert!(config
            .kanata_config
            .as_ref()
            .unwrap()
            .ends_with(".config/kanata/config.kbd"));
        assert!(parse(
            r#"[[rules]]
class = "firefox"
keys.missing = { h = "left" }
"#,
            &["vim_layer".to_owned()]
        )
        .is_err());
    }

    #[test]
    fn kanata_config_is_required_only_for_key_overrides() {
        let without_keys = parse(
            r#"[[rules]]
class = "firefox"
"#,
            &[],
        )
        .unwrap();
        assert!(without_keys.kanata_config.is_none());
        assert!(parse(
            r#"[[rules]]
class = "firefox"
keys.vim = { h = "left" }
"#,
            &[],
        )
        .is_err());
    }

    #[test]
    fn composer_settings_accept_source_paste_command_and_leaders() {
        let config = parse(
            r#"kanata_config = "~/.config/kanata/config.kbd"

[composer]
source = "~/.config/kanata/composer"
paste_command = ["wl-copy", "--type", "text/plain"]
leaders = ["d scln", "S-scln"]
"#,
            &[],
        )
        .unwrap();
        assert!(config
            .composer
            .source
            .as_ref()
            .unwrap()
            .ends_with(".config/kanata/composer"));
        assert_eq!(
            config.composer.paste_command,
            ["wl-copy", "--type", "text/plain"]
        );
        assert_eq!(config.composer.leaders, ["d scln", "S-scln"]);
        let defaults = parse("kanata_config = \"config.kbd\"\n", &[]).unwrap();
        assert_eq!(defaults.composer.paste_command, ["wtype", "--"]);
        assert_eq!(defaults.composer.leaders, ["S-scln"]);
        let legacy = parse(
            "kanata_config = \"config.kbd\"\ncomposer_source = \"legacy.toml\"\n",
            &[],
        )
        .unwrap();
        assert!(legacy
            .composer
            .source
            .as_ref()
            .unwrap()
            .ends_with("legacy.toml"));
        assert!(parse(
            "kanata_config = \"config.kbd\"\ncomposer_source = \"legacy.toml\"\n[composer]\nsource = \"sources.toml\"\n",
            &[],
        )
        .is_err());
        assert!(parse("[composer]\nsource = \"sources.toml\"\n", &[]).is_err());
        assert!(parse("[composer]\npaste_command = []\n", &[]).is_err());
        assert!(parse("[composer]\nleaders = []\n", &[]).is_err());
    }

    #[test]
    fn matches_and_validates() {
        let layers = vec!["base".to_string(), "web".to_string()];
        let config = parse(
            r#"
                default_layer = "base"

                [[rules]]
                class = "fire"
                layer = "web"
                on_enter = { cmd = "notify-send focused" }
                on_leave = { virtual_key = ["browser-key", "release"] }

            "#,
            &layers,
        )
        .unwrap();
        let win = |c: &str| Window {
            class: c.into(),
            title: "x".into(),
        };
        assert_eq!(config.default_layer.as_deref(), Some("base"));
        assert_eq!(matching(&config.rules, &win("firefox")), vec![0]);
        assert_eq!(matching(&config.rules, &win("kitty")), Vec::<usize>::new());
        assert_eq!(
            config.rules[0].on_enter.as_ref().unwrap().cmd.as_deref(),
            Some("notify-send focused")
        );
        assert_eq!(
            config.rules[0]
                .on_leave
                .as_ref()
                .unwrap()
                .virtual_key
                .as_ref()
                .unwrap()
                .1,
            "release"
        );
        assert_eq!(action("TaP").unwrap(), FakeKeyActionMessage::Tap);
        for bad in [
            "[[rules]]\n",
            "default_layer = \"missing\"\n",
            "[[rules]]\nlayer = \"missing\"\n",
            "[[rules]]\nunknown = \"field\"\n",
            "[[rules]]\non_enter = {}\n",
            "[[rules]]\non_enter = { cmd = \"\" }\n",
            "[[rules]]\ncmd = \"legacy command\"\n",
            "[[rules]]\non_enter = { fake_key = [\"key\", \"tap\"] }\n",
            "[[rules]]\nset_mouse = [0, 0]\n",
        ] {
            assert!(parse(bad, &layers).is_err(), "{bad}");
        }
    }

    #[test]
    fn returns_all_overlapping_rule_matches() {
        let config = parse(
            r#"
                [[rules]]
                class = "^[Ww]aydroid$"

                [[rules]]
                class = "^[Ww]aydroid.*"

                [[rules]]
                class = "^[Ww]aydroid\\.Game$"
            "#,
            &[],
        )
        .unwrap();
        let win = |c: &str| Window {
            class: c.into(),
            title: "x".into(),
        };
        assert_eq!(matching(&config.rules, &win("Waydroid")), vec![0, 1]);
        assert_eq!(matching(&config.rules, &win("Waydroid.Game")), vec![1, 2]);
        assert_eq!(matching(&config.rules, &win("Other")), Vec::<usize>::new());
    }
}
