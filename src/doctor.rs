use crate::{config, kanata::Kanata, kanata_process, kbd, wm};
use anyhow::{bail, Context, Result};
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

pub fn run(config_path: &Path, port: SocketAddr) -> Result<()> {
    let mut errors = 0;
    let mut warnings = 0;
    let loaded = match config::ConfigFile::load(config_path, &[]) {
        Ok(loaded) => {
            ok(
                "Kanman config",
                &format!("{} parses", config_path.display()),
            );
            loaded
        }
        Err(error) => {
            fail("Kanman config", &format!("{error:#}"));
            bail!("doctor found an invalid Kanman config");
        }
    };
    let config = loaded.config();

    let kanata_config = config.kanata_config.as_deref();
    match kanata_config {
        Some(path) if path.is_file() => ok("Kanata source", &path.display().to_string()),
        Some(path) => {
            fail(
                "Kanata source",
                &format!("{} is not a file", path.display()),
            );
            errors += 1;
        }
        None => {
            fail("Kanata source", "kanata_config is not configured");
            errors += 1;
        }
    }

    let composer_source = config.composer.source.clone().or_else(|| {
        kanata_config.and_then(|path| {
            let source = config::parent_or_current(path).join("composer");
            source.exists().then_some(source)
        })
    });
    if let Some(source) = &composer_source {
        if source.is_dir() || source.is_file() {
            ok("Composer source", &source.display().to_string());
            match crate::composer::validate_source(source, &config.composer) {
                Ok(()) => ok("Composer syntax", "source parses and triggers are valid"),
                Err(error) => {
                    fail("Composer syntax", &format!("{error:#}"));
                    errors += 1;
                }
            }
        } else {
            fail(
                "Composer source",
                &format!("{} does not exist", source.display()),
            );
            errors += 1;
        }
    } else {
        ok("Composer source", "not configured");
    }

    if let Some(source) = kanata_config.filter(|path| path.is_file()) {
        let has_overrides = config.rules.iter().any(|rule| !rule.keys.is_empty());
        let needs_generated = has_overrides || composer_source.is_some();
        let generated = kbd::generated_path(source);
        let check_path = if needs_generated && generated.is_file() {
            ok("Generated Kanata config", &generated.display().to_string());
            generated.as_path()
        } else {
            if needs_generated {
                warn(
                    "Generated Kanata config",
                    &format!(
                        "{} is missing; Kanman will generate it on start",
                        generated.display()
                    ),
                );
                warnings += 1;
            }
            source
        };
        match kanata_process::check(check_path) {
            Ok(()) => ok("Kanata syntax", &check_path.display().to_string()),
            Err(error) => {
                fail("Kanata syntax", &format!("{error:#}"));
                errors += 1;
            }
        }
        if composer_source.is_some() {
            let output = crate::composer::output_path(source);
            if output.is_file() {
                ok("Generated composer", &output.display().to_string());
            } else {
                warn(
                    "Generated composer",
                    &format!(
                        "{} is missing; Kanman will generate it on start",
                        output.display()
                    ),
                );
                warnings += 1;
            }
        }
    }

    check_service("enabled", "is-enabled", &mut warnings);
    let service_active = check_service("active", "is-active", &mut warnings);

    let mut kanata = Kanata::new(port);
    let startup_grace = if service_active {
        Duration::from_secs(5)
    } else {
        Duration::ZERO
    };
    match wait_for_kanata(&mut kanata, startup_grace) {
        Ok(layers) => {
            match config::ConfigFile::load(config_path, &layers) {
                Ok(_) => ok(
                    "Kanman layer references",
                    "valid against the running Kanata config",
                ),
                Err(error) => {
                    fail("Kanman layer references", &format!("{error:#}"));
                    errors += 1;
                }
            }
            match kanata.current_layer_name() {
                Ok(layer) => ok(
                    "Kanata runtime",
                    &format!(
                        "connected on {port}; layer '{layer}', {} layers",
                        layers.len()
                    ),
                ),
                Err(error) => {
                    warn(
                        "Kanata runtime",
                        &format!("connected on {port}, but layer query failed: {error:#}"),
                    );
                    warnings += 1;
                }
            }
        }
        Err(error) => {
            warn(
                "Kanata runtime",
                &format!("not reachable on {port}: {error:#}"),
            );
            warnings += 1;
        }
    }

    match wm::Wm::detect().and_then(|wm| wm.active_window()) {
        Ok(window) => ok(
            "Window detection",
            &format!("class '{}', title '{}'", window.class, window.title),
        ),
        Err(error) => {
            warn("Window detection", &format!("{error:#}"));
            warnings += 1;
        }
    }

    log::info!("doctor summary: {errors} error(s), {warnings} warning(s)");
    if errors > 0 {
        bail!("doctor found {errors} problem(s)");
    }
    Ok(())
}

fn wait_for_kanata(kanata: &mut Kanata, startup_grace: Duration) -> Result<Vec<String>> {
    let deadline = Instant::now() + startup_grace;
    loop {
        match kanata.layer_names() {
            Ok(layers) => return Ok(layers),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn check_service(label: &str, command: &str, warnings: &mut usize) -> bool {
    match systemctl(&["--user", command, "kanman.service"]) {
        Ok(output) if output.status.success() => {
            let state = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if (label == "enabled" && state == "enabled")
                || (label == "active" && state == "active")
            {
                ok(&format!("Kanman service {label}"), &state);
                true
            } else {
                warn(&format!("Kanman service {label}"), &state);
                *warnings += 1;
                false
            }
        }
        Ok(output) => {
            let detail = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let detail = if detail.is_empty() {
                String::from_utf8_lossy(&output.stderr).trim().to_owned()
            } else {
                detail
            };
            warn(&format!("Kanman service {label}"), &detail);
            *warnings += 1;
            false
        }
        Err(error) => {
            warn(&format!("Kanman service {label}"), &format!("{error:#}"));
            *warnings += 1;
            false
        }
    }
}

fn systemctl(args: &[&str]) -> Result<std::process::Output> {
    Command::new("systemctl")
        .args(args)
        .output()
        .with_context(|| format!("cannot run `systemctl {}`", args.join(" ")))
}

fn ok(label: &str, detail: &str) {
    log::info!("{label}: {detail}");
}

fn warn(label: &str, detail: &str) {
    log::warn!("{label}: {detail}");
}

fn fail(label: &str, detail: &str) {
    log::error!("{label}: {detail}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn generated_config_path_is_sibling_to_kanata_source() {
        let source = PathBuf::from("/tmp/config.kbd");
        assert_eq!(
            kbd::generated_path(&source),
            PathBuf::from("/tmp/.kanman/kanman.gen.kbd")
        );
    }
}
