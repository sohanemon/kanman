mod composer;
mod config;
mod doctor;
mod kanata;
mod kanata_process;
mod kbd;
mod wm;

use anyhow::{bail, Context, Result};
use clap::{ArgAction, Parser, Subcommand};
use kanata::Kanata;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use simplelog::{
    format_description, ColorChoice, CombinedLogger, ConfigBuilder, TermLogger, TerminalMode,
};
use std::ffi::OsStr;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

#[derive(Subcommand)]
enum AppCommand {
    /// Initialize config and install/start the user service.
    Init,
    /// Generate Kanata key-override and composer config files.
    Generate,
    /// Check config, generated files, service, runtime, and window detection.
    Doctor,
    /// List Kanata layers as JSON.
    Layers,
    /// Show the current layer, or switch to NAME.
    Layer { name: Option<String> },
    /// Show details for the current layer.
    Info,
    /// Trigger a Kanata virtual key.
    Key {
        name: String,
        #[arg(default_value = "tap")]
        action: String,
    },
    /// Show the focused window, optionally after a delay.
    Window {
        #[arg(long, value_name = "SECONDS")]
        delay: Option<u64>,
    },
}

/// App-aware kanata layer switcher
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    command: Option<AppCommand>,
    /// Kanata port or IP:PORT.
    #[arg(short, long, default_value = "10000", value_parser = address, global = true)]
    port: SocketAddr,
    /// Config file (default: first existing supported XDG path).
    #[arg(short, long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    /// More logs (-v debug, -vv trace).
    #[arg(short, long, action = ArgAction::Count, global = true)]
    verbose: u8,
    /// Log errors only.
    #[arg(short, long, global = true)]
    quiet: bool,
}

fn address(s: &str) -> Result<SocketAddr, String> {
    s.parse::<u16>()
        .map(|p| SocketAddr::from(([127, 0, 0, 1], p)))
        .or_else(|_| s.parse())
        .map_err(|_| format!("'{s}' is not a port or IP:PORT"))
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

fn default_config() -> PathBuf {
    let config_dir = config_home();
    let candidates = [
        config_dir.join("kanata/kanman.toml"),
        config_dir.join("kanman/kanman.toml"),
        config_dir.join("kanman/config.toml"),
    ];
    candidates
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

fn init_config(path: &Path) -> Result<()> {
    const EXAMPLE: &str = r#"# NOTE: Set a fallback layer to avoid retaining an app-specific layer.
# default_layer = "default"
#
# NOTE: Change this if your Kanata config is stored elsewhere.
kanata_config = "~/.config/kanata/config.kbd"
# NOTE: Run `kanman` to generate files and start Kanata. `kanman generate` only generates files.
# [composer]
# source = "~/.config/kanata/composer"
# paste_command = ["wtype", "--"]
# leaders = ["S-scln"]
# NOTE: source can be one TOML file or a directory of TOML files. If omitted,
# kanman uses composer/ next to kanata_config when present.
# paste_command accepts a command string or an array of command/argument strings.
# leaders are Kanata key sequences that invoke composer expansions.
#
# NOTE: Uncomment and customize a rule to enable behavior.
# [[rules]]
# class = "^firefox$"
# layer = "web"
# on_enter = { cmd = "notify-send 'Entered Firefox'" }
# on_leave = { cmd = "notify-send 'Left Firefox'" }
#
# NOTE: Key actions can target deflayermap blocks in this file or a direct include.
# Patched copies are generated when needed; source files are never edited.
# [rules.keys.web]
# h = "(unmod lsft left)"
"#;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create config directory {}", parent.display()))?;
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_file() => {
            log::info!("keeping existing config {}", path.display());
            return Ok(());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot create config {}", path.display()))
        }
    };
    if let Err(error) = file.write_all(EXAMPLE.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error).with_context(|| format!("cannot write config {}", path.display()));
    }
    log::info!("initialized config {}", path.display());
    Ok(())
}

fn initialize(path: &Path, port: SocketAddr) -> Result<()> {
    init_config(path)?;
    let path = path
        .canonicalize()
        .with_context(|| format!("cannot resolve config {}", path.display()))?;
    let loaded = config::ConfigFile::load(&path, &[])?;
    let config = loaded.config();
    let kanata_config = config
        .kanata_config
        .as_deref()
        .context("kanata_config is required to initialize the Kanman service")?;
    if !kanata_config.is_absolute() {
        bail!(
            "kanata_config {} must be absolute or begin with `~/` for the user service",
            kanata_config.display()
        );
    }
    if !kanata_config.is_file() {
        bail!("Kanata config {} is not a file", kanata_config.display());
    }
    let config_to_check = if needs_generated(config) {
        generate_config_for(config)?;
        kbd::generated_path(kanata_config)
    } else {
        kanata_config.to_owned()
    };
    kanata_process::check(&config_to_check)?;
    install_user_service(&path, port)?;
    log::info!("initialization complete; run `kanman doctor` to check the setup");
    Ok(())
}

