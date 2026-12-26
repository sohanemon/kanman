use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Overrides = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Clone, Debug)]
struct Expr {
    start: usize,
    end: usize,
    kind: ExprKind,
}

#[derive(Clone, Debug)]
enum ExprKind {
    Atom,
    List(Vec<Expr>),
    String,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            bytes: source.as_bytes(),
            pos: 0,
        }
    }

    fn trivia(&mut self) -> Result<()> {
        loop {
            while self
                .bytes
                .get(self.pos)
                .is_some_and(u8::is_ascii_whitespace)
            {
                self.pos += 1;
            }
            if self.bytes.get(self.pos..self.pos + 2) == Some(b";;") {
                while self.bytes.get(self.pos).is_some_and(|byte| *byte != b'\n') {
                    self.pos += 1;
                }
                continue;
            }
            if self.bytes.get(self.pos..self.pos + 2) == Some(b"#|") {
                self.pos += 2;
                let mut depth = 1usize;
                while depth > 0 {
                    match self.bytes.get(self.pos..self.pos + 2) {
                        Some(b"#|") => {
                            depth += 1;
                            self.pos += 2;
                        }
                        Some(b"|#") => {
                            depth -= 1;
                            self.pos += 2;
                        }
                        Some(_) => self.pos += 1,
                        None => bail!("unterminated Kanata block comment"),
                    }
                }
                continue;
            }
            return Ok(());
        }
    }

    fn expr(&mut self) -> Result<Expr> {
        self.trivia()?;
        let start = self.pos;
        match self.bytes.get(self.pos) {
            Some(b'(') => {
                self.pos += 1;
                let mut children = Vec::new();
                loop {
                    self.trivia()?;
                    match self.bytes.get(self.pos) {
                        Some(b')') => {
                            self.pos += 1;
                            return Ok(Expr {
                                start,
                                end: self.pos,
                                kind: ExprKind::List(children),
                            });
                        }
                        None => bail!("unclosed Kanata list at byte {start}"),
                        _ => children.push(self.expr()?),
                    }
                }
            }
            Some(b')') => bail!("unexpected ')' at byte {start}"),
            Some(b'"') => self.string(start, 1),
            Some(b'r') if self.raw_string_hashes().is_some() => {
                let hashes = self.raw_string_hashes().unwrap();
                self.string(start, hashes + 2)
            }
            Some(_) => {
                while let Some(byte) = self.bytes.get(self.pos) {
                    if byte.is_ascii_whitespace()
                        || matches!(byte, b'(' | b')')
                        || self.bytes.get(self.pos..self.pos + 2) == Some(b";;")
                        || self.bytes.get(self.pos..self.pos + 2) == Some(b"#|")
                    {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    bail!("unexpected character at byte {start}");
                }
                Ok(Expr {
                    start,
                    end: self.pos,
                    kind: ExprKind::Atom,
                })
            }
            None => bail!("expected Kanata expression at end of file"),
        }
    }

    fn raw_string_hashes(&self) -> Option<usize> {
        if self.bytes.get(self.pos) != Some(&b'r') {
            return None;
        }
        let mut cursor = self.pos + 1;
        while self.bytes.get(cursor) == Some(&b'#') {
            cursor += 1;
        }
        (self.bytes.get(cursor) == Some(&b'"')).then_some(cursor - self.pos - 1)
    }

    fn string(&mut self, start: usize, prefix_len: usize) -> Result<Expr> {
        if prefix_len == 1 {
            self.pos += 1;
            let mut escaped = false;
            while let Some(byte) = self.bytes.get(self.pos) {
                self.pos += 1;
                if escaped {
                    escaped = false;
                } else if *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    return Ok(Expr {
                        start,
                        end: self.pos,
                        kind: ExprKind::String,
                    });
                }
            }
            bail!("unterminated Kanata string at byte {start}");
        }

        self.pos += prefix_len;
        let hashes = prefix_len - 2;
        loop {
            match self.bytes.get(self.pos) {
                None => bail!("unterminated Kanata raw string at byte {start}"),
                Some(b'"') => {
                    let end = self.pos + 1 + hashes;
                    if self.bytes.get(self.pos + 1..end).is_some_and(|tail| {
                        tail.len() == hashes && tail.iter().all(|byte| *byte == b'#')
                    }) {
                        self.pos = end;
                        return Ok(Expr {
                            start,
                            end: self.pos,
                            kind: ExprKind::String,
                        });
                    }
                    self.pos += 1;
                }
                Some(_) => self.pos += 1,
            }
        }
    }
}

