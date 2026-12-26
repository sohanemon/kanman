use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

#[derive(Debug, PartialEq, Clone)]
pub struct Window {
    pub class: String,
    pub title: String,
}

impl Window {
    fn new(class: Option<&str>, title: Option<&str>) -> Self {
        Self {
            class: class.unwrap_or("*").into(),
            title: title.unwrap_or("*").into(),
        }
    }
}

impl Default for Window {
    fn default() -> Self {
        Self::new(None, None)
    }
}

type OnFocus<'a> = dyn FnMut(Window) -> Result<()> + 'a;

pub enum Wm {
    Hyprland { cmd: String, events: String },
    Niri(String),
    Sway(String),
    X11,
}

impl Wm {
    pub fn detect() -> Result<Self> {
        let var = |k: &str| env::var(k).ok().filter(|v| !v.is_empty());
        if var("WAYLAND_DISPLAY").is_some() {
            if let Some(sig) = var("HYPRLAND_INSTANCE_SIGNATURE") {
                let dir = var("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
                return Ok(Wm::Hyprland {
                    cmd: format!("{dir}/hypr/{sig}/.socket.sock"),
                    events: format!("{dir}/hypr/{sig}/.socket2.sock"),
                });
            }
            if let Some(s) = var("SWAYSOCK") {
                return Ok(Wm::Sway(s));
            }
            if let Some(s) = var("NIRI_SOCKET") {
                return Ok(Wm::Niri(s));
            }
            bail!("unsupported Wayland compositor");
        }
        if var("DISPLAY").is_some() {
            return Ok(Wm::X11);
        }
        bail!("no supported display environment found")
    }

    pub fn active_window(&self) -> Result<Window> {
        match self {
            Wm::Hyprland { cmd, .. } => hyprland_window(cmd),
            Wm::Niri(path) => niri_window(path),
            Wm::Sway(path) => sway_window(path),
            Wm::X11 => Ok(X11Context::connect()?.window().unwrap_or_default()),
        }
    }

    pub fn listen(&self, on_focus: &mut OnFocus) -> Result<()> {
        match self {
            Wm::Hyprland { events, .. } => {
                for line in BufReader::new(connect(events)?).split(b'\n') {
                    // Titles may not be valid UTF-8, so compare bytes.
                    if line?.starts_with(b"activewindow>>") {
                        on_focus(self.active_window()?)?;
                    }
                }
            }
            Wm::Niri(path) => {
                let mut s = connect(path)?;
                s.write_all(b"\"EventStream\"\n")?;
                for line in BufReader::new(s).lines() {
                    let v: Value = serde_json::from_str(&line?).unwrap_or_default();
                    if v.get("WindowFocusChanged").is_some()
                        || v.get("WindowOpenedOrChanged").is_some()
                    {
                        on_focus(self.active_window()?)?;
                    }
                }
            }
            Wm::Sway(path) => {
                let mut s = connect(path)?;
                i3_send(&mut s, 2, br#"["window"]"#)?;
                loop {
                    let (kind, v) = i3_read(&mut s)?;
                    let change = v["change"].as_str();
                    if kind == 0x8000_0003 && matches!(change, Some("focus" | "title" | "close")) {
                        on_focus(self.active_window()?)?;
                    }
                }
            }
            Wm::X11 => {
                let x11 = X11Context::connect()?;
                let mask = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
                x11.conn
                    .change_window_attributes(x11.root, &mask)?
                    .check()?;
                loop {
                    if let Event::PropertyNotify(e) = x11.conn.wait_for_event()? {
                        if e.atom == x11.atoms.active {
                            // NOTE: The window can vanish between the event and the query.
                            if let Ok(w) = x11.window() {
                                on_focus(w)?;
                            }
                        }
                    }
                }
            }
        }
        bail!("window manager closed the event stream")
    }
}

fn connect(path: &str) -> Result<UnixStream> {
    UnixStream::connect(path).with_context(|| format!("cannot connect to {path}"))
}

fn hyprland_window(path: &str) -> Result<Window> {
    let mut s = connect(path)?;
    s.write_all(b"j/activewindow")?;
    let mut out = Vec::new();
    s.read_to_end(&mut out)?;
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(&out)).unwrap_or_default();
    Ok(Window::new(v["class"].as_str(), v["title"].as_str()))
}

fn niri_window(path: &str) -> Result<Window> {
    let mut s = connect(path)?;
    s.write_all(b"\"FocusedWindow\"\n")?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    let v: Value = serde_json::from_str(&line).unwrap_or_default();
    let w = &v["Ok"]["FocusedWindow"];
    Ok(Window::new(w["app_id"].as_str(), w["title"].as_str()))
}

fn sway_window(path: &str) -> Result<Window> {
    let mut s = connect(path)?;
    i3_send(&mut s, 4, b"")?;
    let (_, tree) = i3_read(&mut s)?;
    Ok(sway_focused(&tree).unwrap_or_default())
}

fn i3_send(s: &mut UnixStream, kind: u32, payload: &[u8]) -> Result<()> {
    let mut msg = b"i3-ipc".to_vec();
    msg.extend((payload.len() as u32).to_ne_bytes());
    msg.extend(kind.to_ne_bytes());
    msg.extend(payload);
    Ok(s.write_all(&msg)?)
}

fn i3_read(s: &mut UnixStream) -> Result<(u32, Value)> {
    let mut head = [0u8; 14];
    s.read_exact(&mut head)?;
    let len = u32::from_ne_bytes(head[6..10].try_into()?);
    let kind = u32::from_ne_bytes(head[10..14].try_into()?);
    let mut body = vec![0; len as usize];
    s.read_exact(&mut body)?;
    Ok((kind, serde_json::from_slice(&body).unwrap_or(json!(null))))
}

fn sway_focused(node: &Value) -> Option<Window> {
    if node["focused"].as_bool() == Some(true) {
        let class = node["app_id"]
            .as_str()
            .or(node["window_properties"]["class"].as_str());
        return Some(Window::new(class, node["name"].as_str()));
    }
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
        .find_map(sway_focused)
}

struct X11Atoms {
    active: u32,
    name: u32,
}

struct X11Context {
    conn: RustConnection,
    root: u32,
    atoms: X11Atoms,
}

impl X11Context {
    fn connect() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let atoms = X11Atoms::new(&conn)?;
        Ok(Self { conn, root, atoms })
    }

