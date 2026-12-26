# kanman

An app-aware Kanata layer switcher for Linux. `kanman` watches the focused window and applies the first matching rule from a single TOML config file. Rules can switch layers and run commands or trigger Kanata fake keys when entered or left. Config changes are hot-reloaded while watching.

Supports Hyprland, Sway, Niri, and X11. Kanata must be running with its TCP server enabled.

## Requirements

- Linux with Hyprland, Sway, Niri, or X11
- [Kanata](https://github.com/jtroo/kanata) with TCP server enabled (default port: `10000`)
- Rust toolchain to build from source

## Build and install

Build the release binary:

```sh
mise run build
```

To build and install it to `~/.local/bin/kanman`:

```sh
mise run install
```

The binary is also available at `target/release/kanman` after building.

## Configuration

Kanman reads one configuration file. Without `--config`, it uses the first existing path in this order:

1. `$XDG_CONFIG_HOME/kanata/kanman.toml`
2. `$XDG_CONFIG_HOME/kanman/kanman.toml`
3. `$XDG_CONFIG_HOME/kanman/config.toml`

If `XDG_CONFIG_HOME` is unset or empty, `~/.config` is used instead. If no config exists, normal startup exits with an error that suggests running `kanman init`. Run `kanman init` to create a starter file at the first path in the list; it will not overwrite an existing config. Use `kanman --config PATH init` to choose another path. The generated example rule is commented out, so it has no effect until enabled.

While watching, kanman uses filesystem notifications to detect config changes without polling. Saving a valid config reloads it after a short debounce and immediately reapplies it to the currently focused window. If the saved config is invalid or unreadable, kanman logs the error and keeps the previous valid config.

Rules are declared as `[[rules]]` tables and evaluated in order; the **first matching rule wins**. `class` and `title` are regular expressions matched against the focused window's class/app ID and title. Omit either field or set it to `"*"` to match any value. Set `default_layer` to the Kanata layer to activate whenever no rule matches; this avoids getting stuck in an app-specific layer after leaving that app. It must name a layer known to Kanata.

```toml
default_layer = "default"

[[rules]]
class = "firefox"
layer = "web"
on_enter = { cmd = "notify-send 'Browser focused'", fake_key = ["browser-key", "Tap"] }
on_leave = { fake_key = ["browser-key", "Release"] }

[[rules]]
title = "^Terminal.*"
layer = "terminal"
```

Available fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `default_layer` | string | Kanata layer to activate when no rule matches; omitted leaves the current layer unchanged. |
| `class` | string | Regex for the application class/app ID; omitted or `"*"` matches any. |
| `title` | string | Regex for the window title; omitted or `"*"` matches any. |
| `layer` | string | Kanata layer to activate. Must be a layer known to Kanata. |
| `on_enter` | table | Actions to run when this rule becomes active. Supports `cmd` and `fake_key`. |
| `on_leave` | table | Actions to run when this rule stops matching. Supports `cmd` and `fake_key`. |

Each rule must set at least one field. Unknown fields and blank strings are rejected. Action tables must contain `cmd` or `fake_key`; fake-key actions are `Press`, `Release`, `Tap`, or `Toggle` (case-insensitive). Commands run through `sh -c`; only use config files you trust. `on_leave` runs when focus moves to a different rule or to no matching rule; it does not run for title changes that keep the same rule active.

## Kanata setup

Start Kanata with its TCP server enabled on the port kanman will use. The default is `10000`; use `--port` to select a different port or address.

## Usage

```text
kanman [OPTIONS] [COMMAND]
```

With no one-shot option or subcommand, kanman starts watching focus changes and applies matching rules. `kanman init` creates a starter config file.

| Option | Description |
| --- | --- |
| `init` | Create a starter config without overwriting an existing file. |
| `-p, --port <PORT>` | Kanata port, or `IP:PORT` (default: `10000`, on localhost). |
| `-c, --config <PATH>` | Config file path. |
| `-l, --layers` | Print Kanata layer names as JSON. |
| `--change-layer <LAYER>` | Switch to a layer and exit. |
| `--current-layer-name` | Print the current layer name. |
| `--current-layer-info` | Print detailed current-layer information. |
| `--fake-key <KEY_NAME> <ACTION>` | Trigger a fake key action. |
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
kanman --port 10001 --config ~/.config/kanata/kanman.toml
```

## Behavior notes

- Regex matching is case-sensitive and uses Rust's `regex` syntax.
- A matching rule without a `layer` can still run its other actions.
- `on_enter` runs once when a rule becomes active; `on_leave` runs once when focus leaves it. Title changes that keep the same rule active do not trigger either.
- If no rule matches, kanman switches to `default_layer` when configured; otherwise, it leaves the currently active Kanata layer unchanged.
- If a Kanata request fails while watching, kanman logs the error and retries on the next focus change.
