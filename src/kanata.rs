use anyhow::{bail, Context, Result};
use kanata_tcp_protocol::{ClientMessage, FakeKeyActionMessage, ServerMessage, ServerResponse};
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

    fn send(&mut self, msg: ClientMessage) -> Result<()> {
        self.drain()?;
        let msg = serde_json::to_string(&msg)?;
        log::debug!("-> {msg}");
        let mut line = msg.into_bytes();
        line.push(b'\n');
        self.stream()?.write_all(&line)?;
        Ok(())
    }

    /// Send a request and wait for the reply message.
    fn request(&mut self, msg: ClientMessage) -> Result<ServerMessage> {
        self.send(msg)?;
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                // NOTE: Command acknowledgements use the "status" tag, not a message variant.
                if let Ok(response) = serde_json::from_slice::<ServerResponse>(&line) {
                    if let ServerResponse::Error { msg } = response {
                        bail!("kanata error: {msg}");
                    }
                    continue;
                }
                let Ok(parsed) = serde_json::from_slice::<ServerMessage>(&line) else {
                    continue;
                };
                match parsed {
                    ServerMessage::Error { msg } => bail!("kanata error: {msg}"),
                    // NOTE: Skip async pushes (e.g. LayerChange) until the reply arrives.
                    parsed @ (ServerMessage::LayerNames { .. }
                    | ServerMessage::CurrentLayerName { .. }
                    | ServerMessage::CurrentLayerInfo { .. }) => return Ok(parsed),
                    _ => {}
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("timed out waiting for kanata reply");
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

    fn reload(&mut self, command: ClientMessage) -> Result<()> {
        self.send(command)?;
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            while let Some(i) = self.buf.iter().position(|&byte| byte == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                if let Ok(response) = serde_json::from_slice::<ServerResponse>(&line) {
                    if let ServerResponse::Error { msg } = response {
                        bail!("kanata reload error: {msg}");
                    }
                    continue;
                }
                let Ok(parsed) = serde_json::from_slice::<ServerMessage>(&line) else {
                    continue;
                };
                match parsed {
                    ServerMessage::Error { msg } => bail!("kanata reload error: {msg}"),
                    ServerMessage::ReloadResult { ok: true, .. } => return Ok(()),
                    ServerMessage::ReloadResult {
                        ok: false,
                        timeout_ms,
                    } => bail!("kanata reload failed (timeout_ms={timeout_ms:?})"),
                    _ => {}
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("timed out waiting for kanata ReloadResult");
            }
            let stream = self.stream()?;
            stream.set_read_timeout(Some(left))?;
            let mut chunk = [0u8; 1024];
            match stream.read(&mut chunk) {
                Ok(0) => {
                    self.stream = None;
                    bail!("kanata closed the connection during reload");
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub fn reload_file(&mut self, path: &std::path::Path) -> Result<()> {
        self.reload(ClientMessage::ReloadFile {
            path: path.to_string_lossy().into_owned(),
            wait: Some(true),
            timeout_ms: Some(10_000),
        })
    }

    pub fn reload_current(&mut self) -> Result<()> {
        self.reload(ClientMessage::Reload {
            wait: Some(true),
            timeout_ms: Some(10_000),
        })
    }

    pub fn layer_names(&mut self) -> Result<Vec<String>> {
        match self.request(ClientMessage::RequestLayerNames {})? {
            ServerMessage::LayerNames { names } => Ok(names),
            _ => bail!("unexpected kanata reply"),
        }
    }

    pub fn current_layer_name(&mut self) -> Result<String> {
        match self.request(ClientMessage::RequestCurrentLayerName {})? {
            ServerMessage::CurrentLayerName { name } => Ok(name),
            _ => bail!("unexpected kanata reply"),
        }
    }

    pub fn current_layer_info(&mut self) -> Result<Value> {
        match self.request(ClientMessage::RequestCurrentLayerInfo {})? {
            ServerMessage::CurrentLayerInfo { name, cfg_text } => {
                Ok(json!({ "name": name, "cfg_text": cfg_text }))
            }
            _ => bail!("unexpected kanata reply"),
        }
    }

    pub fn change_layer(&mut self, layer: &str) -> Result<()> {
        if self.current_layer_name()? != layer {
            self.send(ClientMessage::ChangeLayer { new: layer.into() })?;
            log::info!("switched to layer '{layer}'");
        }
        Ok(())
    }

    pub fn fake_key(&mut self, name: &str, action: FakeKeyActionMessage) -> Result<()> {
        self.send(ClientMessage::ActOnFakeKey {
            name: name.into(),
            action,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn wire_format_matches_kanata_protocol() {
        let encode = |m: ClientMessage| serde_json::to_string(&m).unwrap();
        assert_eq!(
            encode(ClientMessage::RequestLayerNames {}),
            r#"{"RequestLayerNames":{}}"#
        );
        assert_eq!(
            encode(ClientMessage::ChangeLayer { new: "web".into() }),
            r#"{"ChangeLayer":{"new":"web"}}"#
        );
        assert_eq!(
            encode(ClientMessage::ActOnFakeKey {
                name: "k".into(),
                action: FakeKeyActionMessage::Tap,
            }),
            r#"{"ActOnFakeKey":{"name":"k","action":"Tap"}}"#
        );
        let reply: ServerMessage =
            serde_json::from_str(r#"{"LayerNames":{"names":["base","web"]}}"#).unwrap();
        assert!(matches!(reply, ServerMessage::LayerNames { names } if names == ["base", "web"]));
    }

    #[test]
    fn reload_waits_for_reload_result_after_async_pushes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let command: ClientMessage = serde_json::from_str(&line).unwrap();
            assert!(matches!(
                command,
                ClientMessage::Reload {
                    wait: Some(true),
                    ..
                }
            ));
            let mut stream = stream;
            stream.write_all(
                b"{\"status\":\"Ok\"}\n{\"LayerChange\":{\"new\":\"base\"}}\n{\"ReloadResult\":{\"ok\":true}}\n",
            )
            .unwrap();
        });
        let mut kanata = Kanata::new(addr);
        kanata.reload_current().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn reload_file_sends_path_and_waits_for_result() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let command: ClientMessage = serde_json::from_str(&line).unwrap();
            assert!(matches!(
                command,
                ClientMessage::ReloadFile {
                    path,
                    wait: Some(true),
                    ..
                } if path == "/tmp/kanman.generated.kbd"
            ));
            let mut stream = stream;
            stream
                .write_all(b"{\"ReloadResult\":{\"ok\":true}}\n")
                .unwrap();
        });
        let mut kanata = Kanata::new(addr);
        kanata
            .reload_file(std::path::Path::new("/tmp/kanman.generated.kbd"))
            .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn request_surfaces_kanata_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("RequestCurrentLayerName"));
            let mut stream = stream;
            stream
                .write_all(b"{\"status\":\"Error\",\"msg\":\"nope\"}\n")
                .unwrap();
        });
        let mut kanata = Kanata::new(addr);
        let err = kanata.current_layer_name().unwrap_err();
        assert!(err.to_string().contains("nope"));
        server.join().unwrap();
    }
}