fn install_user_service(config_path: &Path, port: SocketAddr) -> Result<()> {
    let service_path = config_home().join("systemd/user/kanman.service");
    let unit = service_unit_contents(&std::env::current_exe()?, config_path, port)?;
    match std::fs::read_to_string(&service_path) {
        Ok(existing) => {
            if !service_uses_settings(&existing, config_path, port)? {
                bail!(
                    "existing service {} was preserved, but its ExecStart does not select config {} and port {}; update it or remove it and rerun `kanman init`",
                    service_path.display(),
                    config_path.display(),
                    port
                );
            }
            log::info!("preserving existing service {}", service_path.display());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = service_path
                .parent()
                .context("service path has no parent")?;
            std::fs::create_dir_all(parent).with_context(|| {
                format!("cannot create systemd user directory {}", parent.display())
            })?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&service_path)
                .with_context(|| format!("cannot create service {}", service_path.display()))?;
            if let Err(error) = file.write_all(unit.as_bytes()) {
                drop(file);
                let _ = std::fs::remove_file(&service_path);
                return Err(error)
                    .with_context(|| format!("cannot write service {}", service_path.display()));
            }
            log::info!("installed service {}", service_path.display());
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("cannot read service {}", service_path.display()))
        }
    }
    run_systemctl(&["daemon-reload"])?;
    run_systemctl(&["enable", "--now", "kanman.service"])?;
    Ok(())
}

fn service_unit_contents(
    executable: &Path,
    config_path: &Path,
    port: SocketAddr,
) -> Result<String> {
    const EXEC_START: &str = "ExecStart=%h/.cargo/bin/kanman";
    let template = include_str!("../systemd/kanman.service");
    if template.matches(EXEC_START).count() != 1 {
        bail!("systemd/kanman.service must contain one default ExecStart");
    }
    let executable = systemd_argument(executable.as_os_str())?;
    let config = systemd_argument(config_path.as_os_str())?;
    let default_port = SocketAddr::from(([127, 0, 0, 1], 10000));
    let port = if port == default_port {
        String::new()
    } else {
        format!(
            " --port {}",
            systemd_argument(OsStr::new(&port.to_string()))?
        )
    };
    Ok(template.replacen(
        EXEC_START,
        &format!("ExecStart={executable}{port} --config {config}"),
        1,
    ))
}

fn systemd_argument(value: &OsStr) -> Result<String> {
    let value = value
        .to_str()
        .context("systemd service arguments must be valid UTF-8")?;
    if value.chars().any(char::is_control) {
        bail!("systemd service arguments cannot contain control characters");
    }
    let mut escaped = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '%' => escaped.push_str("%%"),
            '$' => escaped.push_str("$$"),
            character => escaped.push(character),
        }
    }
    escaped.push('"');
    Ok(escaped)
}

fn service_uses_settings(unit: &str, config_path: &Path, port: SocketAddr) -> Result<bool> {
    let Some(exec_start) = unit
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
    else {
        return Ok(false);
    };
    let config_matches = if exec_start.contains("--config") {
        let config_arg = systemd_argument(config_path.as_os_str())?;
        exec_start.contains(&format!("--config {config_arg}"))
    } else {
        let default_path = default_config();
        config_path == default_path
            || default_path
                .canonicalize()
                .is_ok_and(|default_path| default_path == config_path)
    };
    let default_port = SocketAddr::from(([127, 0, 0, 1], 10000));
    let port_matches = if exec_start.contains("--port") {
        let port_arg = systemd_argument(OsStr::new(&port.to_string()))?;
        exec_start.contains(&format!("--port {port_arg}"))
    } else {
        port == default_port
    };
    Ok(config_matches && port_matches)
}

