mod config;
mod kanata;
mod wm;

use anyhow::Result;
use clap::{ArgAction, Parser, ValueEnum};
use kanata::Kanata;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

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
    #[arg(long, value_enum, ignore_case = true, default_value = "WARNING")]
    log_level: Level,
    /// Log errors only
    #[arg(short, long)]
    quiet: bool,
    /// Log everything
    #[arg(short, long)]
    debug: bool,
    #[arg(long, num_args = 2, value_names = ["X", "Y"], allow_negative_numbers = true)]
    set_mouse: Option<Vec<i32>>,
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
    #[arg(short, long, value_name = "PATH")]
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

fn run() -> Result<()> {
    let args = Args::parse();
    let level = match (args.quiet, args.debug, args.log_level) {
        (true, ..) | (_, false, Level::Error) => log::LevelFilter::Error,
        (_, true, _) | (.., Level::Debug) => log::LevelFilter::Debug,
        (.., Level::Info) => log::LevelFilter::Info,
        (.., Level::Warning) => log::LevelFilter::Warn,
    };
    env_logger::Builder::new().filter_level(level).init();

    let mut kanata = Kanata::new(args.port);

    if args.layers {
        println!("{}", serde_json::to_string(&kanata.layer_names()?)?);
    } else if let Some(layer) = &args.change_layer {
        kanata.change_layer(layer)?;
    } else if let Some(p) = &args.set_mouse {
        kanata.set_mouse(p[0], p[1])?;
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
        let rules = config::load(&path, &kanata.layer_names()?)?;
        let mut last_window = None;
        let mut last_rule = None;

        wm.listen(&mut |win| {
            if last_window.as_ref() == Some(&win) {
                return Ok(());
            }
            log::info!("window: {win:?}");
            let found = config::find(&rules, &win);
            let entered = found != last_rule;
            let result = found.map_or(Ok(()), |i| {
                let rule = &rules[i];
                if let Some(layer) = &rule.layer {
                    kanata.change_layer(layer)?;
                }
                // Actions run on entering a rule, not on every title change.
                if entered {
                    if let Some(cmd) = &rule.cmd {
                        run_cmd(cmd.clone());
                    }
                    if let Some((name, action)) = &rule.fake_key {
                        kanata.fake_key(name, action)?;
                    }
                    if let Some((x, y)) = rule.set_mouse {
                        kanata.set_mouse(x, y)?;
                    }
                }
                Ok::<_, anyhow::Error>(())
            });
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
