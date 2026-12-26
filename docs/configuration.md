# Configuration

Kanman reads one TOML configuration file.

## Config file discovery

Without `--config`, Kanman uses the first existing file in this order:

1. `$XDG_CONFIG_HOME/kanata/kanman.toml`
2. `$XDG_CONFIG_HOME/kanman/kanman.toml`
3. `$XDG_CONFIG_HOME/kanman/config.toml`

When `XDG_CONFIG_HOME` is unset or empty, `~/.config` is used. If no file exists, startup exits with an error suggesting `kanman init`.

## Creating a starter config

```sh
kanman init
kanman --config ~/.config/kanata/kanman.toml init
```

`kanman init` creates a commented starter file and refuses to overwrite an existing file. The generated example rule is commented out, so it has no effect until enabled.

## Top-level fields

```toml
default_layer = "default"
kanata_config = "~/.config/kanata/config.kbd"
composer_source = "~/.config/kanata/composer"

[[rules]]
class = "^firefox$"
layer = "web"
```

| Field | Required | Purpose |
| --- | --- | --- |
| `default_layer` | No | Kanata layer to activate when no rule matches; omitted leaves the layer unchanged. |
| `kanata_config` | With key overrides or composer generation | Main Kanata `.kbd` config. Canonical: `~/.config/kanata/config.kbd`. |
| `composer_source` | No | Composer TOML file or directory. If omitted, Kanman auto-detects `composer/` beside `kanata_config` when that directory exists. |
| `rules` | No | Ordered list of app rules. First matching rule wins. |

`~` expands to `$HOME`. Unknown fields and blank strings are rejected. Only use config files you trust because `on_enter` and `on_leave` can run shell commands.

## Live reload

While watching focus, Kanman uses filesystem notifications rather than polling:

- Saving a valid `kanman.toml` reloads it after a short debounce and immediately reapplies rules to the focused window.
- Saving an invalid or unreadable config logs the error and keeps the previous valid config.
- Saving `kanata_config`, a directly included Kanata file, or a composer source triggers regeneration and reload of the affected generated files.

```sh
$EDITOR ~/.config/kanata/kanman.toml
# Kanman reloads automatically; check its log for errors
```

See [app-rules.md](app-rules.md), [key-overrides.md](key-overrides.md), and [composer.md](composer.md) for the generated features.