fn run_systemctl(args: &[&str]) -> Result<()> {
    let command = format!("systemctl --user {}", args.join(" "));
    let output = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .with_context(|| format!("cannot run `{command}`"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        bail!("`{command}` failed: {detail}");
    }
    log::info!("{command}");
    Ok(())
}

fn has_key_overrides(config: &config::Config) -> bool {
    config.rules.iter().any(|rule| !rule.keys.is_empty())
}

fn needs_generated(config: &config::Config) -> bool {
    has_key_overrides(config) || resolve_composer_source(config).is_some()
}

fn start_kanata_for_config(
    path: &Path,
    port: SocketAddr,
    client: &mut Kanata,
) -> Result<(kanata_process::RunningKanata, Kanata)> {
    let startup = config::ConfigFile::load(path, &[])?;
    let config = startup.config();
    let kanata_config = config
        .kanata_config
        .as_deref()
        .context("kanata_config is required to start Kanata")?;
    if let Ok(layers) = client.layer_names() {
        config::ConfigFile::load(path, &layers)?;
    }
    let has_generated = needs_generated(config);
    if has_generated {
        generate_config_for(config)?;
    }
    let generated = has_generated.then(|| kbd::generated_path(kanata_config));

    kanata_process::restart(kanata_config, generated.as_deref(), port)
}

fn generate_config(path: &Path) -> Result<()> {
    let loaded = config::ConfigFile::load(path, &[])?;
    generate_config_for(loaded.config())
}

fn generate_config_for(config: &config::Config) -> Result<()> {
    let has_key_overrides = has_key_overrides(config);
    let source_path = config.kanata_config.as_deref();
    let composer_source = resolve_composer_source(config);
    if !has_key_overrides && composer_source.is_none() {
        bail!("no key overrides or composer source configured; set [composer] source or add [rules.keys.<layer>]");
    }
    if has_key_overrides {
        validate_rule_overrides(
            source_path.context("kanata_config is required when a rule uses keys")?,
            &config.rules,
        )?;
    }
    if let Some(composer_source) = &composer_source {
        let changed = update_composer(config, composer_source)?;
        if changed {
            let kanata_config =
                source_path.context("kanata_config is required for composer generation")?;
            log::info!(
                "generated {}",
                composer::output_path(kanata_config).display()
            );
        }
    }
    if has_key_overrides || composer_source.is_some() {
        let source_path = source_path.context("kanata_config is required for generated config")?;
        let generated_path = kbd::generated_path(source_path);
        let mut generated = kbd::GeneratedConfig::open(source_path, composer_source.is_some())?;
        generated.apply(
            source_path,
            &kbd::Overrides::new(),
            composer_source.is_some(),
            true,
            |_, _| Ok(()),
        )?;
        log::info!("generated {}", generated_path.display());
    }
    Ok(())
}

fn resolve_composer_source(config: &config::Config) -> Option<PathBuf> {
    config.composer.source.clone().or_else(|| {
        let config_path = config.kanata_config.as_deref()?;
        let source = config::parent_or_current(config_path).join("composer");
        source.is_dir().then_some(source)
    })
}

fn update_composer(config: &config::Config, source: &Path) -> Result<bool> {
    let kanata_config = config
        .kanata_config
        .as_deref()
        .context("kanata_config is required for composer generation")?;
    let output = composer::output_path(kanata_config);
    let Some(update) = composer::generate(source, &output, &config.composer)? else {
        return Ok(false);
    };
    if let Err(error) = validate_generated_composer(kanata_config) {
        update.rollback().with_context(|| {
            format!(
                "composer validation failed and previous output could not be restored: {error:#}"
            )
        })?;
        return Err(error)
            .context("composer output was rolled back after Kanata validation failed");
    }
    Ok(true)
}

fn validate_generated_composer(kanata_config: &Path) -> Result<()> {
    let validation_name = kbd::next_include_dir_name();
    let validation_path = kbd::generated_path(kanata_config)
        .with_file_name(format!("composer-validation-{validation_name}.kbd"));
    let rendered = kbd::render_project_with_composer(
        kanata_config,
        &kbd::Overrides::new(),
        &validation_name,
        true,
    )?;
    let sidecar = kbd::write_project(&validation_path, &rendered)?;
    let check = kanata_process::check(&validation_path);
    if let Some(sidecar) = sidecar {
        if let Err(error) = kbd::cleanup_sidecar(&sidecar) {
            log::warn!("{error:#}");
        }
    }
    if let Err(error) = std::fs::remove_file(&validation_path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::warn!("cannot remove temporary composer validation config: {error}");
        }
    }
    check.context("kanata --check rejected generated composer config")
}

fn validate_rule_overrides(source_path: &Path, rules: &[config::Rule]) -> Result<()> {
    for (index, rule) in rules.iter().enumerate() {
        kbd::render_project(source_path, &rule.keys, ".kanman-validation")
            .with_context(|| format!("invalid key overrides in rule #{}", index + 1))?;
    }
    Ok(())
}

fn ensure_generated(
    config: &config::Config,
    generated: &mut Option<kbd::GeneratedConfig>,
) -> Result<()> {
    if generated.is_some() || !needs_generated(config) {
        return Ok(());
    }
    let source_path = config
        .kanata_config
        .as_deref()
        .context("kanata_config is required for generated config")?;
    let manager =
        kbd::GeneratedConfig::open(source_path, resolve_composer_source(config).is_some())?;
    validate_rule_overrides(source_path, &config.rules)?;
    *generated = Some(manager);
    Ok(())
}

fn ensure_generated_or_log(config: &config::Config, generated: &mut Option<kbd::GeneratedConfig>) {
    if let Err(error) = ensure_generated(config, generated) {
        log::error!("cannot prepare key overrides: {error:#}");
    }
}

