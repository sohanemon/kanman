use crate::config::ComposerConfig;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const PASTE_COMPLETE: usize = 150;
const HEADER: &str = ";; IMPORTANT: Do not edit this generated file.\n;; INFO: Generate from the configured composer source.\n;; INFO: Regenerate with kanman generate.\n;; INFO: Use wl-copy and ctrl+v for non-ASCII output because Kanata unicode actions fail on Wayland.\n;; INFO: Delete the leader's ':' before each sequence because sequence mode does not capture it.\n;; INFO: Keep bspc in each action because Kanata templates cannot splice action lists.\n";

fn header(leaders: &[String]) -> String {
    let mut header = String::from(HEADER);
    header.push_str("\n(deftemplate _seq (name keys action)\n  (defvirtualkeys $name $action)\n");
    for leader in leaders {
        header.push_str(&format!("  (defseq $name ($keys {leader}))\n"));
    }
    header.push_str(")\n\n");
    header
}
pub struct Update {
    output_path: PathBuf,
    previous: Option<Vec<u8>>,
}

impl Update {
    pub fn rollback(self) -> Result<()> {
        match self.previous {
            Some(contents) => crate::kbd::write_atomic(&self.output_path, &contents),
            None => match std::fs::remove_file(&self.output_path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error).with_context(|| {
                    format!(
                        "cannot remove generated composer {}",
                        self.output_path.display()
                    )
                }),
            },
        }
    }
}

pub fn output_path(kanata_config: &Path) -> PathBuf {
    crate::kbd::generated_file(kanata_config, "composer.gen.kbd")
}

pub fn validate_source(input: &Path, composer: &ComposerConfig) -> Result<()> {
    render(input, composer).map(|_| ())
}

pub fn generate(input: &Path, output: &Path, composer: &ComposerConfig) -> Result<Option<Update>> {
    let contents = render(input, composer)?;
    let previous = match std::fs::read(output) {
        Ok(existing) if existing == contents.as_bytes() => return Ok(None),
        Ok(existing) => Some(existing),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(error)
                .with_context(|| format!("cannot read generated composer {}", output.display()));
        }
    };
    crate::kbd::write_atomic(output, contents.as_bytes())?;
    Ok(Some(Update {
        output_path: output.to_owned(),
        previous,
    }))
}

fn render(input: &Path, composer: &ComposerConfig) -> Result<String> {
    let mut files = if input.is_dir() {
        let entries = std::fs::read_dir(input).with_context(|| {
            format!("cannot read composer source directory {}", input.display())
        })?;
        entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .collect::<Vec<_>>()
    } else if input.is_file() {
        if input
            .extension()
            .is_none_or(|extension| extension != "toml")
        {
            bail!(
                "composer source file {} must have a .toml extension",
                input.display()
            );
        }
        vec![input.to_owned()]
    } else {
        bail!(
            "composer source {} is not a file or directory",
            input.display()
        );
    };
    files.sort();
    if files.is_empty() {
        bail!("no composer TOML source files found in {}", input.display());
    }

    let mut entries = Vec::new();
    let mut seen = BTreeMap::new();
    for path in files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .context("composer source filename is not valid UTF-8")?;
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .context("composer source filename is not valid UTF-8")?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read composer source {}", path.display()))?;
        let source: toml::Value = toml::from_str(&text)
            .with_context(|| format!("cannot parse composer source {name}"))?;
        entries.push(format!(
            ";; INFO: Use {stem} as the source for following entries."
        ));
        let Some(matches) = source.get("matches") else {
            continue;
        };
        let matches = matches
            .as_table()
            .with_context(|| format!("matches in {name} must be a TOML table"))?;
        for (trigger, value) in matches {
            match value {
                toml::Value::String(output) => {
                    add_entry(trigger, output, name, composer, &mut seen, &mut entries)?;
                }
                toml::Value::Table(table) if table.contains_key("value") => {
                    let output = table
                        .get("value")
                        .and_then(toml::Value::as_str)
                        .with_context(|| {
                            format!("value for '{trigger}' in {name} must be a string")
                        })?;
                    let aliases = match table.get("aliases") {
                        None => Vec::new(),
                        Some(value) => value
                            .as_array()
                            .with_context(|| {
                                format!("aliases for '{trigger}' in {name} must be an array")
                            })?
                            .iter()
                            .map(|alias| {
                                alias.as_str().with_context(|| {
                                    format!("aliases for '{trigger}' in {name} must be strings")
                                })
                            })
                            .collect::<Result<Vec<_>>>()?,
                    };
                    if let Some(description) = table.get("description") {
                        let description = description.as_str().with_context(|| {
                            format!("description for '{trigger}' in {name} must be a string")
                        })?;
                        if !description.is_empty() {
                            entries.push(format!(
                                ";; INFO: {description} ({}).",
                                std::iter::once(trigger.as_str())
                                    .chain(aliases.iter().copied())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        }
                    }
                    for alias_trigger in std::iter::once(trigger.as_str()).chain(aliases) {
                        add_entry(
                            alias_trigger,
                            output,
                            name,
                            composer,
                            &mut seen,
                            &mut entries,
                        )?;
                    }
                }
                toml::Value::Table(table) => {
                    for (suffix, output) in table {
                        let output = output.as_str().with_context(|| {
                            format!("output for '{trigger}{suffix}' in {name} must be a string")
                        })?;
                        add_entry(
                            &format!("{trigger}{suffix}"),
                            output,
                            name,
                            composer,
                            &mut seen,
                            &mut entries,
                        )?;
                    }
                }
                _ => bail!("invalid match entry for '{trigger}' in {name}"),
            }
        }
    }
    Ok(format!(
        "{}{}\n",
        header(&composer.leaders),
        entries.join("\n")
    ))
}

fn add_entry(
    trigger: &str,
    output: &str,
    source: &str,
    composer: &ComposerConfig,
    seen: &mut BTreeMap<String, String>,
    entries: &mut Vec<String>,
) -> Result<()> {
    if let Some(previous) = seen.get(trigger) {
        bail!("duplicate trigger '{trigger}' in {source} (already in {previous})");
    }
    validate_trigger(trigger, source)?;
    seen.insert(trigger.to_owned(), source.to_owned());
    entries.push(build_seq(trigger, output, composer));
    Ok(())
}

fn validate_trigger(trigger: &str, source: &str) -> Result<()> {
    if trigger.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Ok(());
    }
    let hint = if trigger.bytes().any(|byte| byte.is_ascii_digit()) {
        "kanata defseq does not support digit keys in key lists"
    } else {
        "kanata defseq only supports lowercase letters in key lists"
    };
    bail!("trigger '{trigger}' in {source} contains invalid characters: {hint}");
}

