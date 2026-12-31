# App rules, layers, and actions

Rules are declared as ordered `[[rules]]` tables. Every rule whose `class` and `title` match the focused window is active; overlapping rules compose. Declaration order breaks conflicts: earlier rules have priority for `layer` and for the same `keys` mapping.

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
on_enter = { cmd = "notify-send 'Browser focused'", virtual_key = ["browser-key", "Tap"] }
on_leave = { virtual_key = ["browser-key", "Release"] }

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

Regex matching is case-sensitive and uses Rust's `regex` syntax. Each rule must define at least one field. A window class can match multiple rules; for example `^[Ww]aydroid$` and `^[Ww]aydroid.*` both match `Waydroid`, so the exact rule adds its mappings on top of the wildcard rule's mappings.

## Layers

- If one or more rules match, Kanman switches to the layer set by the first matching rule that defines `layer`.
- If matching rules exist but none defines `layer`, Kanman leaves the current layer unchanged while still applying their key overrides and lifecycle actions.
- If no rule matches and `default_layer` is set, Kanman switches to `default_layer`.
- If no rule matches and `default_layer` is omitted, Kanman leaves the current layer unchanged.

Layer names are validated against Kanata's known layers when available. Invalid layer names are rejected during config load.

## Enter and leave actions

A rule's `on_enter` and `on_leave` tables support:

```toml
on_enter = { cmd = "notify-send 'Entered'", virtual_key = ["my-key", "Tap"] }
on_leave = { cmd = "notify-send 'Left'" }
```

- `cmd` runs through `sh -c` in a background thread. Output is ignored; failures are logged.
- `virtual_key = ["name", "action"]` triggers a Kanata virtual key defined with `defvirtualkeys`. `action` is case-insensitive and accepts `Press`, `Release`, `Tap`, or `Toggle`.
- A table may contain both `cmd` and `virtual_key`; at least one must be present.

Every rule has its own lifecycle. `on_enter` runs when that rule starts matching the focused window. `on_leave` runs when that rule stops matching. When several rules match, their `on_enter` and `on_leave` actions run in declaration order. A focus change that keeps the same matching rule set active does not trigger either action.

## Example: focus changes

With the Firefox rule above:

1. Focus moves from a terminal to Firefox: the terminal rule's `on_leave` runs, Firefox's `layer = "web"` is applied, and Firefox's `on_enter` runs.
2. Focus moves to an unmapped app: Firefox's `on_leave` runs and `default_layer = "default"` is applied.
3. If Kanata requests fail while watching, the error is logged and Kanman retries on the next focus change.

## Overlapping example

```toml
[[rules]]
class = "^[Ww]aydroid$"
[rules.keys.alt_layer]
"[" = "(cmd onedroid cmd back)"

[[rules]]
class = "^[Ww]aydroid.*"
[rules.keys.alt_layer]
"]" = "(cmd onedroid cmd home)"
```

For an exact `Waydroid` class, both rules match: the merged `alt_layer` contains both `[` and `]`. Other `Waydroid.*` classes match only the wildcard rule and receive only `]`.
