# kanman

An app-aware Kanata layer switcher for Linux. `kanman` watches the focused window and applies the first matching rule from a JSON config. Rules can switch layers, run a command, trigger a Kanata fake key, or send a mouse-position request.

Supports Hyprland, Sway, Niri, and X11. Kanata must be running with its TCP server enabled.

## Requirements

- Linux with Hyprland, Sway, Niri, or X11
- [Kanata](https://github.com/jtroo/kanata) with TCP server enabled (default port: `10000`)
- Rust toolchain to build from source

## Build

```sh
cargo build --release
```

The binary is at `target/release/kanman`. Install or symlink it somewhere on your `PATH` if desired.

## Kanata setup

Start Kanata with its TCP server enabled on the port kanman will use. The default is `10000`; configure Kanata to listen on that port before starting kanman. Use `--port` to select a different port or address.

## Configuration

By default, kanman reads:

```text
$XDG_CONFIG_HOME/kanata/apps.json
```

If `XDG_CONFIG_HOME` is unset or empty, it uses `~/.config/kanata/apps.json`. Override this with `--config PATH`.

The file is a JSON array. Rules are evaluated in order; the **first matching rule wins**. `class` and `title` are regular expressions matched against the focused window's class/app ID and title. Omit either key, set it to `"*"`, `false`, or `null` to match any value.

```json
[
  {
    "class": "firefox",
    "layer": "web",
    "cmd": "notify-send 'Browser focused'",
    "fake_key": ["browser-key", "Tap"],
    "set_mouse": [800, 450]
  },
  {
    "title": "^Terminal.*",
    "layer": "terminal"
  }
]
```

Available fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `class` | string, `false`, or `null` | Regex for the application class/app ID; omitted or `"*"` matches any. |
| `title` | string, `false`, or `null` | Regex for the window title; omitted or `"*"` matches any. |
| `layer` | string, `false`, or `null` | Kanata layer to activate. Must be a layer known to Kanata. |
| `cmd` | string, `false`, or `null` | Shell command to run in the background when entering this rule. |
| `fake_key` | `["KEY_NAME", "ACTION"]` | Kanata fake key action: `Press`, `Release`, `Tap`, or `Toggle` (case-insensitive). |
| `set_mouse` | `[x, y]` | Request a mouse move through Kanata. Kanata does not currently support this on Linux. |

A rule must be a non-empty object and unknown fields are rejected. Commands run through `sh -c`; only use config files you trust.

## Usage

```text
kanman [OPTIONS]
```

With no one-shot command, kanman starts watching focus changes and applies matching rules.

| Option | Description |
| --- | --- |
| `-p, --port <PORT>` | Kanata port, or `IP:PORT` (default: `10000`, on localhost). |
| `-c, --config <PATH>` | Config file path. |
| `-l, --layers` | Print Kanata layer names as JSON. |
| `--change-layer <LAYER>` | Switch to a layer and exit. |
| `--current-layer-name` | Print the current layer name. |
| `--current-layer-info` | Print detailed current-layer information. |
| `--fake-key <KEY_NAME> <ACTION>` | Trigger a fake key action. |
| `--set-mouse <X> <Y>` | Send a mouse-position request. |
| `-w, --current-window-info [SECONDS]` | Print focused-window class and title, optionally after a delay. |
| `--log-level <LEVEL>` | `DEBUG`, `INFO`, `WARNING`, or `ERROR` (default: `WARNING`). |
| `-q, --quiet` | Log errors only. |
| `-d, --debug` | Enable debug logging. |
| `-v, --version` | Print version. |
| `-h, --help` | Print help. |

Examples:

```sh
kanman --layers
kanman --current-layer-name
kanman --current-window-info
kanman --port 10001 --config ~/.config/kanata/apps.json
```

## Behavior notes

- Regex matching is case-sensitive and uses Rust's `regex` syntax.
- A matching rule without a `layer` can still run its other actions.
- Commands, fake keys, and mouse requests run once when entering a rule, not on every title change while the same rule remains active.
- If no rule matches, kanman leaves the currently active Kanata layer unchanged.
- If a Kanata request fails while watching, kanman logs the error and retries on the next focus change.
