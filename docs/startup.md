# One-command startup

`kanman` runs Kanata and owns the full local startup flow. No separate restart script is needed.

## What running `kanman` does

`kanman` performs these steps synchronously before watching window focus:

1. Loads the configuration and detects the active window manager.
2. Generates configured files when key overrides or a composer source exist:
   - `.kanman/composer.gen.kbd`
   - `.kanman/kanman.gen.kbd`
   - patched include copies under `.kanman/.kanman-generated-includes-*` only when an override targets a directly included file
3. Validates the selected Kanata config with `kanata --check`.
4. Replaces any running `kanman` process, then stops any running `kanata` process with SIGTERM (using SIGKILL if needed) and waits for it to exit.
5. Starts Kanata with `--cfg <config> -p <address>`.
6. Waits until Kanata's TCP server responds, then watches focus changes.

If generated files exist and are required, Kanata starts with `.kanman/kanman.gen.kbd`. Otherwise Kanata starts with the configured source file, normally `~/.config/kanata/config.kbd`.

## Generated file layout

All generated files live in `.kanman/` beside `kanata_config`:

```text
~/.config/kanata/
├── config.kbd
├── kanman.toml
└── .kanman/
    ├── kanman.gen.kbd
    ├── composer.gen.kbd
    └── .kanman-generated-includes-<pid>-<n>/
        ├── .kanman-generated
        └── include-0.kbd
```

- `kanman.gen.kbd` is the generated root config used to start and reload Kanata.
- `composer.gen.kbd` contains generated composer sequences plus Kanman's private `_seq` template.
- Direct includes without overrides are referenced by absolute path to their original files. A `.kanman-generated-includes-*` directory is created only when an override patches a directly included file, and it contains only those patched copies.
- Stale `.kanman-generated-includes-*` directories are removed after successful generation.
- Source `.kbd` files and composer TOML files are never modified.

## Two entry points

```sh
kanman            # generate if needed, validate, replace running Kanman and Kanata, start, and watch
kanman generate   # generate files only; does not start or stop Kanata
```

`kanman generate` requires at least one configured key override or a composer source. Generated files are written atomically; validation failures keep the previous generated file when possible.

See [key-overrides.md](key-overrides.md) and [composer.md](composer.md) for what produces each generated file.