fn ensure_composer(config: &config::Config) -> Result<bool> {
    let Some(source) = resolve_composer_source(config) else {
        return Ok(false);
    };
    update_composer(config, &source)
}

fn ensure_composer_or_log(config: &config::Config) -> bool {
    match ensure_composer(config) {
        Ok(changed) => changed,
        Err(error) => {
            log::error!("composer generation failed; keeping previous output: {error:#}");
            false
        }
    }
}

fn run_cmd(cmd: String) {
    std::thread::spawn(
        move || match Command::new("sh").args(["-c", &cmd]).output() {
            Ok(o) if o.status.success() => {}
            Ok(o) => log::error!(
                "'{cmd}' failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            Err(e) => log::error!("'{cmd}' failed: {e}"),
        },
    );
}

fn active_layer<'a>(config: &'a config::Config, matched: &[usize]) -> Option<&'a str> {
    if matched.is_empty() {
        config.default_layer.as_deref()
    } else {
        matched
            .iter()
            .find_map(|index| config.rules[*index].layer.as_deref())
    }
}

fn merged_overrides(rules: &[config::Rule], matched: &[usize]) -> kbd::Overrides {
    let mut overrides = kbd::Overrides::new();
    for index in matched {
        for (layer, keys) in &rules[*index].keys {
            let target = overrides.entry(layer.clone()).or_default();
            for (key, action) in keys {
                target.entry(key.clone()).or_insert_with(|| action.clone());
            }
        }
    }
    overrides
}

fn focus_window(
    win: wm::Window,
    config: &config::Config,
    force_reload: bool,
    mut generated: Option<&mut kbd::GeneratedConfig>,
    kanata: &mut Kanata,
    last_window: &mut Option<wm::Window>,
    last_rules: &mut Vec<usize>,
) {
    log::info!("window: {win:?}");
    let matched = config::matching(&config.rules, &win);
    let entered = matched
        .iter()
        .copied()
        .filter(|index| !last_rules.contains(index))
        .collect::<Vec<_>>();
    let left = last_rules
        .iter()
        .copied()
        .filter(|index| !matched.contains(index))
        .collect::<Vec<_>>();
    let result = (|| -> Result<()> {
        for index in left {
            if let Some(actions) = &config.rules[index].on_leave {
                run_actions(actions, kanata)?;
            }
        }
        let mut did_reload = false;
        let mut reloaded_layer = None;
        let active_layer = active_layer(config, &matched);
        let key_source_path = config
            .kanata_config
            .as_deref()
            .context("kanata_config is required for key override reloads")?;
        if let Some(generated) = generated.as_mut() {
            let overrides = merged_overrides(&config.rules, &matched);
            let include_composer = resolve_composer_source(config).is_some();
            match generated.apply(
                key_source_path,
                &overrides,
                include_composer,
                force_reload,
                |file_reload, path| {
                    let layer = if file_reload {
                        kanata.reload_file(path)?
                    } else {
                        kanata.reload_current()?
                    };
                    reloaded_layer = Some(layer);
                    Ok(())
                },
            ) {
                Ok(reloaded) => did_reload = reloaded,
                Err(error) => {
                    log::error!("key override update failed; keeping last good config: {error:#}")
                }
            }
        } else if force_reload {
            reloaded_layer = Some(
                kanata.reload_file(
                    config
                        .kanata_config
                        .as_deref()
                        .context("kanata_config is required to reload Kanata config")?,
                )?,
            );
            did_reload = true;
        }
        if did_reload {
            if let Some(layer) = active_layer.or(reloaded_layer.as_deref()) {
                kanata.change_layer(layer)?;
            }
            for index in &matched {
                if !entered.contains(index) {
                    if let Some(actions) = &config.rules[*index].on_enter {
                        reapply_held_virtual_key(actions, kanata)?;
                    }
                }
            }
        }
        if !did_reload {
            if let Some(layer) = active_layer {
                kanata.change_layer(layer)?;
            }
        }
        for index in entered {
            if let Some(actions) = &config.rules[index].on_enter {
                run_actions(actions, kanata)?;
            }
        }
        Ok(())
    })();
    match result {
        // NOTE: Stay alive if kanata restarts; retry on the next focus change.
        Err(e) => log::error!("{e:#}"),
        Ok(()) => {
            *last_window = Some(win);
            *last_rules = matched;
        }
    }
}

fn key_config_paths(
    config: &config::Config,
    generated: Option<&kbd::GeneratedConfig>,
) -> Vec<PathBuf> {
    let source_path = if generated.is_some() || needs_generated(config) {
        config.kanata_config.as_deref()
    } else {
        None
    };
    let Some(source_path) = source_path else {
        return Vec::new();
    };
    let mut paths = vec![source_path.to_owned()];
    match kbd::included_paths(source_path) {
        Ok(included) => paths.extend(included),
        Err(error) => log::error!("cannot watch included Kanata configs: {error:#}"),
    }
    paths
}

