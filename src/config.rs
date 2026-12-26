use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::path::Path;

use crate::wm::Window;

/// Accept a string, or false/null to disable the key.
fn optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum V {
        Text(String),
        Flag(bool),
    }
    match Option::<V>::deserialize(d)? {
        None | Some(V::Flag(false)) => Ok(None),
        Some(V::Text(s)) if !s.trim().is_empty() => Ok(Some(s)),
        _ => Err(serde::de::Error::custom("expected a non-empty string, false or null")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    #[serde(default, deserialize_with = "optional")]
    class: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    title: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    layer: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    cmd: Option<String>,
    fake_key: Option<(String, String)>,
    set_mouse: Option<(i32, i32)>,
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

pub fn parse(text: &str, layers: &[String]) -> Result<Vec<Rule>> {
    let raw: Vec<serde_json::Value> = serde_json::from_str(text).context("expected a JSON array")?;
    raw.into_iter()
        .enumerate()
        .map(|(i, v)| {
            rule(v, layers).with_context(|| format!("invalid config: rule #{}", i + 1))
        })
        .collect()
}

fn rule(v: serde_json::Value, layers: &[String]) -> Result<Rule> {
    if !v.as_object().is_some_and(|o| !o.is_empty()) {
        bail!("must be a non-empty JSON object");
    }
    let mut r: RawRule = serde_json::from_value(v)?;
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

pub fn load(path: &Path, layers: &[String]) -> Result<Vec<Rule>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read config {}", path.display()))?;
    parse(&text, layers)
}

/// Index of the first matching rule.
pub fn find(rules: &[Rule], win: &Window) -> Option<usize> {
    let ok = |re: &Option<Regex>, s: &str| re.as_ref().map_or(true, |re| re.is_match(s));
    rules.iter().position(|r| ok(&r.class, &win.class) && ok(&r.title, &win.title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_and_validates() {
        let layers = vec!["base".to_string(), "web".to_string()];
        let rules = parse(
            r#"[{"class":"fire","layer":"web","cmd":false},{"class":"*","layer":"base"}]"#,
            &layers,
        )
        .unwrap();
        let win = |c: &str| Window { class: c.into(), title: "x".into() };
        assert_eq!(find(&rules, &win("firefox")), Some(0));
        assert_eq!(find(&rules, &win("kitty")), Some(1));
        for bad in [r#"[{}]"#, r#"[{"layer":"nope"}]"#, r#"[{"foo":1}]"#, r#"[{"cmd":""}]"#] {
            assert!(parse(bad, &layers).is_err(), "{bad}");
        }
    }
}
