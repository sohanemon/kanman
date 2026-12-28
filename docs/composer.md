# Composer

The composer generates Kanata sequences that expand short trigger letters into text. Kanman turns TOML source files into `.kanman/composer.gen.kbd`.

## Source configuration

Set `composer.source` in `kanman.toml` to either one `.toml` file or a directory of top-level `.toml` files:

```toml
kanata_config = "~/.config/kanata/config.kbd"

[composer]
source = "~/.config/kanata/composer"
```

The old top-level `composer_source` key is still accepted as an alias for `composer.source`; set only one of them.

If `composer.source` is omitted, Kanman uses `composer/` beside `kanata_config` when that directory exists. `kanata_config` is required for composer generation. Directory sources are read non-recursively and sorted by filename; every source file must have a `.toml` extension.

## Source files

Each source file may contain a `matches` table:

```toml
[matches]
# plain value
"brb" = "be right back"

# value with aliases and a documentation comment
"ty" = { value = "thank you", aliases = ["thx", "tys"], description = "Thanks" }

# generated suffix triggers: sym! and sym?
"sym" = { "!" = "wow!", "?" = "huh?" }
```

Supported value forms:

| Form | Result |
| --- | --- |
| `"trigger" = "text"` | One trigger. |
| `"trigger" = { value = "text", aliases = ["a", "b"], description = "..." }` | Trigger plus aliases, all expanding to the same text. `aliases` is optional. `description` adds an informational comment. |
| `"base" = { "!" = "wow!", "?" = "huh?" }` | One trigger per suffix, formed by concatenating `base` and suffix. |

Rules:

- Triggers may contain only lowercase ASCII letters `a`–`z`; digits, uppercase, and other characters are rejected.
- Duplicate triggers across all source files are rejected, with both filenames reported.
- A directory with no `.toml` files is rejected.
- Files are processed in sorted filename order.

## Text syntax

Expansion text supports these escapes:

| Syntax | Output |
| --- | --- |
| `\n` | Newline |
| `\t` | Tab |
| `\\` | Literal backslash |
| `\|` | Literal pipe |
| `|` | Cursor marker; not included in the pasted text |

Text after `|` becomes left-arrow moves after the paste, positioning the cursor at the marker.

Example:

```toml
[matches]
"sig" = "Best,\nOneman|\n"
```

This pastes `Best,\nOneman\n`, then moves the cursor left past the trailing newline.

## Generated output

Kanman writes `~/.config/kanata/.kanman/composer.gen.kbd` (beside the main config). The file starts with:

- a generated-file warning,
- Kanman's private `(deftemplate _seq (name keys action) ...)` template,
- one `(t! _seq trigger (keys) (macro ...))` entry per trigger.

The private `_seq` template defines the configured leader sequences (default: `S-scln`) and prepends backspace cleanup so the leader's `:` is removed before expansion. The generated root config includes `composer.gen.kbd` automatically when composer generation is configured.

Expansions use the configured `composer.paste_command` (default: `(cmd wtype -- ...)`) with raw strings, allowing newlines, backslashes, and Unicode text without Kanata escape issues. The configured command must be available on `PATH` when a sequence is triggered.

## Auto-generation and reload

While `kanman` is running:

- Changes to a configured composer file or top-level `.toml` files in a composer directory trigger composer regeneration.
- Kanman validates the full generated root config with `kanata --check`.
- On success, Kanata reloads the generated config.
- On failure, Kanman logs the error and restores the previous `composer.gen.kbd`.

```sh
$EDITOR ~/.config/kanata/composer/me.toml
# Save; Kanman regenerates, validates, and reloads automatically

kanman generate   # generate both composer and root files when Kanman is not running
```

Source TOMLs are never edited.
