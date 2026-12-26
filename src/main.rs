mod config;
mod kanata;
mod wm;

use anyhow::{Context, Result};
use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use kanata::Kanata;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Subcommand)]
enum AppCommand {
    /// Create a starter config file without overwriting an existing config.
    Init,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "UPPER")]
enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

/// App-aware kanata layer switcher
#[derive(Parser)]
#[command(version, disable_version_flag = true)]
struct Args {
    #[command(subcommand)]
    command: Option<AppCommand>,
    #[arg(long, value_enum, ignore_case = true, default_value = "WARNING")]
    log_level: Level,
    /// Log errors only
    #[arg(short, long)]
    quiet: bool,
    /// Log everything
    #[arg(short, long)]
    debug: bool,
    #[arg(long)]
    current_layer_name: bool,
    #[arg(long)]
    current_layer_info: bool,
    #[arg(long, num_args = 2, value_names = ["KEY_NAME", "ACTION"])]
    fake_key: Option<Vec<String>>,
    #[arg(long, value_name = "LAYER")]
    change_layer: Option<String>,
    /// Print kanata layers as JSON
    #[arg(short, long)]
    layers: bool,
    /// Kanata port or IP:PORT
    #[arg(short, long, default_value = "10000", value_parser = address)]
    port: SocketAddr,
    /// Config file (default: first existing supported XDG path)
    #[arg(short, long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    /// Print the focused window, optionally after SECONDS
    #[arg(short = 'w', long, value_name = "SECONDS", num_args = 0..=1, default_missing_value = "0")]
    current_window_info: Option<u64>,
    #[arg(short = 'v', long, action = ArgAction::Version)]
    version: Option<bool>,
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
# NOTE: Uncomment and customize a rule to enable behavior.
# [[rules]]
# class = "^firefox$"
# layer = "web"
# on_enter = { cmd = "notify-send 'Entered Firefox'" }
# on_leave = { cmd = "notify-send 'Left Firefox'" }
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

fn run_actions(actions: &config::Actions, kanata: &mut Kanata) -> Result<()> {
    if let Some(cmd) = &actions.cmd {
        run_cmd(cmd.clone());
    }
    if let Some((name, action)) = &actions.fake_key {
        kanata.fake_key(name, config::action(action)?)?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let args = Args::parse();
    let level = match (args.quiet, args.debug, args.log_level) {
        (true, ..) | (_, false, Level::Error) => log::LevelFilter::Error,
        (_, true, _) | (.., Level::Debug) => log::LevelFilter::Debug,
        (.., Level::Info) => log::LevelFilter::Info,
        (.., Level::Warning) => log::LevelFilter::Warn,
    };
    env_logger::Builder::new().filter_level(level).init();

    if let Some(AppCommand::Init) = args.command {
        return init_config(&args.config.unwrap_or_else(default_config));
    }

    let mut kanata = Kanata::new(args.port);

    if args.layers {
        println!("{}", serde_json::to_string(&kanata.layer_names()?)?);
    } else if let Some(layer) = &args.change_layer {
        kanata.change_layer(layer)?;
    } else if let Some(k) = &args.fake_key {
        kanata.fake_key(&k[0], config::action(&k[1])?)?;
    } else if args.current_layer_name {
        println!("{}", kanata.current_layer_name()?);
    } else if args.current_layer_info {
        println!("{}", kanata.current_layer_info()?);
    } else if let Some(secs) = args.current_window_info {
        std::thread::sleep(Duration::from_secs(secs));
        println!("{:?}", wm::Wm::detect()?.active_window()?);
    } else {
        let wm = wm::Wm::detect()?;
        let path = args.config.unwrap_or_else(default_config);
        let config = config::load(&path, &kanata.layer_names()?)?;
        println!("kanman: watching window focus (press Ctrl+C to stop)");
        let mut last_window = None;
        let mut last_rule = None;

        wm.listen(&mut |win| {
            if last_window.as_ref() == Some(&win) {
                return Ok(());
            }
            log::info!("window: {win:?}");
            let found = config::find(&config.rules, &win);
            let entered = found != last_rule;
            let result = (|| -> Result<()> {
                if let Some(previous) = last_rule.filter(|previous| Some(*previous) != found) {
                    if let Some(actions) = &config.rules[previous].on_leave {
                        run_actions(actions, &mut kanata)?;
                    }
                }
                if let Some(i) = found {
                    let rule = &config.rules[i];
                    if let Some(layer) = &rule.layer {
                        kanata.change_layer(layer)?;
                    }
                    if entered {
                        if let Some(actions) = &rule.on_enter {
                            run_actions(actions, &mut kanata)?;
                        }
                    }
                } else if let Some(layer) = &config.default_layer {
                    kanata.change_layer(layer)?;
                }
                Ok(())
            })();
            match result {
                // Stay alive if kanata restarts; retry on the next focus change.
                Err(e) => log::error!("{e:#}"),
                Ok(()) => {
                    last_window = Some(win);
                    last_rule = found;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("kanman: {e:#}");
        std::process::exit(1);
    }
}
