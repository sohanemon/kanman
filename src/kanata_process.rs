use crate::kanata::Kanata;
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

const START_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

pub struct RunningKanata {
    child: Child,
}

impl Drop for RunningKanata {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn restart(
    config: &Path,
    generated: Option<&Path>,
    port: SocketAddr,
) -> Result<(RunningKanata, Kanata)> {
    let generated = generated.filter(|path| path.is_file());
    let active_config = generated.unwrap_or(config);
    println!("kanman: validating {}", active_config.display());
    validate(active_config)?;
    println!("kanman: replacing any running Kanata process");
    stop_existing()?;
    println!("kanman: starting Kanata with {}", active_config.display());

    let child = Command::new("kanata")
        .args(start_args(config, generated, port))
        .spawn()
        .context("cannot start `kanata`; ensure it is installed and available on PATH")?;
    let mut running = RunningKanata { child };
    let mut client = Kanata::new(port);
    wait_until_ready(&mut running.child, &mut client, port)?;

    Ok((running, client))
}

fn validate(config: &Path) -> Result<()> {
    let status = Command::new("kanata")
        .arg("--check")
        .arg("--cfg")
        .arg(config)
        .status()
        .context("cannot run `kanata --check` before starting Kanata")?;
    if !status.success() {
        bail!(
            "Kanata config check failed for {} with {status}",
            config.display()
        );
    }
    Ok(())
}

fn stop_existing() -> Result<()> {
    let status = Command::new("pkill")
        .args(["-x", "kanata"])
        .status()
        .context("cannot run `pkill` to stop an existing Kanata process")?;
    if !status.success() && status.code() != Some(1) {
        bail!("could not stop existing Kanata process: {status}");
    }

    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        let status = Command::new("pkill")
            .args(["-0", "-x", "kanata"])
            .status()
            .context("cannot check whether the existing Kanata process stopped")?;
        if status.code() == Some(1) {
            return Ok(());
        }
        if !status.success() {
            bail!("could not verify that the existing Kanata process stopped: {status}");
        }
        if Instant::now() >= deadline {
            bail!(
                "existing Kanata process did not stop within {} seconds",
                STOP_TIMEOUT.as_secs()
            );
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn wait_until_ready(child: &mut Child, client: &mut Kanata, port: SocketAddr) -> Result<()> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if let Some(status) = child
            .try_wait()
            .context("cannot check Kanata startup status")?
        {
            bail!("Kanata exited before its TCP server became ready: {status}");
        }
        match client.layer_names() {
            Ok(_) => return Ok(()),
            Err(error) if Instant::now() >= deadline => bail!(
                "Kanata did not become ready on {port} within {} seconds: {error:#}",
                START_TIMEOUT.as_secs()
            ),
            Err(_) => thread::sleep(POLL_INTERVAL),
        }
    }
}

fn start_args(config: &Path, generated: Option<&Path>, port: SocketAddr) -> Vec<OsString> {
    let active_config = generated.unwrap_or(config);
    vec![
        OsString::from("--cfg"),
        active_config.as_os_str().to_owned(),
        OsString::from("-p"),
        OsString::from(port.to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::start_args;
    use std::net::SocketAddr;
    use std::path::Path;

    #[test]
    fn generated_config_replaces_source_config() {
        let args = start_args(
            Path::new("/config/config.kbd"),
            Some(Path::new("/config/.kanman/kanman.gen.kbd")),
            SocketAddr::from(([127, 0, 0, 1], 10000)),
        );
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(
            args,
            [
                "--cfg",
                "/config/.kanman/kanman.gen.kbd",
                "-p",
                "127.0.0.1:10000"
            ]
        );
    }

    #[test]
    fn source_config_is_loaded_when_no_generated_config_exists() {
        let args = start_args(
            Path::new("/config/config.kbd"),
            None,
            SocketAddr::from(([127, 0, 0, 1], 10000)),
        );
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(
            args,
            ["--cfg", "/config/config.kbd", "-p", "127.0.0.1:10000"]
        );
    }
}
