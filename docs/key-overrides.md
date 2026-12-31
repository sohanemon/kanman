# Per-app key overrides

A rule can override selected keys in one or more Kanata layers while it matches. When several rules match the same window, their overrides are merged; if two rules target the same layer and key, the earlier rule wins. Other mappings in each targeted `deflayermap` stay unchanged.

## Config example

```toml
kanata_config = "~/.config/kanata/config.kbd"

[[rules]]
class = "brave-origin"

[rules.keys.alt_layer]
"[" = "(cmd notify-send from-kanman)"

[[rules]]
class = "^firefox$"
keys.vim_layer = { d = "pgdn", h = "(unmod lsft left)" }
keys.command_layer = { w = "(unmod lctl bspc)" }
```

Both inline dotted keys (`keys.vim_layer = { ... }`) and nested tables (`[rules.keys.command_layer]`) work. Values are raw Kanata actions.

## Supported Kanata layout

- Overrides target `deflayermap` blocks in the main `kanata_config` file or in files included directly by it.
- Missing keys are added to the targeted `deflayermap`.
- Nested includes are not supported.
- Non-`deflayermap` key overrides are not supported.
- A layer must have exactly one `deflayermap` block across the main file and direct includes.

Kanman writes a patched copy only for a directly included file that contains an overridden layer. Other direct includes are referenced by absolute path to their original files. Source files are never edited. The generated root file contains the patched main file and rewritten include paths:

```text
~/.config/kanata/
├── config.kbd                         # untouched source
├── layers.kbd                         # untouched direct include, patched only when targeted
├── options.kbd                        # untouched direct include, referenced directly
└── .kanman/
    ├── kanman.gen.kbd                 # generated root
    ├── composer.gen.kbd
    └── .kanman-generated-includes-1234-0/
        ├── .kanman-generated
        └── include-0.kbd              # patched copy of layers.kbd
```

If the active rule overrides layers in the main config only, no `.kanman-generated-includes-*` directory is created and all direct includes point to their original files.

Kanman does not create a separate include with only the changed keys. That would define the same `deflayermap` twice, which Kanata rejects as a duplicate layer.

## Validation, reload, and rollback

- Key overrides require `kanata_config`.
- `kanman generate` renders and validates overrides before writing the generated config.
- At runtime, edits to `kanman.toml`, the main `.kbd` file, or a directly included `.kbd` file trigger regeneration.
- The new generated root and include copies are written, then Kanata is asked to reload.
- If generation fails or Kanata rejects the reload, Kanman logs the error and restores the previous generated file and include directory.
- After a successful reload, Kanman cleans up old generated include directories.
- After a successful reload, Kanman reapplies the active rules' layer and any held `on_enter` virtual keys.

Example workflow:

```sh
# Edit a direct include or override while Kanman is running
$EDITOR ~/.config/kanata/layers.kbd

# Kanman regenerates .kanman/kanman.gen.kbd, validates, and reloads
kanman layer        # verify the active layer if needed
```

Check the generated output manually without running the daemon:

```sh
kanman generate
kanata --check --cfg ~/.config/kanata/.kanman/kanman.gen.kbd
```