fn build_seq(trigger: &str, output: &str, composer: &ComposerConfig) -> String {
    let (text, cursor_moves) = parse_text(output);
    let keys = trigger
        .chars()
        .map(|key| key.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let mut body = format!(
        "$ks bspc $ks {} $ks {PASTE_COMPLETE}",
        paste_cmd(&text, &composer.paste_command)
    );
    if let Some(moves) = cursor_moves.filter(|moves| *moves > 0) {
        let lefts = std::iter::repeat_n("left", moves)
            .collect::<Vec<_>>()
            .join(" $kcd ");
        body.push_str(&format!(" $kcd {lefts}"));
    }
    format!("(t! _seq {trigger} ({keys}) (macro {body}))")
}

fn parse_text(raw: &str) -> (String, Option<usize>) {
    let mut chars = Vec::new();
    let mut cursor_position = None;
    let mut iter = raw.chars().peekable();
    while let Some(character) = iter.next() {
        if character == '\\' {
            match iter.peek().copied() {
                Some('|') => {
                    chars.push('|');
                    iter.next();
                }
                Some('\\') => {
                    chars.push('\\');
                    iter.next();
                }
                Some('n') => {
                    chars.push('\n');
                    iter.next();
                }
                Some('t') => {
                    chars.push('\t');
                    iter.next();
                }
                _ => chars.push(character),
            }
        } else if character == '|' {
            cursor_position = Some(chars.len());
        } else {
            chars.push(character);
        }
    }
    let cursor_moves = cursor_position.map(|position| chars.len() - position);
    (chars.into_iter().collect(), cursor_moves)
}

fn raw_string_args(value: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while let Some(offset) = value[start..].find("\"#") {
        let index = start + offset;
        chunks.push(&value[start..index + 1]);
        start = index + 1;
    }
    chunks.push(&value[start..]);
    chunks
        .into_iter()
        .map(|chunk| format!("r#\"{chunk}\"#"))
        .collect()
}

fn paste_cmd(text: &str, command: &[String]) -> String {
    let mut args = command
        .iter()
        .map(|arg| raw_string_args(arg))
        .collect::<Vec<_>>();
    args.push(raw_string_args(text));
    if args.iter().all(|chunks| chunks.len() == 1) {
        let tokens = args.into_iter().flatten().collect::<Vec<_>>();
        return format!("(cmd {})", tokens.join(" "));
    }

    let mut assignments = String::new();
    let mut exec_args = Vec::new();
    let mut index = 1usize;
    for (variable_index, chunks) in args.iter().enumerate() {
        let variable = format!("v{variable_index}");
        assignments.push_str(&format!("{variable}=\""));
        for _ in chunks {
            assignments.push_str(&format!("${{{index}}}"));
            index += 1;
        }
        assignments.push_str("\"; ");
        exec_args.push(format!("\"${{{variable}}}\""));
    }
    let script = format!("{assignments}exec {}", exec_args.join(" "));
    let tokens = args.into_iter().flatten().collect::<Vec<_>>();
    format!(
        "(cmd r#\"sh\"# r#\"-c\"# r#\"{script}\"# r#\"sh\"# {})",
        tokens.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_output_is_in_the_shared_kanman_directory() {
        let config = Path::new("/tmp/kanman-config/config.kbd");
        assert_eq!(
            output_path(config),
            PathBuf::from("/tmp/kanman-config/.kanman/composer.gen.kbd")
        );
    }

    #[test]
    fn renders_directory_and_single_file_sources() {
        let dir = std::env::temp_dir().join(format!("kanman-composer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("entries.toml");
        std::fs::write(&file, "[matches]\nabc = \"hello\"\n").unwrap();
        let directory_output = render(&dir, &ComposerConfig::default()).unwrap();
        let file_output = render(&file, &ComposerConfig::default()).unwrap();
        assert_eq!(directory_output, file_output);
        assert!(directory_output.contains("(deftemplate _seq (name keys action)"));
        assert!(directory_output.contains("(t! _seq abc (a b c)"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn renders_aliases_suffixes_descriptions_escapes_and_cursor_moves() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-values-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("entries.toml");
        std::fs::write(
            &file,
            r#"[matches]
ctx = { value = "<context>\n|\n</context>", aliases = ["cntx"], description = "Wrap content" }
[matches.w]
d = "<details>\n|\n</details>"
"#,
        )
        .unwrap();
        let output = render(&file, &ComposerConfig::default()).unwrap();
        assert!(output.contains("Wrap content (ctx, cntx)."));
        assert!(output.contains("(t! _seq cntx (c n t x)"));
        assert!(output.contains("$kcd left"));
        assert!(output.contains("r#\"<context>\n\n</context>\"#"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn generate_can_restore_previous_output_after_validation_failure() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-rollback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("entries.toml");
        let output = dir.join("generated.kbd");
        std::fs::write(&source, "[matches]\nabc = \"first\"\n").unwrap();
        std::fs::write(&output, "previous output").unwrap();
        let update = generate(&source, &output, &ComposerConfig::default())
            .unwrap()
            .unwrap();
        assert!(std::fs::read_to_string(&output).unwrap().contains("first"));
        update.rollback().unwrap();
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "previous output");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn uses_custom_paste_command_and_leaders() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-custom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("entries.toml");
        std::fs::write(&file, "[matches]\nabc = \"hello\"\n").unwrap();
        let composer = ComposerConfig {
            source: None,
            paste_command: vec![
                "wl-copy".to_owned(),
                "--type".to_owned(),
                "text/plain".to_owned(),
            ],
            leaders: vec!["a b".to_owned(), "S-a".to_owned()],
        };
        let output = render(&file, &composer).unwrap();
        assert!(output.contains("(defseq $name ($keys a b))"));
        assert!(output.contains("(defseq $name ($keys S-a))"));
        assert!(
            output.contains("(cmd r#\"wl-copy\"# r#\"--type\"# r#\"text/plain\"# r#\"hello\"#)")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn splits_raw_strings_into_one_shell_argument() {
        let output = paste_cmd("say \"# now", &["oneman-paste".to_owned()]);
        assert!(
            output.starts_with("(cmd r#\"sh\"# r#\"-c\"# r#\"v0=\"${1}\"; v1=\"${2}${3}\"; exec ")
        );
        assert!(output.contains("r#\"sh\"# r#\"oneman-paste\"# r#\"say \"\"# r#\"# now\"#"));
    }

    #[test]
    fn default_wtype_uses_end_of_options() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-wtype-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("entries.toml");
        std::fs::write(&file, "[matches]\nabc = \"hello\"\n").unwrap();
        let output = render(&file, &ComposerConfig::default()).unwrap();
        assert!(output.contains("(cmd r#\"wtype\"# r#\"--\"# r#\"hello\"#)"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_duplicate_and_invalid_triggers() {
        let dir =
            std::env::temp_dir().join(format!("kanman-composer-errors-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.toml"), "[matches]\nabc = \"one\"\n").unwrap();
        std::fs::write(dir.join("b.toml"), "[matches]\nabc = \"two\"\n").unwrap();
        assert!(render(&dir, &ComposerConfig::default())
            .unwrap_err()
            .to_string()
            .contains("duplicate trigger"));
        std::fs::write(dir.join("b.toml"), "[matches]\nabc1 = \"two\"\n").unwrap();
        assert!(render(&dir, &ComposerConfig::default())
            .unwrap_err()
            .to_string()
            .contains("digit keys"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