fn reapply_held_virtual_key(actions: &config::Actions, kanata: &mut Kanata) -> Result<()> {
    let Some((name, action)) = &actions.virtual_key else {
        return Ok(());
    };
    let parsed = config::action(action)?;
    if matches!(
        parsed,
        kanata_tcp_protocol::FakeKeyActionMessage::Press
            | kanata_tcp_protocol::FakeKeyActionMessage::Toggle
    ) {
        kanata.virtual_key(name, parsed)?;
    }
    Ok(())
}

fn run_actions(actions: &config::Actions, kanata: &mut Kanata) -> Result<()> {
    if let Some(cmd) = &actions.cmd {
        run_cmd(cmd.clone());
    }
    if let Some((name, action)) = &actions.virtual_key {
        kanata.virtual_key(name, config::action(action)?)?;
    }
    Ok(())
}

enum AppEvent {
    Window(wm::Window),
    ConfigChanged,
    KanataConfigChanged,
    ComposerSourceChanged,
    ConfigWatchError(String),
    ListenerStopped,
}

fn config_event_matches(event: &notify::Event, target: Option<&OsStr>) -> bool {
    event.need_rescan()
        || event.paths.is_empty()
        || target.is_some_and(|name| {
            event
                .paths
                .iter()
                .any(|path| path.file_name() == Some(name))
        })
}

fn composer_event_matches(event: &notify::Event, source: Option<&Path>) -> bool {
    if event.need_rescan() || event.paths.is_empty() {
        return true;
    }
    let Some(source) = source else {
        return false;
    };
    event.paths.iter().any(|path| {
        if source.is_dir() {
            path.parent() == Some(source) && path.extension().is_some_and(|ext| ext == "toml")
        } else {
            path.file_name() == source.file_name() && path.parent() == source.parent()
        }
    })
}

fn watch_config(
    path: &Path,
    kanata_paths: &[PathBuf],
    composer_source: Option<&Path>,
    tx: mpsc::Sender<AppEvent>,
) -> Result<RecommendedWatcher> {
    let target = path.file_name().map(ToOwned::to_owned);
    let composer_source = composer_source.map(Path::to_owned);
    let kanata_targets = kanata_paths
        .iter()
        .filter_map(|path| path.file_name().map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    let mut parents = vec![config::parent_or_current(path).to_owned()];
    for watched_path in kanata_paths.iter().chain(composer_source.iter()) {
        let parent = config::parent_or_current(watched_path).to_owned();
        if !parents.contains(&parent) {
            parents.push(parent);
        }
        if composer_source.as_deref() == Some(watched_path) && watched_path.is_dir() {
            parents.push(watched_path.to_owned());
        }
    }
    // NOTE: Exclude access events so reading the config cannot retrigger a reload.
    let notify_config = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
    let mut watcher = RecommendedWatcher::new(
        move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                if config_event_matches(&event, target.as_deref()) {
                    let _ = tx.send(AppEvent::ConfigChanged);
                }
                if event.need_rescan()
                    || event.paths.is_empty()
                    || kanata_targets.iter().any(|target| {
                        event
                            .paths
                            .iter()
                            .any(|path| path.file_name() == Some(target))
                    })
                {
                    let _ = tx.send(AppEvent::KanataConfigChanged);
                }
                if composer_event_matches(&event, composer_source.as_deref()) {
                    let _ = tx.send(AppEvent::ComposerSourceChanged);
                }
            }
            Err(error) => {
                let _ = tx.send(AppEvent::ConfigWatchError(error.to_string()));
            }
        },
        notify_config,
    )
    .context("cannot create config watcher")?;
    // NOTE: Watch parent directories so atomic replace saves are observed too.
    for parent in parents {
        watcher
            .watch(&parent, RecursiveMode::NonRecursive)
            .with_context(|| format!("cannot watch config directory {}", parent.display()))?;
    }
    Ok(watcher)
}

fn watch_current_config(
    path: &Path,
    config: &config::Config,
    generated: Option<&kbd::GeneratedConfig>,
    tx: mpsc::Sender<AppEvent>,
) -> Result<RecommendedWatcher> {
    let composer_source = resolve_composer_source(config);
    watch_config(
        path,
        &key_config_paths(config, generated),
        composer_source.as_deref(),
        tx,
    )
}

