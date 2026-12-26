mod config;
mod kanata;
mod kbd;
mod wm;

use anyhow::{bail, Context, Result};
use clap::{ArgAction, Parser, Subcommand};
use kanata::Kanata;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::ffi::OsStr;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

#[derive(Subcommand)]
enum AppCommand {
    /// Create a starter config file without overwriting an existing config.
    Init,
    /// Generate the Kanata config copy required for key overrides.
    Generate,
    /// List Kanata layers as JSON.
    Layers,
    /// Show the current layer, or switch to NAME.
    Layer { name: Option<String> },
    /// Show details for the current layer.
    Info,
    /// Trigger a Kanata fake key.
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
    /// More logs (-v info, -vv debug).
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

fn default_config() -> PathBuf {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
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
# NOTE: Set this only when using per-app key overrides.
# kanata_config = "~/.config/kanata/config.kbd"
# NOTE: Run `kanman generate` and pass the generated --cfg path to Kanata first.
#
# NOTE: Uncomment and customize a rule to enable behavior.
# [[rules]]
# class = "^firefox$"
# layer = "web"
# on_enter = { cmd = "notify-send 'Entered Firefox'" }
# on_leave = { cmd = "notify-send 'Left Firefox'" }
#
# NOTE: Key actions can target deflayermap blocks in this file or a direct include.
# They are copied into generated files; source files are never edited.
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
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create config {}", path.display()))?;
    file.write_all(EXAMPLE.as_bytes())
        .with_context(|| format!("cannot write config {}", path.display()))?;
    println!("initialized config {}", path.display());
    Ok(())
}

fn generate_config(path: &Path) -> Result<()> {
    let config = config::ConfigFile::load(path, &[])?;
    if !config
        .config()
        .rules
        .iter()
        .any(|rule| !rule.keys.is_empty())
    {
        bail!("no rule uses keys; add a [rules.keys.<layer>] table first");
    }
    let source_path = config
        .config()
        .kanata_config
        .as_deref()
        .context("kanata_config is required when a rule uses keys")?;
    validate_rule_overrides(source_path, &config.config().rules)?;
    let generated_path = kbd::generated_path(source_path);
    let previous = match std::fs::read_to_string(&generated_path) {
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
    let previous_sidecar = previous
        .as_deref()
        .and_then(|text| kbd::sidecar_dir(&generated_path, text));
    let include_dir_name = kbd::next_include_dir_name();
    let rendered = kbd::render_project(source_path, &kbd::Overrides::new(), &include_dir_name)?;
    let new_sidecar = kbd::write_project(&generated_path, &rendered)?;
    if let Some(previous_sidecar) = previous_sidecar {
        if Some(&previous_sidecar) != new_sidecar.as_ref() {
            if let Err(error) = kbd::cleanup_sidecar(&previous_sidecar) {
                log::warn!("{error:#}");
            }
        }
    }
    println!("generated {}", generated_path.display());
    Ok(())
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
    if generated.is_some() || !config.rules.iter().any(|rule| !rule.keys.is_empty()) {
        return Ok(());
    }
    let source_path = config
        .kanata_config
        .as_deref()
        .context("kanata_config is required when a rule uses keys")?;
    let manager = kbd::GeneratedConfig::open(source_path)?;
    validate_rule_overrides(source_path, &config.rules)?;
    *generated = Some(manager);
    Ok(())
}

fn ensure_generated_or_log(config: &config::Config, generated: &mut Option<kbd::GeneratedConfig>) {
    if let Err(error) = ensure_generated(config, generated) {
        log::error!("cannot prepare key overrides: {error:#}");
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

fn focus_window(
    win: wm::Window,
    config: &config::Config,
    config_path: &Path,
    mut generated: Option<&mut kbd::GeneratedConfig>,
    kanata: &mut Kanata,
    last_window: &mut Option<wm::Window>,
    last_rule: &mut Option<usize>,
) {
    log::info!("window: {win:?}");
    let found = config::find(&config.rules, &win);
    let entered = found != *last_rule;
    let result = (|| -> Result<()> {
        if let Some(previous) = (*last_rule).filter(|previous| Some(*previous) != found) {
            if let Some(actions) = &config.rules[previous].on_leave {
                run_actions(actions, kanata)?;
            }
        }
        let mut did_reload = false;
        let layer_before_reload = if generated.is_some() {
            Some(kanata.current_layer_name()?)
        } else {
            None
        };
        let key_source_path = config
            .kanata_config
            .clone()
            .or_else(|| {
                generated
                    .as_ref()
                    .map(|generated| generated.source_path().to_owned())
            })
            .unwrap_or_else(|| config_path.to_owned());
        if let Some(generated) = generated.as_mut() {
            let overrides = found
                .map(|index| config.rules[index].keys.clone())
                .unwrap_or_default();
            match generated.apply(&key_source_path, &overrides, false, |file_reload, path| {
                if file_reload {
                    kanata.reload_file(path)
                } else {
                    kanata.reload_current()
                }
            }) {
                Ok(reloaded) => did_reload = reloaded,
                Err(error) => {
                    log::error!("key override update failed; keeping last good config: {error:#}")
                }
            }
        }
        if did_reload {
            let restore_layer = found
                .and_then(|index| config.rules[index].layer.as_deref())
                .or_else(|| {
                    found
                        .is_none()
                        .then_some(config.default_layer.as_deref())
                        .flatten()
                })
                .or(layer_before_reload.as_deref());
            if let Some(layer) = restore_layer {
                kanata.change_layer(layer)?;
            }
            if !entered {
                if let Some(actions) = found.and_then(|index| config.rules[index].on_enter.as_ref())
                {
                    reapply_held_fake_key(actions, kanata)?;
                }
            }
        }
        if let Some(i) = found {
            let rule = &config.rules[i];
            if let Some(layer) = &rule.layer {
                kanata.change_layer(layer)?;
            }
            if entered {
                if let Some(actions) = &rule.on_enter {
                    run_actions(actions, kanata)?;
                }
            }
        } else if let Some(layer) = &config.default_layer {
            kanata.change_layer(layer)?;
        }
        Ok(())
    })();
    match result {
        // NOTE: Stay alive if kanata restarts; retry on the next focus change.
        Err(e) => log::error!("{e:#}"),
        Ok(()) => {
            *last_window = Some(win);
            *last_rule = found;
        }
    }
}

fn key_config_paths(
    config: &config::Config,
    generated: Option<&kbd::GeneratedConfig>,
) -> Vec<PathBuf> {
    let source_path = if config.rules.iter().any(|rule| !rule.keys.is_empty()) {
        config.kanata_config.as_deref()
    } else {
        generated.map(kbd::GeneratedConfig::source_path)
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

fn reapply_held_fake_key(actions: &config::Actions, kanata: &mut Kanata) -> Result<()> {
    let Some((name, action)) = &actions.fake_key else {
        return Ok(());
    };
    let parsed = config::action(action)?;
    if matches!(
        parsed,
        kanata_tcp_protocol::FakeKeyActionMessage::Press
            | kanata_tcp_protocol::FakeKeyActionMessage::Toggle
    ) {
        kanata.fake_key(name, parsed)?;
    }
    Ok(())
}

fn run_actions(actions: &config::Actions, kanata: &mut Kanata) -> Result<()> {
    if let Some(cmd) = &actions.cmd {
        run_cmd(cmd.clone());
    }
    if let Some((name, action)) = &actions.fake_key {
        kanata.fake_key(name, config::action(action)?)?;
    }
    Ok(())
}

enum AppEvent {
    Window(wm::Window),
    ConfigChanged,
    KanataConfigChanged,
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

fn watch_config(
    path: &Path,
    kanata_paths: &[PathBuf],
    tx: mpsc::Sender<AppEvent>,
) -> Result<RecommendedWatcher> {
    let target = path.file_name().map(ToOwned::to_owned);
    let kanata_targets = kanata_paths
        .iter()
        .filter_map(|path| path.file_name().map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    let mut parents = vec![path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_owned()];
    for kanata_path in kanata_paths {
        let parent = kanata_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_owned();
        if !parents.contains(&parent) {
            parents.push(parent);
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

fn run() -> Result<()> {
    let args = Args::parse();
    let level = if args.quiet {
        log::LevelFilter::Error
    } else {
        match args.verbose {
            0 => log::LevelFilter::Warn,
            1 => log::LevelFilter::Info,
            _ => log::LevelFilter::Debug,
        }
    };
    env_logger::Builder::new().filter_level(level).init();

    let mut kanata = Kanata::new(args.port);
    match args.command {
        Some(AppCommand::Init) => init_config(&args.config.unwrap_or_else(default_config))?,
        Some(AppCommand::Generate) => generate_config(&args.config.unwrap_or_else(default_config))?,
        Some(AppCommand::Layers) => {
            println!("{}", serde_json::to_string(&kanata.layer_names()?)?);
        }
        Some(AppCommand::Layer { name: Some(layer) }) => kanata.change_layer(&layer)?,
        Some(AppCommand::Layer { name: None }) => println!("{}", kanata.current_layer_name()?),
        Some(AppCommand::Info) => println!("{}", kanata.current_layer_info()?),
        Some(AppCommand::Key { name, action }) => {
            kanata.fake_key(&name, config::action(&action)?)?;
        }
        Some(AppCommand::Window { delay }) => {
            std::thread::sleep(Duration::from_secs(delay.unwrap_or_default()));
            println!("{:?}", wm::Wm::detect()?.active_window()?);
        }
        None => {
            let wm = wm::Wm::detect()?;
            let path = args.config.unwrap_or_else(default_config);
            let layers = kanata.layer_names()?;
            let mut loaded = config::ConfigFile::load(&path, &layers)?;
            let mut generated = None;
            ensure_generated(loaded.config(), &mut generated)?;
            let initial_window = wm.active_window()?;
            if let Some(generated) = &mut generated {
                let previous_layer = kanata.current_layer_name()?;
                let initial_rule = config::find(&loaded.config().rules, &initial_window);
                let overrides = initial_rule
                    .map(|index| loaded.config().rules[index].keys.clone())
                    .unwrap_or_default();
                if let Err(error) = generated.apply(
                    loaded
                        .config()
                        .kanata_config
                        .as_deref()
                        .context("kanata_config is required when a rule uses keys")?,
                    &overrides,
                    true,
                    |_, path| kanata.reload_file(path),
                ) {
                    log::error!("initial generated config reload failed; keeping last good config: {error:#}");
                } else {
                    let restore_layer = initial_rule
                        .and_then(|index| loaded.config().rules[index].layer.as_deref())
                        .or_else(|| {
                            initial_rule
                                .is_none()
                                .then_some(loaded.config().default_layer.as_deref())
                                .flatten()
                        })
                        .unwrap_or(&previous_layer);
                    if let Err(error) = kanata.change_layer(restore_layer) {
                        log::error!(
                            "cannot restore layer after generated config reload: {error:#}"
                        );
                    }
                }
            }
            println!("kanman: watching window focus (press Ctrl+C to stop)");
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
            let mut watcher = watch_config(
                &path,
                &key_config_paths(loaded.config(), generated.as_ref()),
                tx.clone(),
            )?;
            let mut last_window: Option<wm::Window> = None;
            let mut last_rule = None;
            let mut last_reload_error: Option<String> = None;
            let mut pending = None;
            focus_window(
                initial_window,
                loaded.config(),
                &path,
                generated.as_mut(),
                &mut kanata,
                &mut last_window,
                &mut last_rule,
            );
            loop {
                let event = match pending.take() {
                    Some(event) => event,
                    None => match rx.recv() {
                        Ok(event) => event,
                        Err(_) => bail!("event channel closed"),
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
                                let _previous_watcher = std::mem::replace(
                                    &mut watcher,
                                    watch_config(
                                        &path,
                                        &key_config_paths(loaded.config(), generated.as_ref()),
                                        tx.clone(),
                                    )?,
                                );
                                if let Some(win) = last_window.take() {
                                    last_rule = None;
                                    focus_window(
                                        win,
                                        loaded.config(),
                                        &path,
                                        generated.as_mut(),
                                        &mut kanata,
                                        &mut last_window,
                                        &mut last_rule,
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
                    AppEvent::KanataConfigChanged => {
                        ensure_generated_or_log(loaded.config(), &mut generated);
                        let _previous_watcher = std::mem::replace(
                            &mut watcher,
                            watch_config(
                                &path,
                                &key_config_paths(loaded.config(), generated.as_ref()),
                                tx.clone(),
                            )?,
                        );
                        if let Some(win) = last_window.clone() {
                            focus_window(
                                win,
                                loaded.config(),
                                &path,
                                generated.as_mut(),
                                &mut kanata,
                                &mut last_window,
                                &mut last_rule,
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
                            &path,
                            generated.as_mut(),
                            &mut kanata,
                            &mut last_window,
                            &mut last_rule,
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
        eprintln!("kanman: {e:#}");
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
    fn config_watcher_notifies_on_save() {
        let dir = std::env::temp_dir().join(format!("kanman-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kanman.toml");
        std::fs::write(&path, "default_layer = \"base\"\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _watcher = watch_config(&path, &[], tx).unwrap();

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
        let _watcher = watch_config(&path, std::slice::from_ref(&included_path), tx).unwrap();

        std::fs::write(&included_path, "(deflayermap (vim) h right)\n").unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            AppEvent::KanataConfigChanged
        ));
        let _ = std::fs::remove_dir_all(&dir);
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
    }
}
