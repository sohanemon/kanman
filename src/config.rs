use anyhow::{bail, Context, Result};
use kanata_tcp_protocol::FakeKeyActionMessage;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;

use crate::wm::Window;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    default_layer: Option<String>,
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    class: Option<String>,
    title: Option<String>,
    layer: Option<String>,
    on_enter: Option<Actions>,
    on_leave: Option<Actions>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    pub cmd: Option<String>,
    pub fake_key: Option<(String, String)>,
}

pub struct Config {
    pub default_layer: Option<String>,
    pub rules: Vec<Rule>,
}

pub struct Rule {
    class: Option<Regex>,
    title: Option<Regex>,
    pub layer: Option<String>,
    pub on_enter: Option<Actions>,
    pub on_leave: Option<Actions>,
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
    if let Some(layer) = &raw.default_layer {
        if !layers.contains(layer) {
            bail!("default_layer '{layer}' is not defined in kanata (see --layers)");
        }
    }
    let rules = raw
        .rules
        .into_iter()
        .enumerate()
        .map(|(i, r)| rule(r, layers).with_context(|| format!("invalid config: rule #{}", i + 1)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Config {
        default_layer: raw.default_layer,
        rules,
    })
}

fn rule(r: RawRule, layers: &[String]) -> Result<Rule> {
    if r.class.is_none()
        && r.title.is_none()
        && r.layer.is_none()
        && r.on_enter.is_none()
        && r.on_leave.is_none()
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
        if !layers.contains(l) {
            bail!("layer '{l}' is not defined in kanata (see --layers)");
        }
    }
    Ok(Rule {
        class: pattern(r.class)?,
        title: pattern(r.title)?,
        layer: r.layer,
        on_enter: r.on_enter,
        on_leave: r.on_leave,
    })
}

fn validate_actions(actions: &Actions) -> Result<()> {
    if actions.cmd.is_none() && actions.fake_key.is_none() {
        bail!("action block must define cmd or fake_key");
    }
    if actions
        .cmd
        .as_ref()
        .is_some_and(|cmd| cmd.trim().is_empty())
    {
        bail!("command must not be blank");
    }
    if let Some((name, action_name)) = &actions.fake_key {
        if name.trim().is_empty() {
            bail!("fake key name must not be blank");
        }
        action(action_name)?;
    }
    Ok(())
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

/// Index of the first matching rule.
pub fn find(rules: &[Rule], win: &Window) -> Option<usize> {
    let ok = |re: &Option<Regex>, s: &str| re.as_ref().is_none_or(|re| re.is_match(s));
    rules
        .iter()
        .position(|r| ok(&r.class, &win.class) && ok(&r.title, &win.title))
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
    fn matches_and_validates() {
        let layers = vec!["base".to_string(), "web".to_string()];
        let config = parse(
            r#"
                default_layer = "base"

                [[rules]]
                class = "fire"
                layer = "web"
                on_enter = { cmd = "notify-send focused" }
                on_leave = { fake_key = ["browser-key", "release"] }

            "#,
            &layers,
        )
        .unwrap();
        let win = |c: &str| Window {
            class: c.into(),
            title: "x".into(),
        };
        assert_eq!(config.default_layer.as_deref(), Some("base"));
        assert_eq!(find(&config.rules, &win("firefox")), Some(0));
        assert_eq!(find(&config.rules, &win("kitty")), None);
        assert_eq!(
            config.rules[0].on_enter.as_ref().unwrap().cmd.as_deref(),
            Some("notify-send focused")
        );
        assert_eq!(
            config.rules[0]
                .on_leave
                .as_ref()
                .unwrap()
                .fake_key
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
            "[[rules]]\nfake_key = [\"key\", \"tap\"]\n",
            "[[rules]]\nset_mouse = [0, 0]\n",
        ] {
            assert!(parse(bad, &layers).is_err(), "{bad}");
        }
    }
}
