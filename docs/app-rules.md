# App rules, layers, and actions

Rules are declared as ordered `[[rules]]` tables. The first rule whose `class` and `title` match the focused window wins.

```toml
default_layer = "default"
kanata_config = "~/.config/kanata/config.kbd"

[[rules]]
class = "[Ww]aydroid.*"
layer = "waydroid"
on_enter = { cmd = "notify-send 'Waydroid focused'" }

[[rules]]
class = "^firefox$"
title = ".*Mozilla Firefox"
layer = "web"
on_enter = { cmd = "notify-send 'Browser focused'", fake_key = ["browser-key", "Tap"] }
on_leave = { fake_key = ["browser-key", "Release"] }

[[rules]]
title = "^Terminal.*"
layer = "terminal"
```

## Matching fields

| Field | Type | Meaning |
| --- | --- | --- |
| `class` | Regex string | Matches the focused window's app class or app ID. Omit or use `"*"` to match any value. |
| `title` | Regex string | Matches the focused window's title. Omit or use `"*"` to match any value. |
| `layer` | Layer name | Kanata layer to switch to when the rule matches. |
| `on_enter` | Action table | Runs when this rule becomes the active rule. |
| `on_leave` | Action table | Runs when this rule is replaced by another rule or by no matching rule. |
| `keys` | Table | Per-app Kanata key overrides; see [key-overrides.md](key-overrides.md). |

Regex matching is case-sensitive and uses Rust's `regex` syntax. Each rule must define at least one field.

## Layers

- If a rule matches and sets `layer`, Kanman switches to that layer.
- If a rule matches without `layer`, Kanman leaves the current layer unchanged while still applying any `on_enter` or `on_leave` behavior.
- If no rule matches and `default_layer` is set, Kanman switches to `default_layer`.
- If no rule matches and `default_layer` is omitted, Kanman leaves the current layer unchanged.

Layer names are validated against Kanata's known layers when available. Invalid layer names are rejected during config load.

## Enter and leave actions

A rule's `on_enter` and `on_leave` tables support:

```toml
on_enter = { cmd = "notify-send 'Entered'", fake_key = ["my-key", "Tap"] }
on_leave = { cmd = "notify-send 'Left'" }
```

- `cmd` runs through `sh -c` in a background thread. Output is ignored; failures are logged.
- `fake_key = ["name", "action"]` sends a Kanata fake-key action. `action` is case-insensitive and accepts `Press`, `Release`, `Tap`, or `Toggle`.
- A table may contain both `cmd` and `fake_key`; at least one must be present.

`on_enter` runs once when focus enters a rule. `on_leave` runs once when focus moves away from it. A title change that keeps the same rule active does not trigger either action.

## Example: focus changes

With the Firefox rule above:

1. Focus moves from a terminal to Firefox: the terminal rule's `on_leave` runs, Firefox's `layer = "web"` is applied, and Firefox's `on_enter` runs.
2. Focus moves to an unmapped app: Firefox's `on_leave` runs and `default_layer = "default"` is applied.
3. If Kanata requests fail while watching, the error is logged and Kanman retries on the next focus change.