    fn window(&self) -> Result<Window> {
        x11_window(&self.conn, self.root, &self.atoms)
    }
}

impl X11Atoms {
    fn new(conn: &RustConnection) -> Result<Self> {
        let atom =
            |n: &str| -> Result<u32> { Ok(conn.intern_atom(false, n.as_bytes())?.reply()?.atom) };
        Ok(Self {
            active: atom("_NET_ACTIVE_WINDOW")?,
            name: atom("_NET_WM_NAME")?,
        })
    }
}

fn x11_window(conn: &RustConnection, root: u32, atoms: &X11Atoms) -> Result<Window> {
    let prop = |win: u32, atom: u32| -> Result<_> {
        Ok(conn
            .get_property(false, win, atom, AtomEnum::ANY, 0, 4096)?
            .reply()?)
    };
    let id = prop(root, atoms.active)?
        .value32()
        .and_then(|mut v| v.next());
    let Some(id) = id.filter(|&id| id != 0) else {
        return Ok(Window::new(None, None));
    };
    let title = prop(id, atoms.name)?.value;
    let class = prop(id, AtomEnum::WM_CLASS.into())?.value;
    let title = (!title.is_empty()).then(|| String::from_utf8_lossy(&title).into_owned());
    let class = class
        .split(|&b| b == 0)
        .nth(1)
        .map(|c| String::from_utf8_lossy(c).into_owned());
    Ok(Window::new(class.as_deref(), title.as_deref()))
}
