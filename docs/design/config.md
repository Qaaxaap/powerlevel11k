# Configuration

The engine reads one TOML file. This document defines the file discovery, the style model and the error policy. It does not define every engine segment; those arrive with their renderers.

## File discovery

`--config` / `-c <path>` names the file explicitly. A missing or unreadable explicit file is an error.

Without `-c`, the engine reads `dirs::config_dir()/p11k/config.toml`. If that file does not exist, the engine starts the shell without a header. There are no presets yet.

There is no environment variable, `include`, `extends` or built-in preset fallback. A future preset feature can add one, but the file format does not reserve a field for it now.

## Top-level

```toml
version = 1
icon-mode = "nerdfont"
```

`version` is required and must be `1`. `icon-mode` is `nerdfont`, `compatible` or `ascii`. The field is optional; the default follows the locale when the icon renderer lands.

The recognized tables are `defaults`, `layout`, `segments`, `separators`, `frame`, `icons`, `dir-classes` and `vcs-remote-icons`. Unknown keys and unknown top-level tables are errors.

## Colors

A color is one of:

- an integer `0`–`255` for the 256-color palette;
- a string `#rrggbb` for truecolor;
- `"default"` for the terminal default;
- one of `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white` and their `bright` variants.

## Styles

A style has three optional fields:

```toml
[segments.dir.style]
fg = 39
bg = 238
bold = false
```

`fg` and `bg` are colors; `bold` is a boolean. An omitted field inherits from the next level.

`[defaults]` is the root style for segments:

```toml
[defaults]
fg = "default"
bg = "default"
bold = false
```

A segment with no `bg` and no `defaults.bg` is transparent.

## Layout

```toml
[layout]
left = [
  ["dir"],
  [{ text = "  " }],
]
right = []

prompt-add-newline = 0
transient = false
show-ruler = false
right-indent = 1
```

`vcs`, `status`, `time`, `context` and the rest of the segment catalogue are the target model. The current engine accepts `dir` and inline `text` items; any other segment name is rejected until its renderer lands. `"text"` is not a segment reference in a layout line; use an inline table.

`left` and `right` are arrays of lines. A line is an array of items. An item is one of:

- a segment name: `"dir"`;
- an inline table with `text` and its own optional style: `{ text = "  ", fg = 8 }`;
- an inline table with `segment` and optional `joined`: `{ segment = "vcs", joined = true }`.

The string form is shorthand for `{ segment = "dir" }`. `joined` removes the separator between this item and the item on its left. It replaces the old `_joined` name suffix.

`prompt-add-newline` inserts blank lines between prompts. `transient` is `false`, `true` or `"same-dir"`. `show-ruler` draws a full-width ruler above the header. `right-indent` reserves columns to the right of the right column.

A line with no items is written `[]`. The engine does not invent a line that the configuration does not declare.

## Segments

```toml
[segments.dir]
icon = "folder"
icon-fg = 39
icon-before-content = false
disabled = false

[segments.dir.style]
fg = 39
bg = 238

[segments.dir.states.ANCHOR.style]
fg = 39

[segments.dir.behavior]
shorten-strategy = "truncate_to_unique"
shorten-dir-length = 1

[segments.dir.parts]
left = ""
middle = ""
right = ""
```

`icon` names an entry in `[icons]`. When omitted, the segment uses its built-in icon name. `icon-fg` overrides the icon color; otherwise the icon uses the segment foreground. `icon-before-content` puts the icon on the left of the content. `disabled` keeps the definition but skips rendering.

`style` is the segment's base style. `states.<NAME>.style` overrides it for a state, and `states.<NAME>.char` replaces the segment's glyph for glyph segments. State names are uppercase. The fallback is state style, then segment style, then `[defaults]`.

`behavior` is a separate table from `style`. A key in `behavior` belongs to the segment implementation, not to the presentation layer. Unknown behavior keys are errors. This separation is deliberate: presentation can be styled without knowing what a segment measures.

`parts.left`, `parts.middle` and `parts.right` attach text around the icon and content. `left` precedes the icon, `middle` sits between icon and content, `right` follows the content. They inherit the segment style and expand environment variables.

## Static text

Every layout text item carries its own style. Two text items on the same line are independent:

```toml
left = [
  [
    { text = "A", fg = 1, bg = 0, bold = true },
    { text = "B", fg = 2 },
    "dir",
  ],
]
```

`A` uses `fg = 1`, `bg = 0`, `bold = true`; `B` uses `fg = 2` and inherits the rest. They do not share a style.

A text item with no style fields uses the `[segments.text]` style:

