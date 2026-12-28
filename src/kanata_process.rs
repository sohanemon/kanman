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

impl RunningKanata {
    pub fn ensure_running(&mut self) -> Result<()> {
        if let Some(status) = self
            .child
            .try_wait()
            .context("cannot check Kanata process status")?
        {
            bail!("Kanata exited unexpectedly: {status}");
        }
        Ok(())
    }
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
    check(active_config)?;
    println!("kanman: replacing any running Kanman process");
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

pub fn check(config: &Path) -> Result<()> {
    let status = Command::new("kanata")
        .arg("--check")
        .arg("--cfg")
        .arg(config)
        .status()
        .context("cannot run `kanata --check`")?;
    if !status.success() {
        bail!(
            "kanata --check failed for {} with {status}",
            config.display()
        );
    }
    Ok(())
}

fn stop_existing() -> Result<()> {
    // NOTE: Stop old Kanman first so it cannot interfere or leave a zombie Kanata behind.
    stop_processes("kanman", Some(std::process::id()))?;
    println!("kanman: replacing any running Kanata process");
    stop_processes("kanata", None)?;
    Ok(())
}

fn stop_processes(name: &str, excluded_pid: Option<u32>) -> Result<()> {
    let mut pids = process_ids(name)?;
    if let Some(excluded_pid) = excluded_pid {
        pids.retain(|pid| *pid != excluded_pid);
    }
    pids.retain(|pid| process_running(*pid));
    if pids.is_empty() {
        return Ok(());
    }
    for pid in &pids {
        send_signal(*pid, "-TERM")?;
    }
    if wait_until_stopped(&pids, STOP_TIMEOUT) {
        return Ok(());
    }
    for pid in &pids {
        if process_running(*pid) {
            send_signal(*pid, "-KILL")?;
        }
    }
    if wait_until_stopped(&pids, STOP_TIMEOUT) {
        return Ok(());
    }
    bail!(
        "{name} process did not stop after SIGTERM and SIGKILL: {:?}",
        pids.into_iter()
            .filter(|pid| process_running(*pid))
            .collect::<Vec<_>>()
    );
}

fn process_ids(name: &str) -> Result<Vec<u32>> {
    let output = Command::new("pgrep")
        .args(["-x", name])
        .output()
        .with_context(|| format!("cannot run `pgrep` to find {name} processes"))?;
    if output.status.code() == Some(1) {
        return Ok(Vec::new());
    }
    if !output.status.success() {
        bail!(
            "could not list {name} processes: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse_pids(&output.stdout)
}

fn parse_pids(output: &[u8]) -> Result<Vec<u32>> {
    let mut pids = Vec::new();
    for line in String::from_utf8_lossy(output).lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        pids.push(
            line.parse::<u32>()
                .with_context(|| format!("invalid process id '{line}' from `pgrep`"))?,
        );
    }
    Ok(pids)
}

fn process_running(pid: u32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some((_, fields)) = stat.rsplit_once(')') else {
        return true;
    };
    // NOTE: Zombies still make `kill -0` succeed but are already stopped.
    !matches!(fields.split_whitespace().next(), Some("Z" | "X" | "x"))
}

fn send_signal(pid: u32, signal: &str) -> Result<()> {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .status()
        .with_context(|| format!("cannot run `kill {signal}` for process {pid}"))?;
    if !status.success() && process_running(pid) {
        bail!("could not send {signal} to process {pid}: {status}");
    }
    Ok(())
}

fn wait_until_stopped(pids: &[u32], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pids.iter().all(|pid| !process_running(*pid)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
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
    use super::{parse_pids, process_running, start_args};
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

    #[test]
    fn parses_pgrep_output() {
        assert_eq!(parse_pids(b"123\n456\n").unwrap(), [123, 456]);
        assert!(parse_pids(b"").unwrap().is_empty());
        assert!(parse_pids(b"not-a-pid\n").is_err());
    }

    #[test]
    fn detects_current_process_as_running() {
        assert!(process_running(std::process::id()));
        assert!(!process_running(u32::MAX));
    }

    #[test]
    fn reports_when_managed_kanata_exits() {
        let child = std::process::Command::new("sh")
            .args(["-c", "exit 7"])
            .spawn()
            .unwrap();
        let mut running = super::RunningKanata { child };
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(running
            .ensure_running()
            .unwrap_err()
            .to_string()
            .contains("Kanata exited unexpectedly"));
    }
}
