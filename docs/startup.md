# One-command startup

Use `kanman` wherever you normally run `kanata`. It owns the full local startup flow: generation, validation, process replacement, starting Kanata, and live watching. No separate restart script is needed.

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
6. Waits until Kanata's TCP server responds.
7. Watches focus changes, `kanman.toml`, Kanata config and direct includes, and composer sources.

If generated files exist and are required, Kanata starts with `.kanman/kanman.gen.kbd`. Otherwise Kanata starts with the configured source file, normally `~/.config/kanata/config.kbd`.

## Safe live reload

Kanman is designed to stay usable while you edit:

- A valid config or Kanata change is generated, validated, and reloaded automatically.
- An invalid `kanman.toml` logs an error and keeps the previous valid config.
- A Kanata change that fails `kanata --check` or reload is rolled back, leaving the last working config active.
- Composer changes use the same validation and rollback flow.

You can edit and save normally; broken intermediate saves do not break your active keyboard setup.

## Keep Kanman and Kanata running

The repository includes [`systemd/kanman.service`](../systemd/kanman.service), which starts Kanman with the graphical session. Kanman starts and owns Kanata; do not enable a separate Kanata service alongside it. If Kanman exits unexpectedly or its Kanata child exits, systemd restarts Kanman, which validates the current config before replacing processes and starting again. A config that fails validation is not used.

Bootstrap the config and user service with one command:

```sh
kanman init
kanman doctor
```

`kanman init` preserves existing config and service files. If no service exists, it installs one using the current Kanman executable, selected config, and port; it then reloads systemd and enables/starts the service. If an existing service does not select the requested config or port, initialization stops without overwriting it. Kanata and its source config must already be installed/available. Check status and logs with:

```sh
systemctl --user status kanman.service
journalctl --user -u kanman.service -f
```

To use the interactive terminal instead, stop the service first with `systemctl --user stop kanman.service`, then run `kanman`.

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
