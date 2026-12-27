use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

fn include_path(source: &str, form: &Expr, root_path: &Path) -> Result<Option<PathBuf>> {
    let Some(parts) = children(form) else {
        return Ok(None);
    };
    if parts.first().and_then(|part| value(source, part)) != Some("include") {
        return Ok(None);
    }
    if parts.len() != 2 {
        bail!("each top-level include must contain exactly one file path");
    }
    let path = value(source, &parts[1]).context("include path must be an atom or string")?;
    let path = Path::new(path);
    Ok(Some(if path.is_absolute() {
        path.to_owned()
    } else {
        crate::config::parent_or_current(root_path).join(path)
    }))
}

fn include_form(path: &Path) -> Result<String> {
    let path = path
        .to_str()
        .context("included Kanata config path is not valid UTF-8")?;
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("(include \"{escaped}\")"))
}

fn map_names(source: &str, label: &str) -> Result<BTreeMap<String, Expr>> {
    let forms = parse_all(source).with_context(|| format!("cannot parse Kanata config {label}"))?;
    let mut maps = BTreeMap::new();
    for form in forms {
        let Some(parts) = children(&form) else {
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
                bail!("layer '{layer}' has multiple deflayermap blocks in {label}");
            }
        }
    }
    Ok(maps)
}

fn apply_edits(source: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|(start, _, _)| *start);
    let mut output = source.to_owned();
    for (start, end, replacement) in edits.into_iter().rev() {
        output.replace_range(start..end, &replacement);
    }
    output
}