```toml
[segments.text.style]
fg = 8
```

Inline fields win over `[segments.text]`, which wins over `[defaults]`. `[segments.text]` is a fallback, not a shared style: an inline `fg` on one item does not affect the next item.

Text expands `$VAR` and `${VAR}`; `$$` is a literal `$`. An unset variable expands to an empty string. The first header slice renders text literally; expansion belongs to the renderer work.

## Separators

```toml
[separators]
segment = ""
sub = ""
gap = ""
sub-fg = "default"
gap-fg = "default"

[separators.left]
start = ""
end = ""

[separators.right]
start = ""
end = ""
```

`segment` separates two segments. `sub` separates segments with the same background, so it sits on that background. `gap` fills the space between the left and right columns.

`left.start` and `left.end` bracket the left column; `right.start` and `right.end` bracket the right column. `sub-fg` colors the sub separator; `gap-fg` colors the gap filler. The powerline arrows themselves use the neighboring segment backgrounds and need no separate color.

## Frame

```toml
[frame.style]
fg = 8

[frame.first]
prefix = "╭─"
suffix = "╮"

[frame.newline]
prefix = "│ "
suffix = "│"

[frame.last]
prefix = "╰─"
suffix = "❯ "
```

`frame.style` is the default for every piece. A piece is a string or an inline table with `text` and optional `fg`, `bg`, `bold`.

`first` is the first header row. `newline` is each later header row. `last` is the input line; `last.prefix` and `last.suffix` are part of the shell prompt and do not affect header geometry.

Frame pieces inherit `fg` and `bold` from `[defaults]`, but not `bg`. A frame background stays transparent unless the piece sets it.

## Icons

```toml
[icons.folder]
nf = "󰉋"
compat = ""
ascii = ""
```

The slots are `nf`, `compat` and `ascii`. An empty string means that mode has no glyph. An omitted slot falls back to the engine's built-in glyph for that icon name and mode.

The icon name is the key: `folder`, `git`, `python`, `ok`, `error` and so on. Segments reference a name through `segments.<name>.icon`, or use their built-in name when the field is absent.

The glyph color comes from `segments.<name>.icon-fg`, then the segment foreground, then `[defaults]`. Icons do not carry their own style.

## Directory classes

```toml
[[dir-classes]]
pattern = "~/work/**"
state = "WORK"
icon = "star"
```

`dir` matches `$PWD` against each class in order. The first match picks the state and icon. `pattern` supports `~`, `*`, `?`, `[...]` within a path component and `**` across components. The class table replaces the old flat `dir-classes` node.

## Remote icons

```toml
[vcs-remote-icons]
github = ""
gitlab = ""
```

`vcs` matches the remote URL against these keys in declaration order. An unmatched remote uses the default git icon.

## Validation

- `version` is required and must be `1`.
- Unknown keys, unknown segment names and unknown behavior keys are errors. Icon names will be validated when the icon renderer lands.
- A color outside the accepted forms is an error.
- `layout.left` and `layout.right` must exist; either may be empty.
- `prompt-add-newline` is a non-negative integer; `right-indent` is an integer from 0 to 65535.
- `transient` is a boolean or `"same-dir"`.
- A layout text item accepts only `text`, `fg`, `bg` and `bold`; any other key is an error.
- A segment name in a layout line must be one the engine implements; unknown names are errors. A missing `[segments]` definition uses engine defaults.
- An explicit `-c` file that is missing, unreadable or invalid is an error. A default file that exists but cannot be read or parsed is also an error. A missing default file is not an error; it disables the header.

## Crates

| Role | Crate |
| --- | --- |
| TOML | `toml` |
| Serde types | `serde` |
| Error path | `serde_path_to_error` |
| JSON Schema | `schemars` |
| Later config writer | `toml_edit` |

No hand-written TOML parser. The shared config types derive `JsonSchema`. A segment's `behavior` stays a JSON value for now, so per-segment behavior schemas are still to do; generating and checking in the schema file is also still to do.

## Implementation status

- File discovery, parsing and validation are implemented.
- The header renders the first `layout.left` line, the `dir` segment and inline `text` items. `[segments.text]` supplies the default text style; a `"text"` segment reference is rejected.
- Text styles are parsed but not painted yet; text is rendered literally.
- Styles, right column, separators, frame, icons, dir classes and VCS remote icons are parsed but not rendered yet.
- The schema file and a `just` recipe for it are still to do.

## Not in scope

- Presets.
- `include` / `extends`.
- Environment variables for file discovery.
- Config as code.
- Per-instance style overrides beyond inline `text`.
