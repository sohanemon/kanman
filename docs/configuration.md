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

`kanman init` creates the commented starter file only when it is missing, then validates the Kanata config and installs/starts the user service. Existing config and service files are preserved. The generated example rule is commented out, so it has no effect until enabled. Run `kanman doctor` to check the completed setup.

## Top-level fields

```toml
default_layer = "default"
kanata_config = "~/.config/kanata/config.kbd"

[composer]
source = "~/.config/kanata/composer"
paste_command = ["wtype", "--"]
leaders = ["S-scln"]

[[rules]]
class = "^firefox$"
layer = "web"
```

| Field | Required | Purpose |
| --- | --- | --- |
| `default_layer` | No | Kanata layer to activate when no rule matches; omitted leaves the layer unchanged. |
| `kanata_config` | Required for `kanman init` and generated key/composer configs | Main Kanata `.kbd` config. Canonical: `~/.config/kanata/config.kbd`. |
| `composer.source` | No | Composer TOML file or directory. If omitted, Kanman auto-detects `composer/` beside `kanata_config` when that directory exists. |
| `composer.paste_command` | No | Command string or array of command/argument strings; defaults to `["wtype", "--"]`. The expansion text is appended as the last argument. |
| `composer.leaders` | No | Kanata key sequences that trigger expansions; defaults to `["S-scln"]`. |
| `rules` | No | Ordered list of app rules. First matching rule wins. |

`~` expands to `$HOME`. Unknown fields and blank strings are rejected. The old top-level `composer_source` key is still accepted as an alias for `composer.source`; set only one of them. Only use config files you trust because `on_enter` and `on_leave` can run shell commands.

## Safe live reload

While running, Kanman uses filesystem notifications instead of polling and keeps the last valid setup active:

- Saving a valid `kanman.toml` reloads it after a short debounce and immediately reapplies rules to the focused window.
- Saving an invalid or unreadable config logs the error and keeps the previous valid config.
- Saving `kanata_config`, a directly included Kanata file, or a composer source triggers generation, validation, and reload of the affected generated files.
- If validation or reload fails, the previous generated output is restored so the active setup keeps working.

```sh
$EDITOR ~/.config/kanata/kanman.toml
# Kanman reloads automatically; check its log for errors
```

See [app-rules.md](app-rules.md), [key-overrides.md](key-overrides.md), and [composer.md](composer.md) for the generated features.