fn run() -> Result<()> {
    let args = Args::parse();
    let level = if args.quiet {
        log::LevelFilter::Error
    } else {
        match args.verbose {
            0 => log::LevelFilter::Info,
            1 => log::LevelFilter::Debug,
            _ => log::LevelFilter::Trace,
        }
    };
    let mut log_config = ConfigBuilder::new();
    if let Err(error) = log_config.set_time_offset_to_local() {
        eprintln!("WARNING: could not set log TZ to local: {error:?}");
    }
    log_config.set_time_format_custom(format_description!(
        version = 2,
        "[hour]:[minute]:[second].[subsecond digits:4]"
    ));
    CombinedLogger::init(vec![TermLogger::new(
        level,
        log_config.build(),
        TerminalMode::Mixed,
        ColorChoice::Auto,
    )])
    .expect("logger can init");

    let mut kanata = Kanata::new(args.port);
    match args.command {
        Some(AppCommand::Init) => {
            let config_path = args.config.unwrap_or_else(default_config);
            initialize(&config_path, args.port)?;
        }
        Some(AppCommand::Generate) => generate_config(&args.config.unwrap_or_else(default_config))?,
        Some(AppCommand::Doctor) => {
            doctor::run(&args.config.unwrap_or_else(default_config), args.port)?;
        }
        Some(AppCommand::Layers) => {
            println!("{}", serde_json::to_string(&kanata.layer_names()?)?);
        }
        Some(AppCommand::Layer { name: Some(layer) }) => kanata.change_layer(&layer)?,
        Some(AppCommand::Layer { name: None }) => println!("{}", kanata.current_layer_name()?),
        Some(AppCommand::Info) => println!("{}", kanata.current_layer_info()?),
        Some(AppCommand::Key { name, action }) => {
            kanata.virtual_key(&name, config::action(&action)?)?;
        }
        Some(AppCommand::Window { delay }) => {
            std::thread::sleep(Duration::from_secs(delay.unwrap_or_default()));
            println!("{:?}", wm::Wm::detect()?.active_window()?);
        }
        None => {
            let wm = wm::Wm::detect()?;
            let path = args.config.unwrap_or_else(default_config);
            let (mut running_kanata, mut kanata) =
                start_kanata_for_config(&path, args.port, &mut kanata)?;
            let layers = kanata.layer_names()?;
            let mut loaded = config::ConfigFile::load(&path, &layers)?;
            let mut generated = None;
            ensure_generated(loaded.config(), &mut generated)?;
            let composer_changed = ensure_composer_or_log(loaded.config());
            let initial_window = wm.active_window()?;
            log::info!("watching window focus (press Ctrl+C to stop)");
            let (tx, rx) = mpsc::channel::<AppEvent>();
            let listener_tx = tx.clone();
            let listener = std::thread::spawn(move || {
                let result = wm.listen(&mut |win| {
                    listener_tx
                        .send(AppEvent::Window(win))
                        .map_err(|_| anyhow::anyhow!("window event loop stopped"))?;
                    Ok(())
                });
                // NOTE: Signal the main loop because the config watcher keeps the channel open.
                let _ = listener_tx.send(AppEvent::ListenerStopped);
                result
            });
            let mut watcher =
                watch_current_config(&path, loaded.config(), generated.as_ref(), tx.clone())?;
            let mut last_window: Option<wm::Window> = None;
            let mut last_rules = Vec::new();
            let mut last_reload_error: Option<String> = None;
            let mut pending = None;
            focus_window(
                initial_window,
                loaded.config(),
                composer_changed,
                generated.as_mut(),
                &mut kanata,
                &mut last_window,
                &mut last_rules,
            );
            loop {
                running_kanata.ensure_running()?;
                let event = match pending.take() {
                    Some(event) => event,
                    None => match rx.recv_timeout(Duration::from_secs(1)) {
                        Ok(event) => event,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => bail!("event channel closed"),
                    },
                };
                match event {
                    AppEvent::ConfigChanged => {
                        // NOTE: Coalesce save bursts so partially written files are not parsed.
                        loop {
                            match rx.recv_timeout(Duration::from_millis(50)) {
                                Ok(AppEvent::ConfigChanged) => {}
                                Ok(event) => {
                                    pending = Some(event);
                                    break;
                                }
                                Err(RecvTimeoutError::Timeout) => break,
                                Err(RecvTimeoutError::Disconnected) => {
                                    bail!("event channel closed")
                                }
                            }
                        }
                        match loaded.refresh(&path) {
                            Ok(true) => {
                                last_reload_error = None;
                                log::info!("config reloaded: {}", path.display());
                                ensure_generated_or_log(loaded.config(), &mut generated);
                                let composer_changed = ensure_composer_or_log(loaded.config());
                                let _previous_watcher = std::mem::replace(
                                    &mut watcher,
                                    watch_current_config(
                                        &path,
                                        loaded.config(),
                                        generated.as_ref(),
                                        tx.clone(),
                                    )?,
                                );
                                if let Some(win) = last_window.take() {
                                    last_rules.clear();
                                    focus_window(
                                        win,
                                        loaded.config(),
                                        composer_changed,
                                        generated.as_mut(),
                                        &mut kanata,
                                        &mut last_window,
                                        &mut last_rules,
                                    );
                                }
                            }
                            Ok(false) => last_reload_error = None,
                            Err(e) => {
                                let msg =
                                    format!("config reload failed, keeping previous config: {e:#}");
                                if last_reload_error.as_deref() != Some(&msg) {
                                    log::error!("{msg}");
                                    last_reload_error = Some(msg);
                                }
                            }
                        }
                    }
                    AppEvent::ComposerSourceChanged => {
                        if ensure_composer_or_log(loaded.config()) {
                            if let Some(win) = last_window.clone() {
                                focus_window(
                                    win,
                                    loaded.config(),
                                    true,
                                    generated.as_mut(),
                                    &mut kanata,
                                    &mut last_window,
                                    &mut last_rules,
                                );
                            }
                        }
                    }
                    AppEvent::KanataConfigChanged => {
                        ensure_generated_or_log(loaded.config(), &mut generated);
                        let _previous_watcher = std::mem::replace(
                            &mut watcher,
                            watch_current_config(
                                &path,
                                loaded.config(),
                                generated.as_ref(),
                                tx.clone(),
                            )?,
                        );
                        if let Some(win) = last_window.clone() {
                            focus_window(
                                win,
                                loaded.config(),
                                true,
                                generated.as_mut(),
                                &mut kanata,
                                &mut last_window,
                                &mut last_rules,
                            );
                        }
                    }
                    AppEvent::Window(win) => {
                        if last_window.as_ref() == Some(&win) {
                            continue;
                        }
                        ensure_generated_or_log(loaded.config(), &mut generated);
                        focus_window(
                            win,
                            loaded.config(),
                            false,
                            generated.as_mut(),
                            &mut kanata,
                            &mut last_window,
                            &mut last_rules,
                        );
                    }
                    AppEvent::ConfigWatchError(error) => {
                        log::error!("config watcher error: {error}")
                    }
                    AppEvent::ListenerStopped => {
                        return match listener.join() {
                            Ok(Ok(())) => bail!("window listener stopped"),
                            Ok(Err(e)) => Err(e),
                            Err(_) => bail!("window listener panicked"),
                        };
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        log::error!("{e:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify_event(paths: &[&str]) -> notify::Event {
        let mut event = notify::Event::new(notify::EventKind::Any);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        event
    }

    #[test]
    fn config_events_are_filtered_by_filename() {
        let target = OsStr::new("kanman.toml");
        assert!(config_event_matches(
            &notify_event(&["/tmp/kanata/kanman.toml"]),
            Some(target)
        ));
        assert!(!config_event_matches(
            &notify_event(&["/tmp/kanata/other.toml"]),
            Some(target)
        ));
        assert!(config_event_matches(
            &notify_event(&["/tmp/kanata/kanman.toml.tmp", "/tmp/kanata/kanman.toml"]),
            Some(target)
        ));
        assert!(config_event_matches(&notify_event(&[]), Some(target)));
    }

    #[test]
    fn composer_events_match_configured_file_or_top_level_toml() {
        let file = Path::new("/tmp/composer/one.toml");
        assert!(composer_event_matches(
            &notify_event(&["/tmp/composer/one.toml"]),
            Some(file)
        ));
        assert!(!composer_event_matches(
            &notify_event(&["/tmp/composer/two.toml"]),
            Some(file)
        ));
        let root =
            std::env::temp_dir().join(format!("kanman-composer-watch-{}", std::process::id()));
        let dir = root.join("sources");
        std::fs::create_dir_all(&dir).unwrap();
        let one = dir.join("one.toml");
        let notes = dir.join("notes.txt");
        let nested = dir.join("nested/one.toml");
        assert!(composer_event_matches(
            &notify_event(&[one.to_str().unwrap()]),
            Some(&dir)
        ));
        assert!(!composer_event_matches(
            &notify_event(&[notes.to_str().unwrap()]),
            Some(&dir)
        ));
        assert!(!composer_event_matches(
            &notify_event(&[nested.to_str().unwrap()]),
            Some(&dir)
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn config_watcher_notifies_on_save() {
        let dir = std::env::temp_dir().join(format!("kanman-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kanman.toml");
        std::fs::write(&path, "default_layer = \"base\"\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _watcher = watch_config(&path, &[], None, tx).unwrap();

        std::fs::write(&path, "default_layer = \"web\"\n").unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            AppEvent::ConfigChanged
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_watcher_notifies_on_included_kanata_save() {
        let dir =
            std::env::temp_dir().join(format!("kanman-watch-includes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kanman.toml");
        let included_path = dir.join("layers.kbd");
        std::fs::write(&path, "stub").unwrap();
        std::fs::write(&included_path, "(deflayermap (vim) h left)\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _watcher = watch_config(&path, std::slice::from_ref(&included_path), None, tx).unwrap();

        std::fs::write(&included_path, "(deflayermap (vim) h right)\n").unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            AppEvent::KanataConfigChanged
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_config_preserves_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("kanman-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kanman.toml");
        std::fs::write(&path, "custom config\n").unwrap();

        init_config(&path).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "custom config\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn systemd_arguments_escape_special_characters() {
        assert_eq!(
            systemd_argument(OsStr::new(r#"a b%$"c\\d"#)).unwrap(),
            r#""a b%%$$\"c\\\\d""#
        );
    }

    #[test]
    fn generated_service_uses_selected_executable_config_and_port() {
        let unit = service_unit_contents(
            Path::new("/opt/Kanman Tools/kanman"),
            Path::new("/tmp/user config.toml"),
            SocketAddr::from(([127, 0, 0, 1], 12000)),
        )
        .unwrap();

        assert!(unit.contains(
            r#"ExecStart="/opt/Kanman Tools/kanman" --port "127.0.0.1:12000" --config "/tmp/user config.toml""#
        ));
        assert!(service_uses_settings(
            &unit,
            Path::new("/tmp/user config.toml"),
            SocketAddr::from(([127, 0, 0, 1], 12000)),
        )
        .unwrap());
        assert!(!service_uses_settings(
            &unit,
            Path::new("/tmp/other.toml"),
            SocketAddr::from(([127, 0, 0, 1], 12000)),
        )
        .unwrap());
        assert!(!service_uses_settings(
            &unit,
            Path::new("/tmp/user config.toml"),
            SocketAddr::from(([127, 0, 0, 1], 10000)),
        )
        .unwrap());
    }

    #[test]
    fn existing_default_service_matches_default_config_and_port() {
        let config_path = default_config();
        let unit = service_unit_contents(
            Path::new("/opt/kanman"),
            &config_path,
            SocketAddr::from(([127, 0, 0, 1], 10000)),
        )
        .unwrap();

        assert!(service_uses_settings(
            &unit,
            &config_path,
            SocketAddr::from(([127, 0, 0, 1], 10000)),
        )
        .unwrap());
    }

    #[test]
    fn cli_subcommands_accept_global_options() {
        let args = Args::try_parse_from(["kanman", "-p", "5829", "layer"]).unwrap();
        assert_eq!(args.port.port(), 5829);
        assert!(matches!(
            args.command,
            Some(AppCommand::Layer { name: None })
        ));

        let args = Args::try_parse_from(["kanman", "layer", "--port", "5829"]).unwrap();
        assert_eq!(args.port.port(), 5829);

        let args = Args::try_parse_from(["kanman", "key", "caps"]).unwrap();
        assert!(matches!(
            args.command,
            Some(AppCommand::Key { name, action }) if name == "caps" && action == "tap"
        ));

        let args = Args::try_parse_from(["kanman", "doctor", "--port", "5829"]).unwrap();
        assert_eq!(args.port.port(), 5829);
        assert!(matches!(args.command, Some(AppCommand::Doctor)));
    }

    #[test]
    fn merges_key_overrides_and_layers_for_overlapping_rules() {
        let config = config::parse(
            r#"
                kanata_config = "/tmp/config.kbd"

                [[rules]]
                class = "^[Ww]aydroid$"
                layer = "exact"
                [rules.keys.alt_layer]
                "[" = "(cmd back)"
                h = "(cmd exact-h)"

                [[rules]]
                class = "^[Ww]aydroid.*"
                layer = "wild"
                [rules.keys.alt_layer]
                "]" = "(cmd home)"
                h = "(cmd wild-h)"
            "#,
            &[],
        )
        .unwrap();
        let win = |class: &str| wm::Window {
            class: class.into(),
            title: "x".into(),
        };

        let exact = config::matching(&config.rules, &win("Waydroid"));
        assert_eq!(exact, vec![0, 1]);
        assert_eq!(active_layer(&config, &exact), Some("exact"));
        let overrides = merged_overrides(&config.rules, &exact);
        assert_eq!(overrides["alt_layer"]["["], "(cmd back)");
        assert_eq!(overrides["alt_layer"]["]"], "(cmd home)");
        assert_eq!(overrides["alt_layer"]["h"], "(cmd exact-h)");

        let wildcard = config::matching(&config.rules, &win("Waydroid.Game"));
        assert_eq!(wildcard, vec![1]);
        assert_eq!(active_layer(&config, &wildcard), Some("wild"));
        let overrides = merged_overrides(&config.rules, &wildcard);
        assert_eq!(overrides["alt_layer"]["]"], "(cmd home)");
        assert_eq!(overrides["alt_layer"]["h"], "(cmd wild-h)");
        assert!(!overrides["alt_layer"].contains_key("["));
    }
}
