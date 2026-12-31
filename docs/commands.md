# CLI commands

```text
Usage: kanman [OPTIONS] [COMMAND]

Commands:
  init                      Initialize config and install/start the user service
  generate                  Generate key-override and composer config files
  doctor                    Check config, generated files, service, runtime, and window detection
  layers                    List Kanata layers as JSON
  layer [NAME]              Show the current layer, or switch to NAME
  info                      Show details for the current layer
  key <NAME> [ACTION]       Trigger a Kanata virtual key [default: tap]
  window [--delay <SECONDS>] Show the focused window, optionally after a delay
  help                      Print help

Options:
  -p, --port <PORT>         Kanata port or IP:PORT [default: 10000]
  -c, --config <PATH>       Config file [default: first existing supported XDG path]
  -v, --verbose...          More logs (-v debug, -vv trace)
  -q, --quiet               Log errors only
  -V, --version             Print version
  -h, --help                Print help
```

Global options can be placed before or after a subcommand:

```sh
kanman -p 5829 layer
kanman layer --port 5829
```

## No subcommand

```sh
kanman
```

Generates configured files, validates the selected Kanata config, replaces any running Kanman and Kanata processes, starts Kanata, and watches window focus, config files, and composer sources. Valid changes hot reload; invalid changes leave the previous working setup active.

## `init`

```sh
kanman init
kanman --config ~/.config/kanata/kanman.toml init
```

Creates the starter config only if missing, validates the selected Kanata config, generates configured files, installs the user systemd service only if missing, then reloads systemd and enables/starts `kanman.service`. Existing config and service files are preserved. If an existing unit does not select the requested config or port, initialization stops rather than replacing it. Kanata and the Kanata source config must already be available.

A newly installed unit uses the current Kanman executable and selected config path/port. For the service, `kanata_config` must be absolute or use `~/...`; relative paths are rejected because systemd starts from a different working directory. Run `kanman doctor` after initialization to verify the setup.

## `generate`

```sh
kanman generate
```

Generates `.kanman/composer.gen.kbd` and/or `.kanman/kanman.gen.kbd` without starting or stopping Kanata. Exits with an error when no key overrides or composer source are configured.

## `doctor`

```sh
kanman doctor
```

Checks the Kanman TOML, Kanata source and generated config syntax, composer source, user-service state, Kanata TCP runtime, and focused-window detection. It does not generate files or change service/process state. Configuration and syntax errors exit nonzero; unavailable optional runtime checks are reported as warnings.

## Layer commands

```sh
kanman layers          # JSON array of known Kanata layers
kanman layer           # current layer name
kanman layer nav       # switch to layer `nav`
kanman info            # JSON details for current layer
```

These commands talk to a running Kanata TCP server. `--port` selects its port or address.

## Virtual keys

```sh
kanman key caps        # tap virtual key `caps`
kanman key caps press  # Press, Release, Tap, or Toggle
```

Action names are case-insensitive. The default action is `tap`.

## Window inspection

```sh
kanman window
kanman window --delay 2
```

Prints the focused window's class and title using the detected window manager. See [window-detection.md](window-detection.md).

## Logging

```sh
kanman -v              # debug logs
kanman -vv             # trace logs
kanman -q              # errors only
```