fn parse_all(source: &str) -> Result<Vec<Expr>> {
    let mut parser = Parser::new(source);
    let mut expressions = Vec::new();
    loop {
        parser.trivia()?;
        if parser.pos == parser.bytes.len() {
            return Ok(expressions);
        }
        expressions.push(parser.expr()?);
    }
}

fn children(expr: &Expr) -> Option<&[Expr]> {
    match &expr.kind {
        ExprKind::List(children) => Some(children),
        _ => None,
    }
}

fn value<'a>(source: &'a str, expr: &Expr) -> Option<&'a str> {
    match &expr.kind {
        ExprKind::Atom => Some(&source[expr.start..expr.end]),
        ExprKind::String => source[expr.start..expr.end]
            .strip_prefix('"')?
            .strip_suffix('"'),
        ExprKind::List(_) => None,
    }
}

fn key_atom(key: &str) -> Result<&str> {
    if key.is_empty()
        || key
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || matches!(byte, b'(' | b')' | b'"'))
        || key.contains("#|")
    {
        bail!("key '{key}' cannot be represented as a Kanata deflayermap key");
    }
    Ok(key)
}

fn validate_action(action: &str) -> Result<()> {
    if action.trim().is_empty() {
        bail!("Kanata action must not be blank");
    }
    let expressions = parse_all(action).context("invalid Kanata action")?;
    if expressions.len() != 1 {
        bail!("Kanata action must be exactly one expression");
    }
    Ok(())
}

pub fn render(source: &str, overrides: &Overrides) -> Result<String> {
    if overrides.is_empty() {
        return Ok(source.to_owned());
    }
    let forms = parse_all(source).context("cannot parse main Kanata config")?;
    let mut maps: BTreeMap<String, &Expr> = BTreeMap::new();
    for form in &forms {
        let Some(parts) = children(form) else {
            continue;
        };
        if parts.first().and_then(|part| value(source, part)) != Some("deflayermap") {
            continue;
        }
        let Some(layer_parts) = parts.get(1).and_then(children) else {
            continue;
        };
        if let Some(layer) = layer_parts.first().and_then(|part| value(source, part)) {
            if maps.insert(layer.to_owned(), form).is_some() {
                bail!("layer '{layer}' has multiple deflayermap blocks in the main file");
            }
        }
    }

    let mut edits = Vec::new();
    for (layer, keys) in overrides {
        let form = maps.get(layer).ok_or_else(|| {
            anyhow::anyhow!(
                "layer '{layer}' has no deflayermap in the main Kanata file; included files are not supported"
            )
        })?;
        let parts = children(form).expect("deflayermap is a list");
        let mut existing = BTreeMap::new();
        let entries = &parts[2..];
        if !entries.len().is_multiple_of(2) {
            bail!("deflayermap '{layer}' has an unmatched key/action entry");
        }
        for index in (0..entries.len()).step_by(2) {
            let key = value(source, &entries[index])
                .context("deflayermap keys must be Kanata key names")?;
            if existing
                .insert(key.to_owned(), &entries[index + 1])
                .is_some()
            {
                bail!("key '{key}' appears multiple times in deflayermap '{layer}'");
            }
        }

        let mut additions = Vec::new();
        for (key, action) in keys {
            key_atom(key)?;
            validate_action(action).with_context(|| format!("invalid action for {layer}.{key}"))?;
            if let Some(existing_action) = existing.get(key) {
                edits.push((existing_action.start, existing_action.end, action.clone()));
            } else {
                additions.push(format!("{key} {action}"));
            }
        }
        if !additions.is_empty() {
            edits.push((
                form.end - 1,
                form.end - 1,
                format!("\n  {}\n", additions.join("\n  ")),
            ));
        }
    }

    edits.sort_by_key(|(start, _, _)| *start);
    let mut output = source.to_owned();
    for (start, end, replacement) in edits.into_iter().rev() {
        output.replace_range(start..end, &replacement);
    }
    Ok(output)
}

pub fn generated_path(source: &Path) -> PathBuf {
    source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("kanman.generated.kbd")
}

pub struct GeneratedConfig {
    source_path: PathBuf,
    source_text: String,
    generated_path: PathBuf,
    generated_text: Option<String>,
    active_overrides: Overrides,
    reload_file_active: bool,
    initialized: bool,
}

