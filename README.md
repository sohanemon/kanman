# kanman

An app-aware Kanata layer switcher for Linux. `kanman` watches the focused window and applies the first matching rule from a single TOML config file. Rules can switch layers and run commands or trigger Kanata fake keys when entered or left. Config changes are hot-reloaded while watching.

Supports Hyprland, Sway, Niri, and X11. Running `kanman` generates and validates configured files, stops any existing Kanata process, starts Kanata with the generated config when available, and waits for its TCP server before watching focus.

## Requirements

- Linux with Hyprland, Sway, Niri, or X11
- [Kanata](https://github.com/jtroo/kanata) available on `PATH`, with TCP server enabled (default port: `10000`)
- `pkill` from `procps` to stop an existing Kanata process before startup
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

If `XDG_CONFIG_HOME` is unset or empty, `~/.config` is used instead. If no config exists, normal startup exits with an error that suggests running `kanman init`. Run `kanman init` to create a starter file at the first path in the list; it will not overwrite an existing config. Use `kanman --config PATH init` to choose another path. The generated example rule is commented out, so it has no effect until enabled. Running `kanman` generates key-override and composer files before starting Kanata. Run `kanman generate` when you only want to generate files without starting Kanata.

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
| `keys.<layer>` | table | Kanata key-to-action overrides for this rule and layer. Values are raw Kanata actions. |
| `kanata_config` | path | Main Kanata `.kbd` file. Required to start Kanata, and for key overrides or composer generation. |
| `composer_source` | path | Optional composer TOML file or directory. If omitted, Kanman discovers `composer/` next to `kanata_config` when it exists. |

Each rule must set at least one field. Unknown fields and blank strings are rejected. Action tables must contain `cmd` or `fake_key`; fake-key actions are `Press`, `Release`, `Tap`, or `Toggle` (case-insensitive). Commands run through `sh -c`; only use config files you trust. `on_leave` runs when focus moves to a different rule or to no matching rule; it does not run for title changes that keep the same rule active.

## Per-app key overrides

A rule can override selected keys while it matches. Other mappings in each targeted `deflayermap` stay unchanged. Kanman writes generated files under `.kanman/` beside the main config (`kanman.gen.kbd`, `composer.gen.kbd`, and any generated include copies); it never edits the source `.kbd` file. `kanata_config` is required when key overrides or composer generation are configured; `~` expands to `$HOME`. Both inline dotted keys and nested tables work:

```toml
kanata_config = "~/.config/kanata/config.kbd"

[[rules]]
class = "firefox"
keys.vim_layer = { d = "pgdn", h = "(unmod lsft left)" }
keys.command_layer = { w = "(unmod lctl bspc)" }

[[rules]]
class = "terminal"
[rules.keys.alt_layer]
"[" = "home"
```

Only `deflayermap` blocks are supported. They can be in the main `.kbd` file or in a file included directly by it; nested includes are not supported. Kanman copies direct include files into a managed generated sidecar directory and rewrites the generated root file's include paths, so relative include structure is preserved without editing your originals. Missing keys are added. Kanata aliases and other raw actions can be used as values.

The generated config is the patched root file plus those generated include copies—not a key-action overlay snippet. Adding a separate include with only changed keys would define the same `deflayermap` twice; Kanata rejects that with a duplicate-layer error.

Running `kanman` performs the startup steps synchronously: generate configured key overrides and composer output, validate the selected Kanata config, stop any existing `kanata` process, then start Kanata with `.kanman/kanman.gen.kbd` when it exists (otherwise the original config). Kanman waits for the TCP server before watching window focus. `kanman generate` remains available for offline generation only.

Later override, main `.kbd`, or direct-include changes are applied with a waited reload, and Kanman restores the active rule's layer and held `on_enter` fake key. Composer source changes regenerate `.kanman/composer.gen.kbd`, validate the generated root config with `kanata --check`, and reload the active config. Reloads occur only when effective key overrides or source contents change. Invalid patches or failed reloads are logged; the previous generated files are restored. Nested Kanata includes and non-`deflayermap` key overrides are not supported.

`composer_source` in `kanman.toml` accepts either one `.toml` file or a directory whose top-level `.toml` files are processed in sorted filename order. Without that setting, Kanman uses `composer/` beside `kanata_config` if the directory exists. The generated composer file is written to `.kanman/composer.gen.kbd`; it includes Kanman's private `_seq` template before the generated entries.

## Kanata setup

Install `kanata` so it is available on `PATH`. Kanman starts it with the configured `.kbd` file and TCP port; the default port is `10000`, and `--port` selects a different port.

## Usage

```text
Usage: kanman [OPTIONS] [COMMAND]

Commands:
  init                      Create a starter config without overwriting an existing config
  generate                  Generate key-override and composer config files
  layers                    List Kanata layers as JSON
  layer [NAME]              Show the current layer, or switch to NAME
  info                      Show details for the current layer
  key <NAME> [ACTION]       Trigger a Kanata fake key [default: tap]
  window [--delay <SECONDS>] Show the focused window, optionally after a delay
  help                      Print help

Options:
  -p, --port <PORT>         Kanata port or IP:PORT [default: 10000]
  -c, --config <PATH>       Config file [default: first existing supported XDG path]
  -v, --verbose...          More logs (-v info, -vv debug)
  -q, --quiet               Log errors only
  -V, --version             Print version
  -h, --help                Print help
```

With no command, kanman synchronously generates and validates configured files, replaces any running Kanata process with one using the selected config, then watches focus changes and applies the matching rule. Global options can be given before or after a subcommand.

```sh
kanman                  # generate files, start Kanata, and watch focus
kanman -p 5829 layer    # show current layer
kanman layer nav        # switch layer
kanman key caps         # tap a virtual key
kanman window --delay 3 # show the focused window after three seconds
kanman info             # show current layer details
kanman layers           # list layers as JSON
kanman init             # create the starter config
kanman generate         # generate key overrides and configured/discovered composer output
```

## Behavior notes

- Regex matching is case-sensitive and uses Rust's `regex` syntax.
- A matching rule without a `layer` can still run its other actions.
- `on_enter` runs once when a rule becomes active; `on_leave` runs once when focus leaves it. Title changes that keep the same rule active do not trigger either.
- If no rule matches, kanman switches to `default_layer` when configured; otherwise, it leaves the currently active Kanata layer unchanged.
- If a Kanata request fails while watching, kanman logs the error and retries on the next focus change.
