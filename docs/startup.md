# One-command startup

`kanman` runs Kanata and owns the full local startup flow. No separate restart script is needed.

## What running `kanman` does

`kanman` performs these steps synchronously before watching window focus:

1. Loads the configuration and detects the active window manager.
2. Generates configured files when key overrides or a composer source exist:
   - `.kanman/composer.gen.kbd`
   - `.kanman/kanman.gen.kbd`
   - direct-include copies under `.kanman/.kanman-generated-includes-*`
3. Validates the selected Kanata config with `kanata --check`.
4. Stops any running `kanata` process with `pkill -x kanata` and waits for it to exit.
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
        ├── include-0.kbd
        └── include-1.kbd
```

- `kanman.gen.kbd` is the generated root config used to start and reload Kanata.
- `composer.gen.kbd` contains generated composer sequences plus Kanman's private `_seq` template.
- `.kanman-generated-includes-*` directories hold patched copies of files included directly by the root config.
- Source `.kbd` files and composer TOML files are never modified.

## Two entry points

```sh
kanman            # generate if needed, validate, replace running Kanata, start, and watch
kanman generate   # generate files only; does not start or stop Kanata
```

`kanman generate` requires at least one configured key override or a composer source. Generated files are written atomically; validation failures keep the previous generated file when possible.

See [key-overrides.md](key-overrides.md) and [composer.md](composer.md) for what produces each generated file.
