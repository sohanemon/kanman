# kanman

App-aware Kanata layer switcher for Linux. `kanman` follows the focused window, switches Kanata layers, runs enter/leave actions, applies per-app key overrides, and generates composer expansions.

## Quick start

```sh
mise run install
kanman init
$EDITOR ~/.config/kanata/kanman.toml
kanman
```

Running `kanman` is the only command needed: it generates configured files, validates them, replaces any running Kanman and Kanata processes, starts Kanata, and watches window focus. Use `kanman generate` when you only want to generate files.

## Documentation

| Feature | Documentation |
| --- | --- |
| One-command startup and generated files | [docs/startup.md](docs/startup.md) |
| Configuration discovery and live reload | [docs/configuration.md](docs/configuration.md) |
| App rules, layers, and enter/leave actions | [docs/app-rules.md](docs/app-rules.md) |
| Per-app Kanata key overrides | [docs/key-overrides.md](docs/key-overrides.md) |
| Composer text expansions | [docs/composer.md](docs/composer.md) |
| Window detection and focus events | [docs/window-detection.md](docs/window-detection.md) |
| CLI commands | [docs/commands.md](docs/commands.md) |

## Requirements

- Linux with Hyprland, Sway, Niri, or X11
- [Kanata](https://github.com/jtroo/kanata) on `PATH`, with its TCP server enabled by Kanata's `-p` option
- `pgrep` from `procps` and `kill` to replace running Kanman and Kanata processes
- `oneman-paste` on `PATH` for composer expansions
- Rust toolchain and mise to build from source

## Build and install

```sh
mise run build              # binary at target/release/kanman
mise run install            # installs to ~/.local/bin/kanman
```

Check the built binary with `kanman --help`.
