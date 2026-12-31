<h1 align="center">Kanman</h1>

<p align="center">
  <img src="assets/kanman.png" alt="Kanman with power of Kanata" width="220">
</p>

<div align="center">
App-aware Kanata. One command.
</div>

<br/>
<br/>

Kanman runs [Kanata](https://github.com/jtroo/kanata) and switches layers for the focused app. It handles startup, generated configs, and safe live reload.

## What it does

- Switch layers by window class or title
- Override keys for specific apps
- Generate text expansions with Composer
- Start, replace, and supervise Kanata for you

## Install

```sh
mise use -g github:sohanemon/kanman
```

Or with Cargo:

```sh
cargo install --git https://github.com/sohanemon/kanman.git --locked
```

On Arch Linux, install from the AUR:

```sh
yay -S kanman-bin
```

From a checkout, use `mise run install`. Kanata must be installed separately; add `~/.cargo/bin` to `PATH` if needed.

Linux x86_64 and aarch64 binaries are on [GitHub Releases](https://github.com/sohanemon/kanman/releases). Push a `vX.Y.Z` tag that matches the `Cargo.toml` version to publish one.

## Quick start

```sh
kanman init
kanman doctor
```

`init` creates the config if needed and enables the user service. Then edit the config to add your rules:

```toml
default_layer = "default"

[[rules]]
class = "^firefox$"
layer = "web"
on_enter = { cmd = "notify-send 'Browser focused'", virtual_key = ["browser-key", "Tap"] }
```

Define `web` in your Kanata config.

## Docs

[Startup](docs/startup.md) · [Configuration](docs/configuration.md) · [App rules](docs/app-rules.md) · [Key overrides](docs/key-overrides.md) · [Composer](docs/composer.md) · [Window detection](docs/window-detection.md) · [CLI](docs/commands.md)

**Requires:** Linux, Kanata on `PATH`, and Hyprland, Sway, Niri, or X11.
