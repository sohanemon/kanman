# Window detection and focus events

Kanman detects the active window manager from the environment and watches focus changes without polling.

## Supported environments

| Environment | Detection | Active window source |
| --- | --- | --- |
| Hyprland | `WAYLAND_DISPLAY` and `HYPRLAND_INSTANCE_SIGNATURE` | Hyprland socket request `j/activewindow` |
| Sway | `WAYLAND_DISPLAY` and `SWAYSOCK` | Sway IPC tree, focused node |
| Niri | `WAYLAND_DISPLAY` and `NIRI_SOCKET` | Niri event stream / focused window |
| X11 | `DISPLAY` when no Wayland session is active | `_NET_ACTIVE_WINDOW`, `_NET_WM_NAME`, and `WM_CLASS` |

On Wayland, the environment variables are checked in this order: Hyprland, Sway, Niri. An unsupported Wayland compositor exits with an error.

## Inspect the focused window

Use `kanman window` to print the current class and title:

```sh
kanman window
kanman window --delay 3
```

`--delay` waits the given number of seconds before querying, which is useful when switching windows and running the command from a binding.

Use the printed class to write a rule:

```toml
[[rules]]
class = "^firefox$"
layer = "web"
```

## Focus event behavior

- Kanman listens for focus/title/close signals appropriate to the detected window manager.
- Focus events are compared with the last handled window; duplicate focus updates are ignored.
- Each effective focus change finds the first matching rule, applies its layer and actions, then re-reads overrides for that rule.
- If the window manager closes the event stream, Kanman exits with an error.

See [app-rules.md](app-rules.md) for matching and action behavior.