impl GeneratedConfig {
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    pub fn open(source_path: &Path) -> Result<Self> {
        let source_text = std::fs::read_to_string(source_path)
            .with_context(|| format!("cannot read Kanata config {}", source_path.display()))?;
        let generated_path = generated_path(source_path);
        let generated_text = match std::fs::read_to_string(&generated_path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "cannot read generated Kanata config {}",
                        generated_path.display()
                    )
                });
            }
        };
        Ok(Self {
            source_path: source_path.to_owned(),
            source_text,
            generated_path,
            generated_text,
            active_overrides: Overrides::new(),
            reload_file_active: false,
            initialized: false,
        })
    }

    pub fn apply(
        &mut self,
        source_path: &Path,
        overrides: &Overrides,
        force: bool,
        reload: impl FnOnce(bool, &Path) -> Result<()>,
    ) -> Result<bool> {
        let source_text = std::fs::read_to_string(source_path)
            .with_context(|| format!("cannot read Kanata config {}", source_path.display()))?;
        let path_changed = source_path != self.source_path;
        let force = force || !self.initialized;
        let content_changed = source_text != self.source_text;
        let overrides_changed = overrides != &self.active_overrides;
        if !force && !path_changed && !content_changed && !overrides_changed {
            return Ok(false);
        }
        let next_generated_path = generated_path(source_path);
        let candidate = render(&source_text, overrides)?;
        let backup = if next_generated_path == self.generated_path {
            self.generated_text.clone()
        } else {
            match std::fs::read_to_string(&next_generated_path) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "cannot read generated Kanata config {}",
                            next_generated_path.display()
                        )
                    });
                }
            }
        };
        write_atomic(&next_generated_path, &candidate)?;
        let use_file_reload = force || path_changed || !self.reload_file_active;
        if let Err(error) = reload(use_file_reload, &next_generated_path) {
            let rollback = match backup {
                Some(previous) => write_atomic(&next_generated_path, &previous),
                None => match std::fs::remove_file(&next_generated_path) {
                    Ok(()) => Ok(()),
                    Err(remove_error) if remove_error.kind() == std::io::ErrorKind::NotFound => {
                        Ok(())
                    }
                    Err(remove_error) => Err(remove_error.into()),
                },
            };
            if let Err(rollback_error) = rollback {
                return Err(error).context(format!(
                    "reload failed and generated config rollback also failed: {rollback_error:#}"
                ));
            }
            return Err(error).context("kanata rejected generated config; restored previous file");
        }
        self.source_path = source_path.to_owned();
        self.source_text = source_text;
        self.generated_path = next_generated_path;
        self.generated_text = Some(candidate);
        self.active_overrides = overrides.clone();
        self.reload_file_active = true;
        self.initialized = true;
        Ok(true)
    }
}

pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .context("generated Kanata path has no file name")?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    std::fs::write(&temp, contents)
        .with_context(|| format!("cannot write temporary generated config {}", temp.display()))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error)
            .with_context(|| format!("cannot replace generated config {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overrides(layer: &str, pairs: &[(&str, &str)]) -> Overrides {
        BTreeMap::from([(
            layer.to_owned(),
            pairs
                .iter()
                .map(|(key, action)| ((*key).to_owned(), (*action).to_owned()))
                .collect(),
        )])
    }

    #[test]
    fn replaces_actions_without_touching_comments_or_nested_actions() {
        let source = r#"(deflayermap (vim_layer)
  ;; key comment stays
  d (fork left (unmod lsft left) (lalt ralt))
  #| block comment |# h (unmod lctl h)
  [ home
)
"#;
        let result = render(
            source,
            &overrides("vim_layer", &[("d", "pgdn"), ("h", "(unmod lsft left)")]),
        )
        .unwrap();
        assert!(result.contains(";; key comment stays\n  d pgdn"));
        assert!(result.contains("h (unmod lsft left)"));
        assert!(result.contains("[ home"));
    }

    #[test]
    fn adds_missing_keys_and_keeps_raw_strings_and_comments_parseable() {
        let source = r#"(deflayermap (alt_layer)
  [ left
  ;; line comment
  #| outer #| nested |# block |#
)
"#;
        let result = render(source, &overrides("alt_layer", &[("w", "@left_monitor")])).unwrap();
        assert!(result.contains("[ left"));
        assert!(result.contains("#| outer #| nested |# block |#"));
        assert!(result.contains("w @left_monitor"));
        assert!(parse_all(r##"(x r#"raw (text)"#)"##).is_ok());
    }

    #[test]
    fn rejects_unknown_or_ambiguous_layers_and_bad_actions() {
        let source = "(deflayermap (base) a b)\n";
        assert!(render(source, &overrides("missing", &[("a", "c")])).is_err());
        assert!(render(source, &overrides("base", &[("a", "(broken")])).is_err());
        assert!(render(
            "(deflayermap (base) a b)\n(deflayermap (base) c d)",
            &overrides("base", &[("a", "c")])
        )
        .is_err());
    }

    #[test]
    fn generated_config_reloads_only_when_source_or_effective_overrides_change() {
        let dir = std::env::temp_dir().join(format!("kanman-kbd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        let mut generated = GeneratedConfig::open(&source_path).unwrap();
        let mut startup_used_file_reload = false;
        assert!(generated
            .apply(&source_path, &Overrides::new(), true, |file_reload, _| {
                startup_used_file_reload = file_reload;
                Ok(())
            })
            .unwrap());
        assert!(startup_used_file_reload);
        assert!(!generated
            .apply(&source_path, &Overrides::new(), false, |_, _| {
                panic!("unchanged effective config must not reload")
            })
            .unwrap());
        let changed = overrides("base", &[("a", "c")]);
        let mut calls = Vec::new();
        assert!(generated
            .apply(&source_path, &changed, false, |file_reload, path| {
                calls.push((file_reload, path.to_owned()));
                Ok(())
            })
            .unwrap());
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].0);
        assert!(std::fs::read_to_string(generated_path(&source_path))
            .unwrap()
            .contains("a c"));
        assert!(!generated
            .apply(&source_path, &changed, false, |_, _| {
                panic!("unchanged effective config must not reload")
            })
            .unwrap());
        std::fs::write(&source_path, "; source changed\n(deflayermap (base) a b)\n").unwrap();
        let mut source_reload = false;
        assert!(generated
            .apply(&source_path, &changed, false, |file_reload, _| {
                source_reload = !file_reload;
                Ok(())
            })
            .unwrap());
        assert!(source_reload);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn newly_opened_manager_reloads_the_baseline_config() {
        let dir = std::env::temp_dir().join(format!("kanman-kbd-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        let generated = generated_path(&source_path);
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        std::fs::write(&generated, "stale override\\n").unwrap();
        let mut manager = GeneratedConfig::open(&source_path).unwrap();
        let mut used_file_reload = false;
        assert!(manager
            .apply(&source_path, &Overrides::new(), false, |file_reload, _| {
                used_file_reload = file_reload;
                Ok(())
            })
            .unwrap());
        assert!(used_file_reload);
        assert_eq!(
            std::fs::read_to_string(&generated).unwrap(),
            "(deflayermap (base) a b)\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_reload_restores_file_and_retries_with_reload_file() {
        let dir = std::env::temp_dir().join(format!("kanman-kbd-retry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        let generated = generated_path(&source_path);
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        std::fs::write(&generated, "previous config\n").unwrap();
        let mut manager = GeneratedConfig::open(&source_path).unwrap();
        let changed = overrides("base", &[("a", "c")]);
        assert!(manager
            .apply(&source_path, &changed, true, |_, _| {
                anyhow::bail!("reload rejected")
            })
            .is_err());
        assert_eq!(
            std::fs::read_to_string(&generated).unwrap(),
            "previous config\n"
        );
        let mut used_file_reload = false;
        manager
            .apply(&source_path, &changed, false, |file_reload, _| {
                used_file_reload = file_reload;
                Ok(())
            })
            .unwrap();
        assert!(used_file_reload);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_overrides_returns_exact_source() {
        let source = "; untouched\n(deflayer base a b)\n";
        assert_eq!(render(source, &Overrides::new()).unwrap(), source);
    }

    #[test]
    fn generated_config_passes_real_kanata_check_when_available() {
        let source = r#"(defcfg process-unmapped-keys yes)
(defsrc a b d h)
(deflayer base a b d h)
(deflayermap (vim) h left d right [ left ; left)
"#;
        let output = render(
            source,
            &overrides(
                "vim",
                &[
                    ("d", "pgdn"),
                    ("h", "(unmod lsft left)"),
                    ("[", "home"),
                    (";", "home"),
                ],
            ),
        )
        .unwrap();
        let path =
            std::env::temp_dir().join(format!("kanman-generated-check-{}.kbd", std::process::id()));
        std::fs::write(&path, output).unwrap();
        let checked = std::process::Command::new("kanata")
            .args(["--check", "--cfg"])
            .arg(&path)
            .output();
        let _ = std::fs::remove_file(&path);
        let Ok(checked) = checked else {
            return;
        };
        assert!(
            checked.status.success(),
            "kanata --check rejected generated config: {}",
            String::from_utf8_lossy(&checked.stderr)
        );
    }
}
