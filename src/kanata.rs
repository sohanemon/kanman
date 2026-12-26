use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub struct Kanata {
    addr: SocketAddr,
    stream: Option<TcpStream>,
    buf: Vec<u8>,
}

impl Kanata {
    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            stream: None,
            buf: Vec::new(),
        }
    }

    fn stream(&mut self) -> Result<&mut TcpStream> {
        if self.stream.is_none() {
            let s = TcpStream::connect(self.addr).with_context(|| {
                format!(
                    "cannot connect to kanata, is it running with `-p {}`?",
                    self.addr
                )
            })?;
            s.set_nodelay(true)?;
            self.buf.clear();
            self.stream = Some(s);
        }
        Ok(self.stream.as_mut().unwrap())
    }

    /// Drop pushed messages (e.g. LayerChange). Reconnect if kanata closed the socket.
    fn drain(&mut self) -> Result<()> {
        let Some(s) = self.stream.as_mut() else {
            return Ok(());
        };
        s.set_nonblocking(true)?;
        let mut chunk = [0u8; 1024];
        let closed = loop {
            match s.read(&mut chunk) {
                Ok(0) => break true,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break false,
                Err(_) => break true,
            }
        };
        s.set_nonblocking(false)?;
        if closed {
            self.stream = None;
            self.buf.clear();
        } else if let Some(i) = self.buf.iter().rposition(|&b| b == b'\n') {
            self.buf.drain(..=i);
        }
        Ok(())
    }

    fn send(&mut self, msg: Value) -> Result<()> {
        self.drain()?;
        log::debug!("-> {msg}");
        let line = format!("{msg}\n");
        self.stream()?.write_all(line.as_bytes())?;
        Ok(())
    }

    /// Send a request and wait for the reply with the given top-level key.
    fn request(&mut self, name: &str, reply: &str) -> Result<Value> {
        self.send(json!({ name: {} }))?;
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                if let Ok(mut v) = serde_json::from_slice::<Value>(&line) {
                    if let Some(body) = v.get_mut(reply) {
                        return Ok(body.take());
                    }
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("timed out waiting for {reply}");
            }
            let s = self.stream()?;
            s.set_read_timeout(Some(left))?;
            let mut chunk = [0u8; 1024];
            match s.read(&mut chunk) {
                Ok(0) => {
                    self.stream = None;
                    bail!("kanata closed the connection");
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn layer_names(&mut self) -> Result<Vec<String>> {
        let v = self.request("RequestLayerNames", "LayerNames")?;
        Ok(serde_json::from_value(v["names"].clone())?)
    }

    pub fn current_layer_name(&mut self) -> Result<String> {
        let v = self.request("RequestCurrentLayerName", "CurrentLayerName")?;
        Ok(v["name"].as_str().context("missing layer name")?.to_owned())
    }

    pub fn current_layer_info(&mut self) -> Result<Value> {
        self.request("RequestCurrentLayerInfo", "CurrentLayerInfo")
    }

    pub fn change_layer(&mut self, layer: &str) -> Result<()> {
        if self.current_layer_name()? != layer {
            self.send(json!({ "ChangeLayer": { "new": layer } }))?;
            log::info!("switched to layer '{layer}'");
        }
        Ok(())
    }

    pub fn fake_key(&mut self, name: &str, action: &str) -> Result<()> {
        self.send(json!({ "ActOnFakeKey": { "name": name, "action": action } }))
    }

    /// Not supported by kanata on Linux yet.
    pub fn set_mouse(&mut self, x: i32, y: i32) -> Result<()> {
        self.send(json!({ "SetMouse": { "x": x, "y": y } }))
    }
}
