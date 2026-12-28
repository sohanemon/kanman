# kanman

**One command for a live, app-aware Kanata setup.**

Kanman is a developer-friendly keyboard manager for Linux. It replaces your `kanata` invocation: start one process and Kanman handles config generation, validation, restarts, focused-window layers, and safe hot reload.

```sh
kanman
```

Use it wherever you would normally launch `kanata`.

## Why Kanman

- **Replace `kanata` with `kanman`** — Kanman starts Kanata with the right config, TCP port, and generated files. It replaces any running Kanman/Kanata instance cleanly.
- **Focus-aware layers** — switch Kanata layers based on the focused window class or title.
- **Safe live reload** — Kanman watches `kanman.toml`, your Kanata config and direct includes, and composer sources. Valid changes regenerate, validate, and reload automatically. Invalid changes log an error and keep the last working configuration running.
- **Per-app key overrides** — patch keys for specific apps without editing your source `.kbd` files.
- **Composer expansions** — manage text expansions from simple TOML files instead of hand-written Kanata sequences.
- **Clean generated state** — all generated files live under `.kanman/` beside your Kanata config. Writes are atomic and stale generated include directories are cleaned up.

## Quick start

```sh
mise run install
kanman init
$EDITOR ~/.config/kanata/kanman.toml
kanman
```

`kanman init` creates a commented starter config and never overwrites an existing file. To keep Kanman and its Kanata child supervised across the desktop session, install the [systemd user service](docs/startup.md#keep-kanman-and-kanata-running).

## Configuration

`kanman` reads `~/.config/kanata/kanman.toml` by default:

```toml
default_layer = "default"
kanata_config = "~/.config/kanata/config.kbd"
# [composer]
# source = "~/.config/kanata/composer"
# paste_command = ["wtype", "--"]
# leaders = ["S-scln"]

[[rules]]
class = "^firefox$"
layer = "web"
on_enter = { cmd = "notify-send 'Entered Firefox'" }
on_leave = { cmd = "notify-send 'Left Firefox'" }
```

Save the file while Kanman is running. It reloads automatically, and a broken edit will not interrupt your keyboard.

## How startup works

Running `kanman` without a subcommand:

1. Loads the config and detects the window manager.
2. Generates `.kanman/kanman.gen.kbd` and `.kanman/composer.gen.kbd` when configured.
3. Validates the Kanata config with `kanata --check`.
4. Replaces any running Kanman and Kanata processes.
5. Starts Kanata and waits for its TCP server.
6. Watches window focus, config changes, and generated inputs.

Use `kanman generate` when you only want to generate files without running Kanata. Run `kanman doctor` to check the config, generated files, service, Kanata runtime, and window detection without changing anything.

## Documentation

| Topic | What it covers |
| --- | --- |
| [Startup and generated files](docs/startup.md) | One-command lifecycle, validation, restarts, and `.kanman/` layout |
| [Configuration](docs/configuration.md) | Config discovery, fields, and safe live reload |
| [App rules](docs/app-rules.md) | Window matching, layers, and enter/leave actions |
| [Key overrides](docs/key-overrides.md) | Per-app Kanata action overrides |
| [Composer](docs/composer.md) | TOML-based text expansions |
| [Window detection](docs/window-detection.md) | Supported window managers and focus events |
| [CLI commands](docs/commands.md) | Commands, options, and inspection tools |

## Requirements

- Linux with Hyprland, Sway, Niri, or X11
- [Kanata](https://github.com/jtroo/kanata) on `PATH`
- `pgrep` from `procps` and `kill` for replacing running processes
- your configured `composer.paste_command` (default `wtype`) only if you use composer expansions
- Rust toolchain and mise to build from source

Kanman launches Kanata with its TCP server enabled, so you do not need to manage a separate Kanata restart script.

## Development

```sh
mise run format   # cargo fmt
mise run lint     # clippy with warnings denied
mise run test     # cargo test
mise run build    # release binary
mise run install  # install to ~/.local/bin/kanman
```
