use anyhow::{bail, Context, Result};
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
    cmd: Option<String>,
    fake_key: Option<(String, String)>,
    set_mouse: Option<(i32, i32)>,
}

pub struct Config {
    pub default_layer: Option<String>,
    pub rules: Vec<Rule>,
}

pub struct Rule {
    class: Option<Regex>,
    title: Option<Regex>,
    pub layer: Option<String>,
    pub cmd: Option<String>,
    pub fake_key: Option<(String, String)>,
    pub set_mouse: Option<(i32, i32)>,
}

pub fn action(input: &str) -> Result<&'static str> {
    ["Press", "Release", "Tap", "Toggle"]
        .into_iter()
        .find(|a| a.eq_ignore_ascii_case(input))
        .with_context(|| format!("invalid action '{input}', use Press, Release, Tap or Toggle"))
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

fn rule(mut r: RawRule, layers: &[String]) -> Result<Rule> {
    if r.class.is_none()
        && r.title.is_none()
        && r.layer.is_none()
        && r.cmd.is_none()
        && r.fake_key.is_none()
        && r.set_mouse.is_none()
    {
        bail!("must define at least one rule field");
    }
    for value in [&r.class, &r.title, &r.layer, &r.cmd].into_iter().flatten() {
        if value.trim().is_empty() {
            bail!("string fields must not be blank");
        }
    }
    if let Some(l) = &r.layer {
        if !layers.contains(l) {
            bail!("layer '{l}' is not defined in kanata (see --layers)");
        }
    }
    if let Some((name, a)) = &mut r.fake_key {
        if name.trim().is_empty() {
            bail!("fake key name must not be blank");
        }
        *a = action(a)?.to_owned();
    }
    Ok(Rule {
        class: pattern(r.class)?,
        title: pattern(r.title)?,
        layer: r.layer,
        cmd: r.cmd,
        fake_key: r.fake_key,
        set_mouse: r.set_mouse,
    })
}

pub fn load(path: &Path, layers: &[String]) -> Result<Config> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "config {} does not exist; run `kanman init` to create a starter config",
                path.display()
            );
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read config {}", path.display()));
        }
    };
    parse(&text, layers)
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
        let Err(error) = load(&path, &[]) else {
            panic!("missing config should return an error");
        };
        assert!(error.to_string().contains("kanman init"));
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
                cmd = "notify-send focused"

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
        for bad in [
            "[[rules]]\n",
            "default_layer = \"missing\"\n",
            "[[rules]]\nlayer = \"missing\"\n",
            "[[rules]]\nunknown = \"field\"\n",
            "[[rules]]\ncmd = \"\"\n",
        ] {
            assert!(parse(bad, &layers).is_err(), "{bad}");
        }
    }
}