fn patch_source(source: &str, overrides: &Overrides, label: &str) -> Result<String> {
    if overrides.is_empty() {
        return Ok(source.to_owned());
    }
    let maps = map_names(source, label)?;
    let mut edits = Vec::new();
    for (layer, keys) in overrides {
        let form = maps
            .get(layer)
            .ok_or_else(|| anyhow::anyhow!("layer '{layer}' has no deflayermap in {label}"))?;
        let parts = children(form).expect("deflayermap is a list");
        let mut existing = BTreeMap::new();
        let entries = &parts[2..];
        if !entries.len().is_multiple_of(2) {
            bail!("deflayermap '{layer}' has an unmatched key/action entry in {label}");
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
    Ok(apply_edits(source, edits))
}

fn rewrite_includes(source: &str, replacements: &BTreeMap<usize, String>) -> Result<String> {
    let forms = parse_all(source).context("cannot parse main Kanata config")?;
    let mut edits = Vec::new();
    for form in &forms {
        if replacements.contains_key(&form.start) {
            edits.push((form.start, form.end, replacements[&form.start].clone()));
        }
    }
    Ok(apply_edits(source, edits))
}

#[derive(Debug)]
pub struct RenderedConfig {
    pub root: String,
    pub includes: Vec<(String, String)>,
    pub source_files: BTreeMap<PathBuf, String>,
    pub include_dir: Option<PathBuf>,
}

pub fn render_project(
    source_path: &Path,
    overrides: &Overrides,
    include_dir_name: &str,
) -> Result<RenderedConfig> {
    render_project_with_composer(source_path, overrides, include_dir_name, false)
}

pub fn render_project_with_composer(
    source_path: &Path,
    overrides: &Overrides,
    include_dir_name: &str,
    include_composer: bool,
) -> Result<RenderedConfig> {
    let root_source = std::fs::read_to_string(source_path)
        .with_context(|| format!("cannot read Kanata config {}", source_path.display()))?;
    let root_forms = parse_all(&root_source).context("cannot parse main Kanata config")?;
    let mut source_files = BTreeMap::from([(source_path.to_owned(), root_source.clone())]);
    let mut include_files: Vec<(usize, PathBuf, String)> = Vec::new();
    let mut replacements = BTreeMap::new();
    let mut seen_paths = std::collections::BTreeSet::new();
    let config_dir = crate::config::parent_or_current(source_path);
    let legacy_composer_index = config_dir.join("composer/index.kbd");
    let legacy_composer_output = config_dir.join("composer/generated.kbd");
    let mut has_composer_include = false;

    for form in &root_forms {
        let Some(include_path) = include_path(&root_source, form, source_path)? else {
            continue;
        };
        if include_path == legacy_composer_index && !include_path.exists() {
            replacements.insert(form.start, String::new());
            continue;
        }
        if include_path == legacy_composer_output {
            has_composer_include = true;
            replacements.insert(form.start, "(include \"composer.gen.kbd\")".to_owned());
            continue;
        }
        if !include_path.exists() {
            continue;
        }
        let canonical = include_path.canonicalize().with_context(|| {
            format!(
                "cannot resolve included Kanata config {}",
                include_path.display()
            )
        })?;
        if !seen_paths.insert(canonical.clone()) {
            bail!(
                "Kanata config {} is included more than once",
                canonical.display()
            );
        }
        let text = std::fs::read_to_string(&canonical).with_context(|| {
            format!("cannot read included Kanata config {}", canonical.display())
        })?;
        let included_forms = parse_all(&text).with_context(|| {
            format!(
                "cannot parse included Kanata config {}",
                canonical.display()
            )
        })?;
        if included_forms.iter().any(|included_form| {
            children(included_form)
                .and_then(|parts| parts.first())
                .and_then(|first| value(&text, first))
                == Some("include")
        }) {
            bail!("nested includes are not supported: {}", canonical.display());
        }
        include_files.push((form.start, canonical.clone(), text.clone()));
        source_files.insert(canonical, text);
    }

    let mut layer_owners = BTreeMap::new();
    let mut all_sources = vec![(source_path.to_owned(), root_source.clone())];
    all_sources.extend(
        include_files
            .iter()
            .map(|(_, path, text)| (path.clone(), text.clone())),
    );
    for (index, (path, text)) in all_sources.iter().enumerate() {
        for layer in map_names(text, &path.display().to_string())?.into_keys() {
            if let Some(previous) = layer_owners.insert(layer.clone(), index) {
                bail!(
                    "layer '{layer}' has deflayermap blocks in both {} and {}",
                    all_sources[previous].0.display(),
                    path.display()
                );
            }
        }
    }

    let mut overrides_by_file = vec![Overrides::new(); all_sources.len()];
    for (layer, keys) in overrides {
        let owner = layer_owners.get(layer).ok_or_else(|| {
            anyhow::anyhow!("layer '{layer}' has no deflayermap in the main file or included files")
        })?;
        overrides_by_file[*owner].insert(layer.clone(), keys.clone());
    }

    let mut output_includes = Vec::new();
    for (index, (form_start, path, text)) in include_files.into_iter().enumerate() {
        let file_overrides = &overrides_by_file[index + 1];
        if file_overrides.is_empty() {
            replacements.insert(form_start, include_form(&path)?);
            continue;
        }
        let patched = patch_source(
            &text,
            file_overrides,
            &format!("included Kanata file {}", path.display()),
        )?;
        let output_name = format!("include-{}.kbd", output_includes.len());
        let replacement_path = format!("{include_dir_name}/{output_name}");
        replacements.insert(form_start, format!("(include \"{replacement_path}\")"));
        output_includes.push((output_name, patched));
    }
    let mut rewritten_root = rewrite_includes(&root_source, &replacements)?;
    if include_composer && !has_composer_include {
        if !rewritten_root.ends_with('\n') {
            rewritten_root.push('\n');
        }
        rewritten_root.push_str("(include \"composer.gen.kbd\")\n");
    }
    let root = patch_source(
        &rewritten_root,
        &overrides_by_file[0],
        &format!("main Kanata file {}", source_path.display()),
    )?;
    let include_dir =
        (!output_includes.is_empty()).then(|| generated_dir(source_path).join(include_dir_name));
    Ok(RenderedConfig {
        root,
        includes: output_includes,
        source_files,
        include_dir,
    })
}

pub fn included_paths(source_path: &Path) -> Result<Vec<PathBuf>> {
    let source = std::fs::read_to_string(source_path)
        .with_context(|| format!("cannot read Kanata config {}", source_path.display()))?;
    let forms = parse_all(&source).context("cannot parse main Kanata config")?;
    let mut paths = Vec::new();
    for form in &forms {
        if let Some(path) = include_path(&source, form, source_path)? {
            paths.push(path);
        }
    }
    Ok(paths)
}

#[cfg(test)]
fn render(source: &str, overrides: &Overrides) -> Result<String> {
    patch_source(source, overrides, "main Kanata file")
}

fn generated_dir(source: &Path) -> PathBuf {
    crate::config::parent_or_current(source).join(".kanman")
}

pub fn generated_file(source: &Path, name: &str) -> PathBuf {
    generated_dir(source).join(name)
}

pub fn generated_path(source: &Path) -> PathBuf {
    generated_file(source, "kanman.gen.kbd")
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
const GENERATED_INCLUDE_PREFIX: &str = ".kanman-generated-includes-";
const GENERATED_INCLUDE_MARKER: &str = ".kanman-generated";
const GENERATED_INCLUDE_MARKER_CONTENT: &str = "kanman generated includes v1\n";

pub fn next_include_dir_name() -> String {
    let sequence = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    format!(
        "{GENERATED_INCLUDE_PREFIX}{}-{sequence}",
        std::process::id()
    )
}

pub fn write_project(path: &Path, rendered: &RenderedConfig) -> Result<Option<PathBuf>> {
    let mut sidecar_dir = None;
    if let Some(include_dir) = &rendered.include_dir {
        let parent = include_dir
            .parent()
            .context("include directory has no parent")?;
        let directory_name = include_dir
            .file_name()
            .context("include directory has no name")?;
        let temp_dir = parent.join(format!(".{}.tmp", directory_name.to_string_lossy()));
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "cannot create generated include directory {}",
                parent.display()
            )
        })?;
        std::fs::create_dir(&temp_dir).with_context(|| {
            format!(
                "cannot create temporary generated include directory {}",
                temp_dir.display()
            )
        })?;
        let result = (|| -> Result<()> {
            std::fs::write(
                temp_dir.join(GENERATED_INCLUDE_MARKER),
                GENERATED_INCLUDE_MARKER_CONTENT,
            )?;
            for (name, contents) in &rendered.includes {
                let output = temp_dir.join(name);
                std::fs::write(&output, contents).with_context(|| {
                    format!("cannot write generated include {}", output.display())
                })?;
            }
            std::fs::rename(&temp_dir, include_dir).with_context(|| {
                format!(
                    "cannot install generated include directory {}",
                    include_dir.display()
                )
            })?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = std::fs::remove_dir_all(&temp_dir);
            return Err(error);
        }
        sidecar_dir = Some(include_dir.clone());
    }
    if let Err(error) = write_atomic(path, &rendered.root) {
        if let Some(include_dir) = &sidecar_dir {
            let _ = std::fs::remove_dir_all(include_dir);
        }
        return Err(error);
    }
    Ok(sidecar_dir)
}

pub fn sidecar_dir(path: &Path, contents: &str) -> Option<PathBuf> {
    let forms = parse_all(contents).ok()?;
    let parent = crate::config::parent_or_current(path);
    forms.iter().find_map(|form| {
        let include = include_path(contents, form, path).ok().flatten()?;
        let dir = include.parent()?;
        let name = dir.file_name()?.to_str()?;
        (dir.parent() == Some(parent)
            && name.starts_with(GENERATED_INCLUDE_PREFIX)
            && is_generated_include_dir(dir))
        .then(|| dir.to_owned())
    })
}

fn is_generated_include_dir(path: &Path) -> bool {
    std::fs::read_to_string(path.join(GENERATED_INCLUDE_MARKER))
        .is_ok_and(|contents| contents == GENERATED_INCLUDE_MARKER_CONTENT)
}

pub fn cleanup_stale_sidecars(generated_path: &Path, keep: Option<&Path>) -> Result<()> {
    let parent = crate::config::parent_or_current(generated_path);
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "cannot read generated config directory {}",
                    parent.display()
                )
            });
        }
    };
    for entry in entries {
        let entry = entry.with_context(|| {
            format!(
                "cannot read generated config directory entry in {}",
                parent.display()
            )
        })?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with(GENERATED_INCLUDE_PREFIX)
            || keep == Some(path.as_path())
            || !is_generated_include_dir(&path)
        {
            continue;
        }
        cleanup_sidecar(&path)?;
    }
    Ok(())
}

pub fn cleanup_sidecar(path: &Path) -> Result<()> {
    if !is_generated_include_dir(path) {
        return Ok(());
    }
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| {
            format!(
                "cannot remove generated include directory {}",
                path.display()
            )
        }),
    }
}

pub struct GeneratedConfig {
    source_path: PathBuf,
    source_files: BTreeMap<PathBuf, String>,
    generated_path: PathBuf,
    generated_text: Option<String>,
    active_include_dir: Option<PathBuf>,
    active_overrides: Overrides,
    include_composer: bool,
    reload_file_active: bool,
    initialized: bool,
}

impl GeneratedConfig {
    pub fn open(source_path: &Path, include_composer: bool) -> Result<Self> {
        let source_files = render_project_with_composer(
            source_path,
            &Overrides::new(),
            &next_include_dir_name(),
            include_composer,
        )?
        .source_files;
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
        let active_include_dir = generated_text
            .as_deref()
            .and_then(|text| sidecar_dir(&generated_path, text));
        Ok(Self {
            source_path: source_path.to_owned(),
            source_files,
            generated_path,
            generated_text,
            active_include_dir,
            active_overrides: Overrides::new(),
            include_composer,
            reload_file_active: false,
            initialized: false,
        })
    }

    pub fn apply(
        &mut self,
        source_path: &Path,
        overrides: &Overrides,
        include_composer: bool,
        force: bool,
        reload: impl FnOnce(bool, &Path) -> Result<()>,
    ) -> Result<bool> {
        let include_dir_name = next_include_dir_name();
        let rendered = render_project_with_composer(
            source_path,
            overrides,
            &include_dir_name,
            include_composer,
        )?;
        let path_changed = source_path != self.source_path;
        let force = force || !self.initialized;
        let content_changed = rendered.source_files != self.source_files;
        let overrides_changed = overrides != &self.active_overrides;
        let composer_include_changed = include_composer != self.include_composer;
        if !force
            && !path_changed
            && !content_changed
            && !overrides_changed
            && !composer_include_changed
        {
            return Ok(false);
        }
        let next_generated_path = generated_path(source_path);
        let candidate = rendered.root.clone();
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
        let new_include_dir = write_project(&next_generated_path, &rendered)?;
        let use_file_reload = force || path_changed || !self.reload_file_active;
        if let Err(error) = reload(use_file_reload, &next_generated_path) {
            let rollback = match &backup {
                Some(previous) => write_atomic(&next_generated_path, previous),
                None => match std::fs::remove_file(&next_generated_path) {
                    Ok(()) => Ok(()),
                    Err(remove_error) if remove_error.kind() == std::io::ErrorKind::NotFound => {
                        Ok(())
                    }
                    Err(remove_error) => Err(remove_error.into()),
                },
            };
            if let Some(include_dir) = &new_include_dir {
                let _ = cleanup_sidecar(include_dir);
            }
            if let Err(rollback_error) = rollback {
                return Err(error).context(format!(
                    "reload failed and generated config rollback also failed: {rollback_error:#}"
                ));
            }
            return Err(error).context("kanata rejected generated config; restored previous file");
        }
        if let Some(include_dir) = self.active_include_dir.as_deref() {
            if Some(include_dir) != new_include_dir.as_deref() {
                if let Err(error) = cleanup_sidecar(include_dir) {
                    log::warn!("{error:#}");
                }
            }
        }
        if let Err(error) = cleanup_stale_sidecars(&next_generated_path, new_include_dir.as_deref())
        {
            log::warn!("{error:#}");
        }
        if self.generated_path != next_generated_path {
            if let Err(error) = cleanup_stale_sidecars(&self.generated_path, None) {
                log::warn!("{error:#}");
            }
        }
        self.source_path = source_path.to_owned();
        self.source_files = rendered.source_files;
        self.generated_path = next_generated_path;
        self.generated_text = Some(candidate);
        self.active_include_dir = new_include_dir;
        self.active_overrides = overrides.clone();
        self.include_composer = include_composer;
        self.reload_file_active = true;
        self.initialized = true;
        Ok(true)
    }
}

pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    let parent = crate::config::parent_or_current(path);
    std::fs::create_dir_all(parent).with_context(|| {
        format!(
            "cannot create generated file directory {}",
            parent.display()
        )
    })?;
    let file_name = path
        .file_name()
        .context("generated file path has no file name")?;
    let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(
        ".{}.{}.{sequence}.tmp",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .with_context(|| format!("cannot create generated temp file {}", temp.display()))?;
        file.write_all(contents.as_ref())
            .with_context(|| format!("cannot write generated temp file {}", temp.display()))?;
        file.sync_all()
            .with_context(|| format!("cannot sync generated temp file {}", temp.display()))?;
        std::fs::rename(&temp, path)
            .with_context(|| format!("cannot replace generated file {}", path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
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
    fn included_layer_is_patched_without_modifying_source_files() {
        let dir = std::env::temp_dir().join(format!("kanman-include-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        let included_path = dir.join("layers.kbd");
        let original_root = "(defcfg process-unmapped-keys yes)\n(defsrc a b h)\n(deflayer base a b h)\n(include layers.kbd)\n";
        let original_include = "(deflayermap (vim) h left)\n";
        std::fs::write(&source_path, original_root).unwrap();
        std::fs::write(&included_path, original_include).unwrap();
        let rendered = render_project(
            &source_path,
            &overrides("vim", &[("h", "(unmod lsft left)")]),
            ".kanman-validation",
        )
        .unwrap();
        assert!(rendered
            .root
            .contains("(include \".kanman-validation/include-0.kbd\")"));
        assert!(rendered.includes[0].1.contains("h (unmod lsft left)"));
        assert_eq!(
            std::fs::read_to_string(&source_path).unwrap(),
            original_root
        );
        assert_eq!(
            std::fs::read_to_string(&included_path).unwrap(),
            original_include
        );
        let generated_path = dir.join(".kanman/kanman.gen.kbd");
        let sidecar = write_project(&generated_path, &rendered).unwrap();
        let checked = std::process::Command::new("kanata")
            .args(["--check", "--cfg"])
            .arg(&generated_path)
            .output();
        if let Ok(checked) = checked {
            assert!(
                checked.status.success(),
                "kanata --check rejected generated include config: {}",
                String::from_utf8_lossy(&checked.stderr)
            );
        }
        if let Some(sidecar) = sidecar {
            cleanup_sidecar(&sidecar).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn untouched_includes_reference_original_files_without_copies() {
        let dir = std::env::temp_dir().join(format!("kanman-untouched-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        let layers_path = dir.join("layers.kbd");
        let options_path = dir.join("options.kbd");
        std::fs::write(
            &source_path,
            "(defcfg process-unmapped-keys yes)\n(include layers.kbd)\n(include options.kbd)\n",
        )
        .unwrap();
        std::fs::write(&layers_path, "(deflayermap (vim) h left)\n").unwrap();
        std::fs::write(&options_path, "(defsrc a b)\n(deflayer base a b)\n").unwrap();

        let untouched =
            render_project(&source_path, &Overrides::new(), ".kanman-validation").unwrap();
        assert!(untouched.includes.is_empty());
        assert!(untouched.include_dir.is_none());
        assert!(untouched
            .root
            .contains(&include_form(&layers_path.canonicalize().unwrap()).unwrap()));
        assert!(untouched
            .root
            .contains(&include_form(&options_path.canonicalize().unwrap()).unwrap()));

        let include_dir_name = next_include_dir_name();
        let rendered = render_project(
            &source_path,
            &overrides("vim", &[("h", "right")]),
            &include_dir_name,
        )
        .unwrap();
        assert_eq!(rendered.includes.len(), 1);
        assert_eq!(rendered.includes[0].0, "include-0.kbd");
        assert!(rendered
            .root
            .contains(&format!("(include \"{include_dir_name}/include-0.kbd\")")));
        assert!(rendered
            .root
            .contains(&include_form(&options_path.canonicalize().unwrap()).unwrap()));
        assert!(!rendered.root.contains("include-1.kbd"));

        let generated_path = generated_path(&source_path);
        let sidecar = write_project(&generated_path, &rendered).unwrap();
        let sidecar = sidecar.expect("a patched include should create a sidecar");
        let stale = dir.join(".kanman/.kanman-generated-includes-stale");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(
            stale.join(GENERATED_INCLUDE_MARKER),
            GENERATED_INCLUDE_MARKER_CONTENT,
        )
        .unwrap();
        cleanup_stale_sidecars(&generated_path, Some(&sidecar)).unwrap();
        assert!(!stale.exists());
        assert!(sidecar.exists());
        cleanup_stale_sidecars(&generated_path, None).unwrap();
        assert!(!sidecar.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn composer_output_is_included_only_when_requested() {
        let dir = std::env::temp_dir().join(format!("kanman-composer-root-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();

        let without =
            render_project(&source_path, &Overrides::new(), ".kanman-validation").unwrap();
        assert!(!without.root.contains("composer.gen.kbd"));

        let with = render_project_with_composer(
            &source_path,
            &Overrides::new(),
            ".kanman-validation",
            true,
        )
        .unwrap();
        assert!(with.root.contains("(include \"composer.gen.kbd\")\n"));

        std::fs::write(&source_path, "(include composer/generated.kbd)\n").unwrap();
        let legacy = render_project_with_composer(
            &source_path,
            &Overrides::new(),
            ".kanman-validation",
            true,
        )
        .unwrap();
        assert_eq!(legacy.root.matches("composer.gen.kbd").count(), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn redirects_legacy_composer_include_to_generated_directory() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-include-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(include composer/generated.kbd)\n").unwrap();
        let rendered =
            render_project(&source_path, &Overrides::new(), ".kanman-validation").unwrap();
        assert!(rendered.root.contains("(include \"composer.gen.kbd\")"));
        assert!(rendered.includes.is_empty());
        assert_eq!(
            generated_path(&source_path),
            dir.join(".kanman/kanman.gen.kbd")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn omits_missing_legacy_composer_index_include() {
        let dir = std::env::temp_dir().join(format!("kanman-missing-index-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(include composer/index.kbd)\n").unwrap();
        let rendered =
            render_project(&source_path, &Overrides::new(), ".kanman-validation").unwrap();
        assert!(!rendered.root.contains("include composer/index.kbd"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nested_includes_are_rejected_clearly() {
        let dir = std::env::temp_dir().join(format!("kanman-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(include layers.kbd)\n").unwrap();
        std::fs::write(dir.join("layers.kbd"), "(include more.kbd)\n").unwrap();
        let error = render_project(&source_path, &Overrides::new(), ".kanman-validation")
            .unwrap_err()
            .to_string();
        assert!(error.contains("nested includes are not supported"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn included_file_edits_trigger_a_reload() {
        let dir = std::env::temp_dir().join(format!("kanman-include-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        let included_path = dir.join("layers.kbd");
        std::fs::write(&source_path, "(include layers.kbd)\n").unwrap();
        std::fs::write(&included_path, "(deflayermap (vim) h left)\n").unwrap();
        let mut manager = GeneratedConfig::open(&source_path, false).unwrap();
        let changed = overrides("vim", &[("h", "right")]);
        manager
            .apply(&source_path, &changed, false, true, |_, _| Ok(()))
            .unwrap();
        assert!(!manager
            .apply(&source_path, &changed, false, false, |_, _| {
                panic!("unchanged included config must not reload")
            })
            .unwrap());
        std::fs::write(&included_path, "(deflayermap (vim) h home)\n").unwrap();
        let mut reloaded = false;
        assert!(manager
            .apply(&source_path, &changed, false, false, |file_reload, _| {
                reloaded = !file_reload;
                Ok(())
            })
            .unwrap());
        assert!(reloaded);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn generated_config_reloads_only_when_source_or_effective_overrides_change() {
        let dir = std::env::temp_dir().join(format!("kanman-kbd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("config.kbd");
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        let mut generated = GeneratedConfig::open(&source_path, false).unwrap();
        let mut startup_used_file_reload = false;
        assert!(generated
            .apply(
                &source_path,
                &Overrides::new(),
                false,
                true,
                |file_reload, _| {
                    startup_used_file_reload = file_reload;
                    Ok(())
                }
            )
            .unwrap());
        assert!(startup_used_file_reload);
        assert!(!generated
            .apply(&source_path, &Overrides::new(), false, false, |_, _| {
                panic!("unchanged effective config must not reload")
            })
            .unwrap());
        let changed = overrides("base", &[("a", "c")]);
        let mut calls = Vec::new();
        assert!(generated
            .apply(&source_path, &changed, false, false, |file_reload, path| {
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
            .apply(&source_path, &changed, false, false, |_, _| {
                panic!("unchanged effective config must not reload")
            })
            .unwrap());
        std::fs::write(&source_path, "; source changed\n(deflayermap (base) a b)\n").unwrap();
        let mut source_reload = false;
        assert!(generated
            .apply(&source_path, &changed, false, false, |file_reload, _| {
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
        std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        std::fs::write(&generated, "stale override\\n").unwrap();
        let mut manager = GeneratedConfig::open(&source_path, false).unwrap();
        let mut used_file_reload = false;
        assert!(manager
            .apply(
                &source_path,
                &Overrides::new(),
                false,
                false,
                |file_reload, _| {
                    used_file_reload = file_reload;
                    Ok(())
                }
            )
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
        std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
        std::fs::write(&source_path, "(deflayermap (base) a b)\n").unwrap();
        std::fs::write(&generated, "previous config\n").unwrap();
        let mut manager = GeneratedConfig::open(&source_path, false).unwrap();
        let changed = overrides("base", &[("a", "c")]);
        assert!(manager
            .apply(&source_path, &changed, false, true, |_, _| {
                anyhow::bail!("reload rejected")
            })
            .is_err());
        assert_eq!(
            std::fs::read_to_string(&generated).unwrap(),
            "previous config\n"
        );
        let mut used_file_reload = false;
        manager
            .apply(&source_path, &changed, false, false, |file_reload, _| {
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
