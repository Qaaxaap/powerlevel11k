# Configuration

The engine reads one TOML file. This document is the target configuration model. The current parser still implements the earlier partial layout; the status section at the end records the migration order.

`version` is the configuration format version. The phrase "initial implementation" below means the first complete implementation of this document, not `version = 1`.

The old KDL specification has been removed. TOML is the only config language.

Everything through the p10k compatibility section is normative. The implementation-status section is a roadmap and does not define accepted configuration.

## File discovery

`--config` / `-c <path>` names the file explicitly. A missing or unreadable explicit file is an error.

Without `-c`, the engine reads `dirs::config_dir()/p11k/config.toml` (`~/.config/p11k/config.toml` on Linux, `~/Library/Application Support/p11k/config.toml` on macOS). If that file does not exist, the engine starts the shell without a header. Presets and preset export are only a pre-design. See [the maintenance note](notes/2026-12-24-presets-and-export.md). Neither is implemented yet.

No environment variable selects a config file, a preset or an include. `dirs::config_dir()` may consult the platform's standard config-directory environment, but that is library behavior, not a config discovery feature.

There is no `include`, `extends` or built-in preset fallback. A future preset feature can add one, but the file format does not reserve a field for it now.

## Top-level tables

```toml
version = 1
icon-mode = "nerdfont"

[defaults]
fg = 250
bg = "none"
bold = false

[layout]
left = [["dir"]]
right = []

[segments.dir]
fg = 39

[separators]
icon-padding = "moderate"

[frame]
[ruler]
char = "─"
fg = 8

[icons.folder]
nf = "󰉋"
compat = ""
ascii = "f"

[[dir-classes]]
pattern = "~/work/**"
state = "WORK"

[[vcs-remote-icons]]
pattern = "github"
icon = "git"
```

`version` is required and must be `1`. `icon-mode` is optional.

`layout` is required and must contain `left` and `right`. All other tables are optional. A missing optional table means "use built-in defaults"; a missing `layout` is an error. The top-level example is a complete file; later examples are fragments.

Unknown keys, unknown tables, unknown segment names, unknown states, unknown roles, unknown variables, unknown behavior keys and unknown icon names are errors.

The top-level set is closed:

| Key | TOML type | Required | Default |
| --- | --- | --- | --- |
| `version` | integer `1` | yes | none |
| `icon-mode` | string enum | no | locale-derived |
| `defaults` | table | no | all built-in style values |
| `layout` | table with `left` and `right` arrays | yes | none |
| `segments` | table of segment names to segment definitions | no | empty |
| `separators` | table | no | built-in separators |
| `frame` | table | no | no frame decoration |
| `ruler` | table | no | built-in ruler |
| `icons` | table of icon names to icon definitions | no | built-in icons |
| `dir-classes` | array of tables | no | absent (built-in classes) |
| `vcs-remote-icons` | array of tables | no | built-in p10k domain map (an explicit array replaces it) |

No other top-level key is legal.

`version = 1` fixes this grammar and the meaning of the keys above. It does not freeze the segment vocabulary: adding a segment module makes a new name legal within the same version. A configuration that names a segment absent from the running engine is an error, so a file is portable only across engines that implement the names it uses.

## Identifiers

The grammar is part of the spec:

| Kind | Grammar | Example |
| --- | --- | --- |
| segment name | `[a-z][a-z0-9_]*` | `dir`, `prompt_char` |
| state name | `[A-Z][A-Z0-9_]*` | `WORK`, `REMOTE_SUDO` |
| role name | `[A-Z][A-Z0-9_]*` | `ANCHOR` |
| variable name | `[a-z][a-z0-9_]*` | `host_short` |
| environment variable | `[A-Za-z_][A-Za-z0-9_]*` | `HOME` |
| icon name | `[a-z][a-z0-9_-]*` | `git`, `git-branch` |

Segment and variable names are case-sensitive and lowercase. State and role names are case-sensitive and uppercase. `dir-classes.state` uses the state grammar. TOML field names such as `icon-before-content` are not identifiers; they are fixed keys defined by this document.

## Template grammar

`content` and `parts` text are templates. The scanner is:

```text
{{                 -> literal {
}}                 -> literal }
{name}             -> segment variable named by the variable grammar
{env:VAR}          -> environment variable named by the environment grammar
```

`{env:VAR}` reads the prompt-time environment snapshot: the shell's exported environment as it stands at the prompt that produced the current header. See Content templates for the lookup and fallback rules.

Scanning is left to right. `{{{name}}}` is `{{` + `{name}` + `}}`, producing a literal `{`, the value, and a literal `}`. A single unmatched `{` or `}` is an error. Variable values are inserted verbatim and are not parsed again, so a value containing braces does not create another placeholder.

`frame` pieces, `separators` strings and `ruler.char` are literal strings, not templates. They never expand `{}` or environment variables.

## Colors

Colors are TOML values. Integers may be bare; everything else is a quoted string:

```toml
fg = 39
bg = "none"

# alternative values for one key:
# fg = "#rrggbb"
# fg = "default"
# fg = "brightred"
```

Accepted forms:

- integer `0`–`255` for the 256-color palette;
- string `"#rrggbb"` for truecolor;
- string `"default"` for the terminal default;
- string `"none"` for no background; valid only for `bg`;
- the lowercase names `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `brightblack`, `brightred`, `brightgreen`, `brightyellow`, `brightblue`, `brightmagenta`, `brightcyan`, `brightwhite`.

Names are lowercase. `#rrggbb` and names must be quoted because TOML does not allow a bare `#` or an unquoted color name.

A segment is transparent when its effective background is `none`. A missing `bg` inherits through the fallback chain; it is transparent only when no level sets a background and `defaults.bg` is absent or `none`.

## Defaults and built-in values

```toml
[defaults]
fg = 250
bg = "none"
bold = false
```

`defaults` contains only `fg`, `bg` and `bold`. It never provides content, icon, parts or behavior.

Built-in values, used when no configuration level sets the property:

| Property | Built-in |
| --- | --- |
| `defaults.fg` | `"default"` |
| `defaults.bg` | `"none"` |
| `defaults.bold` | `false` |
| `segment.icon-before-content` | `"auto"` |
| `segment.parts.left` / `right` | `""` |
| `segment.parts.middle` | `" "` when both icon and content exist |
| `separators.*.segment` / `sub` | `""` |
| `separators.left.start` / `right.end` | `""` |
| `separators.left.end` | `separators.left.segment` |
| `separators.right.start` | `separators.right.segment` |
| `separators.*.left-space` / `right-space` | `" "` |
| `separators.*.sub-fg` | `"default"` |
| `separators.icon-padding` | `"moderate"` |
| `layout.prompt-add-newline` | `0` |
| `layout.show-ruler` | `false` |
| `layout.transient-prompt` | `"off"` |
| `layout.right-indent` | `1` |
| `ruler.char` | `"─"` |
| `ruler.fg` | `"default"` |
| frame pieces | absent; no decoration |
| frame style | inherits `defaults.fg` and `defaults.bold`; `bg = "none"` |
| `icon-fg` | resolved foreground of the instance |

If a frame table is absent, that decoration is not drawn. If `[separators]` is absent, separator glyphs are empty and boundary spaces use the built-in one space.

## Fallback model

A segment has a definition-level configuration and any number of layout instances. The same segment may appear several times with different overrides.

Every presentation property resolves independently:

```text
instance state
→ instance base
→ segment state
→ segment base
→ defaults
→ built-in default
```

`defaults` is a style fallback, not a source of segment content. Segment behavior is not part of this chain; it supplies the default content, icon, state list and variables, not presentation properties.

A segment reports a state list, most specific first. At each level, states are tried in that order. The first state that sets the property wins. States the configuration does not mention are skipped, and only after the whole chain has no value does the level's base value apply.

The level order is deliberate. An explicit `fg` on a layout instance overrides the segment's state color for that position. p10k has no instance level, so its state lookup looks more specific; here the position override is the stronger statement.

`behavior` is separate from presentation and resolves as:

```text
instance behavior
→ segment behavior
```

An instance behavior table overrides individual keys of the segment behavior table. It is a shallow overlay; nested tables are replaced as a whole. Unknown behavior keys are errors for that segment.

`states`, `roles` and `parts` are overlays, not whole-table replacements:

- a state entry only supplies the fields it contains; missing fields continue down the chain;
- a role entry only supplies `fg`, `bg` and `bold`; missing style fields continue down the chain;
- a styled part must set `text`; its `fg`, `bg` and `bold` fields resolve independently and fall through the lower part pieces.

`content` and `icon` are whole-value overrides, not property merges. The first configured value wins; `""` stops the search and hides that part.

The field-specific chains are:

```text
content:
instance state → instance → segment state → segment → behavior default

icon:
instance state → instance → segment state → segment → behavior default icon

parts.<PART>:
text: instance state → instance → segment state → segment → built-in default
style: the main presentation chain, including defaults; the highest part piece that sets the field wins

icon-fg:
the main presentation chain; if no level sets it, the resolved foreground of the instance
```

`icon-before-content` follows the main presentation chain. `behavior` values are not part of any presentation chain.

## Layout

```toml
[layout]
left = [
  ["context", "dir"],
  ["vcs"],
]
right = [
  ["time"],
]

prompt-add-newline = 0
show-ruler = false
transient-prompt = "off"
right-indent = 1

[layout.input]
left = [["context", "dir", "prompt_char"]]
right = [["time"]]
```

`left` and `right` are arrays of header rows. A row is an array of segment instances. `layout.input` is optional and has at most one left row and one right row; it is the row the user types on.

Header rows are paired by index after padding the shorter side. When `right` has more rows, the `left` column is padded at the top. When `left` has more rows, the `right` column is padded at the bottom. Empty rows are preserved; the engine never collapses a declared row. A p10k `newline` element maps to a row boundary in the corresponding array.

`prompt-add-newline` inserts that many blank rows before the ruler and header. The rows belong to the fixed prompt geometry and count toward the reserved header height. `show-ruler` draws one ruler row immediately below those blank rows and above the first header row. `right-indent` reserves columns to the right of the right column, from 0 to 65535.

`transient-prompt` selects whether a submitted prompt folds to a single line: `off` (the default), `always`, or `same-dir`. `same-dir` folds when the prompt's working directory equals that of the last prompt whose command line was submitted or interrupted with Ctrl-C; the first prompt is not folded. The engine records that directory when the line finishes, so a redraw or a shell re-prompt before then does not change the decision. The folded line is a separate left-only transient prompt, independent of `layout.input` and of the header; it has no right prompt. The current implementation renders a fixed placeholder `❯ ` until the `prompt_char` segment exists. `layout.input.right` and header right columns belong to the normal prompt and are not printed on the transient line. zsh, fish, pwsh and bash with ble.sh implement the fold; plain bash keeps the full prompt. The bash template detects ble.sh after the user rc and refreshes that check at each prompt; there is no separate shell kind or flag for it.

A header row's right side is omitted when the row's left side, right side, frame pieces and `right-indent` do not fit in the terminal width. The left side stays intact. Each header row makes this decision independently. If the left side alone exceeds the terminal width, the left content is clipped to the terminal width; it is not wrapped. Input-row fitting is the shell's responsibility.

When `layout.input` is absent, the engine contributes no input segments. `frame.last` is ignored and the shell keeps its existing prompt.

When `layout.input` is present but both rows are empty, the input segment area is empty; `frame.last` is still applied.

### Layout items

Every item is a segment instance:

```toml
left = [[
  "dir",
  { segment = "vcs", joined = true },
  { segment = "text", content = "hello", icon = "star", fg = 2 },
  { text = "hello", fg = 2 },
]]
```

- `"dir"` is shorthand for `{ segment = "dir" }`.
- `{ text = "hello" }` is shorthand for `{ segment = "text", content = "hello" }`.
- An item must contain exactly one of `segment` or `text`. `{ text = "a", content = "b" }` is an error.
- `joined = true` removes the separator and the `left-space` before this instance. The previous instance's `right-space` remains, so the boundary can still contain that text. It does not merge backgrounds, styles or content, and it has no effect on the first visible item.
- Instance fields override the segment definition according to the fallback model.

### Row assembly

A header row is assembled in this order:

```text
frame.<row>.prefix
→ separators.left.start, when the left column is non-empty
→ left blocks and their separators
→ separators.left.end, when the left column is non-empty
→ separators.right.start, when the right column is non-empty
→ right blocks and their separators
→ separators.right.end, when the right column is non-empty
→ frame.<row>.suffix
```

An input row is assembled as:

```text
frame.last.prefix
→ separators.left.start, when the left column is non-empty
→ layout.input.left
→ separators.left.end, when the left column is non-empty
→ separators.right.start, when the shell has a right prompt and layout.input.right is non-empty
→ layout.input.right, under the same condition
→ separators.right.end, under the same condition
→ frame.last.suffix, when the shell has a right prompt and layout.input.right is non-empty
   or as a separate right-prompt string at the right edge, when the shell has a right prompt but input.right is empty
   or omitted on bash/pwsh, which have no right prompt
```

For header fitting, the left side includes the frame prefix, `separators.left.start`, the left blocks, `separators.left.end` and their spaces. The right side includes `separators.right.start`, the right blocks, `separators.right.end` and their spaces, plus `frame.<row>.suffix` and `right-indent`. The row's right side is omitted when left plus right exceeds the terminal width.

The right column's items are ordered left-to-right as displayed. The whole right column is aligned to the right edge. `separators.right.start` precedes the first visible item and `separators.right.end` follows the last visible item.

## Segments

A segment definition provides defaults for every instance:

```toml
[segments.dir]
fg = 39
bg = 238
bold = false
icon = "folder"
icon-fg = 39
icon-before-content = false

[segments.dir.roles.ANCHOR]
fg = 39

[segments.dir.roles.SHORTENED]
fg = 8

[segments.dir.parts]
left = ""
middle = ""
right = ""

[segments.dir.behavior]
shorten-strategy = "truncate_to_unique"
shorten-dir-length = 1
```

The presentation fields are:

```text
fg, bg, bold
icon, icon-fg, icon-before-content
content
parts.left, parts.middle, parts.right
roles.<NAME>
states.<NAME>
```

`states.<NAME>` has the same presentation fields except nested `states`. It may contain `roles.<NAME>` style overrides. `roles.<NAME>` contains only `fg`, `bg` and `bold`; it never contains content, icon or parts.

`content` is a template, not the segment's only source of text. When absent, the segment behavior supplies its default content. When set to `""`, the text is explicitly hidden. A configured `content` produces one span with no role, so role styles do not apply to it.

`icon` may be:

```toml
icon = "folder"                              # named entry in [icons]
icon = { nf = "…", compat = "…", ascii = "f" } # inline mode table
icon = ""                                    # explicitly hidden
```

Instances may override presentation fields, `states`, `roles` and `behavior`:

```toml
left = [[
  { segment = "dir", fg = 1, icon = "" },
  { segment = "dir", behavior = { shorten-dir-length = 2 } },
  { segment = "dir", states = { SHORTENED = { fg = 2 } } },
]]
```

### Segment catalogue

Segment names use the identifier grammar `[a-z][a-z0-9_]*`; names starting with `__` are reserved for internal test segments, which register only with the `test-segments` cargo feature and never appear in the public schema or configuration language. The registry declares, for each segment name, its states, roles, variables, behavior schema and input-row support. The full target set, including p11k-specific segments and platform/refresh notes, is in [segments.md](segments.md). This table is the normative initial catalogue:

| Segment | Status | States | Roles | Variables | Default content | Default icon | Input row |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `dir` | implemented | `NOT_WRITABLE`, `NON_EXISTENT`, plus class states | `ANCHOR`, `SHORTENED` | `cwd` | current path | `folder` | yes |
| `text` | implemented | none | none | `env:*` | empty | none | yes |
| `context` | implemented | `ROOT`, `REMOTE_SUDO`, `REMOTE`, `SUDO`, `DEFAULT` | none | `user`, `host`, `host_short` | `{user}@{host_short}` | none | yes |
| `vcs` | implemented | `CLEAN`, `MODIFIED`, `UNTRACKED`, `LOADING`, `CONFLICTED`, `MERGING`, `REBASING`, `REVERTING`, `CHERRY_PICKING`, `BISECTING`, `APPLYING` | `COMMIT`, `BRANCH`, `TAG`, `ACTION`, `REMOTE_BRANCH`, `DIRTY`, `STAGED`, `UNSTAGED`, `UNTRACKED`, `INCOMING`, `OUTGOING`, `STASH` | `workdir`, `branch`, `commit`, `commit_short`, `commit_summary`, `commit_encoding`, `tag`, `action`, `remote`, `remote_name`, `remote_branch`, `remote_url`, `ahead`, `behind`, `push_remote_name`, `push_remote_url`, `push_ahead`, `push_behind`, `stash`, `index_size`, `staged`, `staged_new`, `staged_deleted`, `unstaged`, `unstaged_deleted`, `untracked`, `conflicted`, `skip_worktree`, `assume_unchanged`, `has_staged`, `has_unstaged`, `has_untracked`, `has_conflicted`, `state`, `loading` | built-in p10k formatter | `git` (or remote-icon match) | snapshot |
| `time` | implemented | none | none | `time` | `{time}` | `time` | yes |
| `prompt_char` | planned | `OK`, `ERROR`, `OK_VIINS`, `OK_VIOWR`, `OK_VICMD`, `OK_VIVIS`, `ERROR_VIINS`, `ERROR_VIOWR`, `ERROR_VICMD`, `ERROR_VIVIS` | none | none | `❯` | none | yes |

`env:*` means that `text` accepts `{env:VAR}` but declares no ordinary variable names. The `vcs` row is snapshot-only because its data can be expensive and the input row is not refreshed while typing; its input row uses the last completed result. `implemented` means the segment module, its behavior fields, default formatter and async integration are present; `dir` remains `partial` because shortening, classes and writable rendering are still incomplete.

The input-row capability is one of `yes`, `snapshot` or `no`. `yes` may be rendered on every prompt. `snapshot` is legal in `layout.input`; for a synchronous snapshot, its data is computed once per prompt and reused by repeated instances. For an asynchronous segment, the input row uses the last completed header result, empty until the first result, and never blocks. The snapshot is invalidated when the cwd or a declared input (environment value, file mtime) changes. A pending or failed computation is never shown in the input row, and a failed segment is hidden in the header too. The input row is not refreshed while typing in this target; per-shell live refresh may be added later. `no` makes a segment illegal in `layout.input`. A segment repeated in one input row is allowed unless its schema says otherwise.

`dir` also has built-in classes:

| State | Pattern | Default icon |
| --- | --- | --- |
| `HOME` | `~` | `home` |
| `HOME_SUBFOLDER` | `~/**` | `home-sub` |
| `ETC` | `/etc/**` | `etc` |
| `DEFAULT` | `**` | `folder` |

`ETC` matches `/etc` itself and every path below it; `HOME_SUBFOLDER` matches paths below the home directory.

If `dir-classes` is present, including an empty array, it replaces the built-in class table; if the key is absent, the built-in classes above are used. An empty array therefore leaves every path without a class. User classes are matched in declaration order. A path that matches none of them has no class state. Because the replacement removes the built-ins, a user class may reuse a built-in state name such as `HOME` or `DEFAULT` without a conflict.

The `dir` behavior schema:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `shorten-strategy` | enum: `truncate_to_unique`, `truncate_middle`, `truncate_from_right`, `truncate_to_last`, `truncate_to_first_and_last`, `truncate_absolute`, `truncate_absolute_chars`, `truncate_with_folder_marker`, `truncate_with_package_name` | `truncate_to_unique` | path shortening strategy |
| `shorten-dir-length` | integer `1..=20` | `1` | shortened component length |
| `shorten-delimiter` | string | `"…"` | delimiter inserted by shortening |
| `shorten-folder-marker` | glob string | built-in marker set | directory entries that make a component an anchor |
| `home-abbreviation` | string | `"~"` | replacement for the home directory |
| `path-absolute` | boolean | `false` | always show an absolute path |
| `omit-first-character` | boolean | `false` | omit the leading path separator when shortened |
| `path-separator-foreground` | color | unset | foreground for path separators |
| `path-highlight-foreground` | color | unset | foreground for the last component |
| `path-highlight-bold` | boolean | `false` | bold the last component |
| `show-writable` | `false`, `true`, `"v2"`, `"v3"` | `false` | writability state selection |

These `dir` keys are part of the normative schema. The current renderer may validate a key without painting it; the schema-only keys are listed in the implementation status.

The `vcs` behavior schema:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `branch-icon` | icon name or `""` | `"git-branch"` | branch glyph |
| `commit-icon` | icon name or `""` | `"git-commit"` | commit glyph |
| `untracked-icon` | icon name or `""` | `"git-untracked"` | untracked glyph |
| `staged-icon` | icon name or `""` | `"git-staged"` | staged glyph |
| `unstaged-icon` | icon name or `""` | `"git-unstaged"` | unstaged glyph |
| `dirty-icon` | icon name or `""` | `""` | optional glyph before dirty counts |
| `tag-icon` | icon name or `""` | `"git-tag"` | tag glyph |
| `stash-icon` | icon name or `""` | `"git-stash"` | stash glyph |
| `remote-branch-icon` | icon name or `""` | `"git-remote-branch"` | remote branch indicator |
| `ahead-icon` | icon name or `""` | `"git-outgoing"` | outgoing changes glyph |
| `behind-icon` | icon name or `""` | `"git-incoming"` | incoming changes glyph |
| `loading-icon` | icon name or `""` | `"git-loading"` | loading placeholder glyph |
| `max-num-staged` | integer `-1..` | `1` | `-1` unlimited, `0` hide, `1` icon only, `>1` icon plus capped count |
| `max-num-unstaged` | integer `-1..` | `1` | same encoding |
| `max-num-untracked` | integer `-1..` | `1` | same encoding |
| `max-num-conflicted` | integer `-1..` | `1` | same encoding |
| `max-num-ahead` | integer `-1..` | `-1` | incoming/outgoing display cap; `-1` unlimited, `0` hide, `1` icon only |
| `max-num-behind` | integer `-1..` | `-1` | same encoding |
| `max-index-size-dirty` | integer `-1..` | `-1` | above this many index entries, unstaged/untracked/conflict presence is unknown; `-1` disables |
| `max-commit-summary-length` | integer `0..` | `256` | byte bound for `{commit_summary}` |
| `conflicted-state` | boolean | `true` | select `CONFLICTED` for conflicts; `false` reproduces p10k (`CLEAN` for conflict-only, `MODIFIED` when other changes exist) |
| `hide-tags` | boolean | `false` | hide tags in the default formatter; `{tag}` stays available |
| `show-changeset` | boolean | `false` | show the short commit hash before the branch, or always when detached |
| `changeset-hash-length` | integer `1..=64` | `8` | short hash length |
| `loading-text` | string | locale's `vcs-loading` (`loading` / `读取中`) | text while pending with no completed result; `""` shows only the loading icon. A first-load placeholder uses this text even when `content` is configured |
| `recurse-untracked-dirs` | boolean | `false` | count untracked files recursively instead of one entry per untracked directory with content |
| `shorten-strategy` | enum: `truncate_middle`, `truncate_from_right` | unset | branch shortening strategy; needs both lengths |
| `shorten-length` | integer `1..` | unset | prefix/suffix length when shortening |
| `shorten-min-length` | integer `1..` | unset | minimum branch length to shorten |
| `shorten-delimiter` | string | `"…"` | shortening delimiter |
| `disabled-workdir-pattern` | path glob | unset | hide the segment when the absolute workdir matches |

`disabled-workdir-pattern` uses the same simple glob grammar as `dir-classes.pattern`, anchored against the absolute workdir path. zsh extended glob alternation is not part of that grammar and is listed as a gap. `backends` is not a field: only git is supported, and an explicit `backends` table is rejected like any unknown key.

The `vcs` segment registers the `gitstatus` data source, the p10k state set and the six action-family states (`MERGING`, `REBASING`, `REVERTING`, `CHERRY_PICKING`, `BISECTING`, `APPLYING`). The default formatter follows p10k's `_p9k_vcs_render` order: optional commit hash, branch, tag, action (` | action` suppresses remote branch and dirty/ahead/behind/stash), remote branch when it differs from the local branch, staged/unstaged/untracked components, incoming, outgoing and stash. Each component emits a leading-space role span where p10k has a space, including when both icon and count are hidden, so icon-only components still separate their glyphs; `dirty-icon` has no leading space. `show-changeset = true` or a detached HEAD shows the hash; when a hash is required but no commit exists (`show-changeset = true` on an unborn repository), the formatter displays `HEAD`. An unborn branch with a branch name and `show-changeset = false` displays the branch. When a theme content template is configured, it replaces the default formatter and receives every declared variable; custom content never renders for a hidden segment. A pending first result without a last-known result renders the loading placeholder (`loading-text`/`loading-icon`) instead of the content template.

The scanner caps staged, unstaged, untracked and conflicted counts before the formatter sees them; subcounts are `min(raw_subcount, reported_total)`, which is deterministic and independent of worker thread count. `state` is the first state in the state stack: an action family first, then `CONFLICTED` only when conflicts are known present and enabled, then `MODIFIED`/`UNTRACKED`/`CLEAN`; an unknown conflict flag from `max-index-size-dirty` does not select `CONFLICTED`. While loading without a completed result only `LOADING` is emitted. A pending refresh that has a last-known result renders the old data with state `LOADING`. A known hidden result (non-repository or disabled workdir) stays hidden while refreshing instead of showing the loading placeholder. The `vcs` async key contains the cwd and the prompt-time `GIT_DIR`/`GIT_WORK_TREE`; other Git environment variables use the engine process environment. The engine's async cache keeps up to 16 recent keys per behavior so returning to a directory restores its last-known result while the refresh is pending; the scanner's repository cache keeps up to 8 repositories.

`text` has an empty behavior schema. `context` has two behavior fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `default-user` | string | `""` | user name shortened locally when the session is not remote |
| `always-show-context` | boolean | `false` | disable the `default-user` shortening |

`time` has two fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `format` | strftime string | `"%H:%M:%S"` | format of `{time}` |
| `realtime` | boolean | `true` | repaint the header every second while the prompt is idle |

The format is rendered with jiff, which is locale-agnostic for `%a`/`%A`, `%b`/`%B` and `%p`/`%P`; `%c`/`%r`/`%X`/`%x` use a default unknown locale and do not consult `LC_TIME`. An invalid strftime format is rejected when the behavior table compiles. The time zone comes from `TZ` in the prompt environment snapshot; an invalid value falls back to the system local time zone (ignoring the engine process's `TZ`) with one warning per distinct value. A shell-local `TZ` that is not exported is not in the snapshot and cannot affect the segment.

With `realtime = true`, a `time` instance in the header triggers an engine timer that repaints the header at each wall-clock second while the prompt is idle. The timer uses the same anchor and wrapped-input machinery as other in-place header refreshes. `realtime = false` disables the timer; the header time then changes only when another event repaints the header. A `time` instance in `layout.input` is always a prompt-time snapshot and ignores `realtime`: the engine does not repaint the editable input row. If `time` appears in both the header and the input row, the header updates and the input row keeps its prompt-time value.

`prompt_char` has one field:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `overwrite-state` | boolean | `false` | select `VIOWR` when the shell reports overwrite |

The registered segments in the table are `dir`, `text`, `context`, `time` and `vcs`. The planned rows are normative target schemas, not currently registered names; the engine rejects them until their modules exist. Adding a module makes a new segment name legal within `version = 1`.

The p10k compatibility table maps configuration concepts, not every p10k segment parameter. p10k segments not registered in this engine, including `status`, `background_jobs`, `history`, `command_execution_time`, `kubecontext`, language runtimes, cloud segments and the other entries in the p10k prompt arrays, are not implemented yet; the registry rejects them until their modules exist.

### States

State names and their order come from the segment implementation. The configuration may only provide overlays for declared states.

A segment returns a state chain, most specific first. Most segments return one state, such as `MODIFIED` or `CLEAN`. `context` returns exactly one of `ROOT`, `REMOTE_SUDO`, `REMOTE`, `SUDO` or `DEFAULT`; those states are mutually exclusive and do not layer. A state the configuration does not mention is skipped; the base value applies only after the whole chain has no value.

`dir-classes` may introduce class states such as `WORK`. The compiler adds the base state and its derived state names to the `dir` state set, so they can be styled even when `show-writable` is disabled. Derived states are emitted only when the behavior enables them.

### Roles

A segment's content is a list of spans. A span may carry a role declared by the segment:

```text
content = [normal, { role = "ANCHOR", text = "~" }, …]
```

This is segment output, not configuration syntax. The configuration styles roles:

```toml
[[dir-classes]]
pattern = "~/work/**"
state = "WORK"
```

```toml
[segments.dir.roles.ANCHOR]
fg = 39

[segments.dir.states.WORK.roles.ANCHOR]
fg = 2
```

For a role span, each style property resolves as:

```text
instance state roles.<ROLE>
→ instance roles.<ROLE>
→ instance state
→ instance base
→ segment state roles.<ROLE>
→ segment roles.<ROLE>
→ segment state
→ segment base
→ defaults
→ built-in default
```

The first source that sets the property wins. All instance-level sources come before all segment-level sources. A role that sets only `fg` leaves `bg` and `bold` to the state, segment and defaults chain.

A configured `content` template replaces the segment's span list and produces one span with no role. Role styles are then unused for that instance.

### Visibility

A block is visible when at least one of these is non-empty after rendering:

- the content;
- the icon;
- `parts.left`;
- `parts.middle`;
- `parts.right`.

A configured `content = ""` hides content. A configured `icon = ""` hides the icon. An icon whose active mode slot has no glyph is hidden. A template that renders to an empty string is hidden. `parts.middle` renders only when both icon and content exist.

A hidden block does not participate in separator calculation and is skipped when `joined` looks for the previous visible instance. `prompt_char` is usually the only reason an otherwise empty input row remains visible.

## Content templates

The scanner is defined in Template grammar. `content` and `parts` text use it with these rules:

- Variable names are declared by the segment implementation. An unknown name is a compile-time error.
- `{env:VAR}` accepts any environment variable name; it is not declared per segment. An unset environment variable expands to an empty string. The value comes from the prompt-time environment snapshot reported by the shell before the prompt is rendered, so `export`, `unset` and tool activation in the shell affect the next prompt. When no snapshot is available for a prompt, the engine falls back to the environment it inherited at startup. A value that is not valid UTF-8 is converted lossily for terminal text. Segments that need an engine-start value instead of the shell's current value read `env_static` from the segment render context; `{env:VAR}` always follows the prompt-time snapshot.
- Every segment variable is optional. A declared variable that has no value at render time expands to an empty string.
- There is no conditional, default value, date formatting or inline color syntax.
- A segment that needs formatted data exposes formatted variables, for example `{time}`.
- No zsh evaluation, command substitution or prompt escape expansion.

## Icons

```toml
[icons.folder]
nf = "󰉋"
compat = ""
ascii = "f"
```

The slots are `nf`, `compat` and `ascii`. An empty slot means that mode has no glyph. An omitted slot falls back to the engine's built-in glyph for that icon name.

The built-in icon names are `folder`, `home`, `home-sub`, `etc`, `git`, `user`, `lock`, `ok`, `error`, `star`, `time`, the VCS component aliases `git-branch`, `git-commit`, `git-untracked`, `git-staged`, `git-unstaged`, `git-tag`, `git-stash`, `git-remote-branch`, `git-incoming`, `git-outgoing`, `git-loading`, and the remote-provider aliases `git-archlinux`, `git-azure`, `git-bitbucket`, `git-codeberg`, `git-debian`, `git-freebsd`, `git-freedesktop`, `git-gitea`, `git-github`, `git-gitlab`, `git-gnome`, `git-gnu`, `git-kde`, `git-linux`, `git-sourcehut`. Their glyphs are engine assets; this document fixes the names, not the code points.

`[icons.<name>]` defines a new icon or overrides a built-in one with the same name. An inline table accepts only `nf`, `compat` and `ascii`; any other key is an error. A referenced icon name that is neither built in nor defined in `[icons]` is an error. `dir-classes.icon` and the `vcs` behavior icon fields accept an icon name or `""`; they do not accept an inline table.

`icon-mode` maps to a slot:

| `icon-mode` | Slot |
| --- | --- |
| `nerdfont` | `nf` |
| `compatible` | `compat` |
| `ascii` | `ascii` |

When `icon-mode` is absent, a UTF-8 locale selects `nerdfont`; a non-UTF-8 locale selects `ascii`.

A built-in named icon that omits the active mode slot uses the built-in glyph for its name. A custom `[icons.<name>]` that omits the active mode slot falls back to its `nf` slot; if `nf` is also absent, no glyph is shown. An inline icon table follows the same custom-icon fallback.

`icon-fg` resolves through the same fallback chain as the other presentation fields. When it is unset at every level, the icon uses the resolved foreground of the instance; if that is also unset, it uses `defaults.fg`.

`icon-before-content` is `"auto"`, `true` or `false`. `"auto"` puts the icon before the content on a left column and after it on a right column. The built-in value is `"auto"`.

`icon-padding` is an enum:

```toml
[separators]
icon-padding = "moderate"
```

- `none`: no automatic space between icon and content.
- `moderate`: a space only when both icon and content exist.
- `always`: a space whenever an icon exists.

The automatic padding sits between the icon and the content, on the content side, regardless of `icon-before-content`. The default is `moderate`.

Automatic padding and `parts.middle` stack. With the default `moderate` padding and the default `parts.middle`, an icon and content are separated by two spaces.

## Parts

`parts` are attached text around the icon and content:

```text
parts.left
→ icon
→ automatic icon padding
→ parts.middle
→ content
→ parts.right
```

A part is a string or a styled piece:

```toml
[segments.dir.parts]
left = { text = "in ", fg = 8 }
middle = " "
right = ""
```

- `parts.left` precedes the icon.
- `parts.middle` sits between icon and content and is rendered only when both exist.
- `parts.right` follows the content.
- Part text uses the part chain above. Each style field uses the main presentation chain; a styled piece's field is the highest value before that chain.
- Part text uses the same template language as `content`.
- When unset, `parts.middle` defaults to one space. An explicit empty string disables it.

A styled part requires `text` and accepts only `text`, `fg`, `bg` and `bold`; it has no icon or nested `parts`.

When `icon-before-content = false`, or on a right column under `"auto"`, the visual order is:

```text
parts.left
→ content
→ parts.middle
→ automatic icon padding
→ icon
→ parts.right
```

`parts.left` and `parts.right` stay at the line-facing edges; `parts.middle` stays on the content/icon boundary.

The initial implementation has one `parts.middle` per segment. p10k's separate `RIGHT_MIDDLE_WHITESPACE` is not implemented yet; it can be added as a second field without changing the fallback model.

## Separators

```toml
[separators]
icon-padding = "moderate"

[separators.left]
segment = ""
sub = ""
start = ""
end = ""
left-space = ""
right-space = ""
sub-fg = "default"

[separators.right]
segment = ""
sub = ""
start = ""
end = ""
left-space = ""
right-space = ""
sub-fg = "default"
```

`segment` separates two visible segment blocks. `sub` separates neighbours with the same background. `start` and `end` bracket the column. `left-space` and `right-space` are boundary text on each side of a block. `sub-fg` colors the sub separator.

Separator strings are literal text, not templates.

`left-space` and `right-space` inherit the style of the block they touch. At a column edge with no block, they use `defaults`.

Separator colors are not independent of the blocks:

- A left `segment` arrow uses the previous block's background as its foreground and the current block's background as its background.
- A right `segment` arrow uses the current block's background as its foreground and the previous block's background as its background.
- `start` and `end` use the adjacent block's background as their foreground; their background stays at the terminal default.
- A `sub` separator uses the current block's background and `sub-fg`.

A `segment` or `sub` separator requires two adjacent blocks with backgrounds. When either block is transparent, no arrow is emitted. `start` and `end` are emitted only for a non-empty column. When no block background is available, their foreground falls back to the terminal default and their background stays at the terminal default. An empty column emits neither.

`joined = true` suppresses the `segment`, the `sub`, and the `left-space` of the joined instance. The previous instance's `right-space` remains. It does not merge backgrounds.

## Frame and ruler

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
suffix = ""
```

A frame piece is a string or a styled piece with `text`, `fg`, `bg` and `bold`. A piece resolves its own fields first, then `frame.style`, then `defaults` for `fg` and `bold`. It never inherits `defaults.bg`; an explicit `frame.style.bg` applies.

A styled frame piece requires `text`; the only accepted keys are `text`, `fg`, `bg` and `bold`. A string piece is literal text. Frame pieces and separator strings are never templates.

`frame.first` decorates the first header row, `frame.newline` later header rows, and `frame.last` the input row.

`frame.last.prefix` precedes `layout.input.left`. `frame.last.suffix` is the line-end decoration. The input prompt glyph belongs in `layout.input.left` as a text or `prompt_char` item; it is not the frame suffix.

On zsh and fish, `frame.last.suffix` follows `layout.input.right` when its rendered string is non-empty. When the row is absent or renders empty, the suffix is a separate right-prompt string at the right edge; it does not follow `layout.input.left`. On bash and pwsh, which have no right prompt, `separators.right.start` and `right.end` are omitted and `frame.last.suffix` is omitted as well: it is a row-end decoration and cannot be right-aligned, so it is not appended to the left column.

```toml
[ruler]
char = "─"
fg = 8
```

The ruler is drawn below `prompt-add-newline` blank rows and above the first header row when `layout.show-ruler` is true. `ruler.char` must be exactly one Unicode scalar with display width 1; it is repeated to the terminal width. An empty, multi-character or zero/wide character is a compile-time error.

## Prompt character

`prompt_char` is an ordinary segment. The input row usually places it at the end of `layout.input.left`:

```toml
[layout.input]
left = [["context", "dir", "prompt_char"]]

[segments.prompt_char]
content = "❯"

[segments.prompt_char.states.OK]
content = "❯"

[segments.prompt_char.states.ERROR]
content = "✘"

[segments.prompt_char.states.OK_VICMD]
content = "❮"

[segments.prompt_char.behavior]
overwrite-state = true

[segments.prompt_char.states.OK_VIOWR]
content = "▶"
```

`prompt_char` uses the last command's exit status to select the base `OK` or `ERROR` state at prompt time. p10k's keymap dimension (`VIINS`, `VICMD`, `VIVIS`, `VIOWR`) is a header event: the shell reports keymap changes and the engine repaints the header with `OK_VIINS`/`OK_VIOWR`/`OK_VICMD`/`OK_VIVIS` or the matching `ERROR_*` state. `OK_VIVIS`/`ERROR_VIVIS` require the visual-region flag; `OK_VIOWR`/`ERROR_VIOWR` are selected only when `overwrite-state = true` and the shell reports overwrite. If the shell cannot report one of those flags, fall back to the base `VIINS` state for the current exit status: `OK_VIINS` or `ERROR_VIINS`. An input-row instance is not refreshed on keymap changes, so it shows only the base `OK`/`ERROR` state; the keymap combinations are header-only.

## Input row

`layout.input` uses the same segment instances and fallback model as the header. It has three constraints:

- It is rendered once at prompt time and is not refreshed while the user types; per-shell live refresh is not part of this target and may be added later.
- zsh has `zle-line-pre-redraw`, fish has explicit widgets or `commandline -f repaint`, and bash/pwsh have no general per-keystroke prompt hook. A future version may add zsh-only or per-shell refresh, but the initial implementation does not promise it.
- The right side is rendered only for zsh and fish. bash and pwsh have no native right prompt; the engine logs once and ignores `layout.input.right` for them.

In this document, "the shell has a right prompt" means zsh or fish. `layout.input.right` is non-empty when its rendered string is non-empty; an absent row or a row whose segments all render empty counts as empty.

The rendered left and right sides are encoded in the target shell's prompt syntax. zsh uses its prompt escapes, bash uses `PS1`, fish uses `fish_prompt`/`fish_right_prompt`, and pwsh uses its `prompt` function. The encoder escapes shell metacharacters such as `%` for zsh; templates produce text, not pre-escaped prompt strings.

The input row cannot be painted after the shell prints it. It must reach the shell before the prompt is displayed. The handshake is:

```text
shell announces prompt state
→ engine renders header and input row
→ engine returns the ack with the prompt shape and generation
→ shell installs the prompt strings for the matching generation
→ shell prints the reserved rows, the generation-tagged prompt-ready signal and the input row
→ engine paints the header when the matching signal reaches it
```

The header row count is the number of lines the shell reserves above the input row. It includes `prompt-add-newline` blank rows and the ruler row. When `layout.input` is absent, the handshake still reserves the header rows; the ack carries empty input strings and `frame.last` is ignored.

The ack also carries whether `layout.input` exists. When it is absent, the shell keeps its existing prompt.

The wire format and the ack fields are defined in [the prompt protocol](protocol.md).

Synchronous segments render at prompt time. Asynchronous segments compute on a per-behavior worker and render from an engine-owned cache; the header repaints in place when a result arrives or a TTL timer fires while the prompt is idle, and the input row keeps the prompt-time snapshot. A failed asynchronous segment is hidden. See [Asynchronous segments](segments.md#asynchronous-segments).

## Context

`context` is an ordinary segment. It declares three variables:

```text
user, host, host_short
```

Example:

```toml
[segments.context]
content = "{user}@{host_short}"

[segments.context.states.SUDO]
fg = 178

[segments.context.states.REMOTE]
content = "{user}@{host}"

[segments.context.states.ROOT]
bold = true
```

p10k's `CONTEXT_TEMPLATE` becomes `content`; state-specific templates become `states.<STATE>.content`; state colors become `states.<STATE>.fg`; `CONTEXT_*_VISUAL_IDENTIFIER_EXPANSION` becomes the icon override.

With a non-empty `default-user`, a matching effective user and a non-remote session, the segment renders only `{user}` instead of its configured content template or state template, matching p10k's `DEFAULT_USER` shortening. `always-show-context = true` disables that shortening. A content template that renders empty still hides the segment, so a hidden `DEFAULT` or `SUDO` state stays hidden even with `default-user` set. The other declared variables remain available in `content` templates.

The segment does not execute zsh. `{user}`, `{host}` and `{host_short}` are declared variables supplied by the Rust implementation. The engine reads `user` from the effective user name in the system passwd database through `getpwuid_r`, falling back to the numeric user id when the lookup fails; `host`/`host_short` come from the system hostname, and `ROOT` uses the effective user id. The remote-session flag is session-level: at engine start it comes from `SSH_CONNECTION`, `SSH_CLIENT` or `SSH_TTY` in `env_static`, with p10k's fallback of `who -m` and then `who` filtered by the current TTY; the trailing host is recognized with or without parentheses. Exporting or unsetting those variables inside the shell does not change it. `SUDO` uses `SUDO_COMMAND` from the prompt-time environment snapshot. `ROOT` is selected alone when the user is root, so root styling never inherits `REMOTE_*` or `SUDO` state values. Otherwise the segment selects `REMOTE_SUDO`, `REMOTE`, `SUDO` or `DEFAULT`.

Apart from `{env:VAR}`, only the variables declared above can appear in `content`.

## Directory classes

```toml
[[dir-classes]]
pattern = "~/work/**"
state = "WORK"
icon = "folder"
```

`pattern` and `state` are required; `icon` is optional. An omitted `icon` keeps the segment's default icon. `dir` matches the current directory against each class in order. The first match picks the base state and icon.

`pattern` matches the whole path. Matching uses the maintained `glob` crate; this grammar is translated to its syntax (for example `^` negation becomes `!`, escaped glob metacharacters become one-character classes, and trailing `**` is also tried without the final component). `~` is expanded only at the start. `*`, `?` and `[...]` match within one path component; `**` matches zero or more components. Matching is case-sensitive; dotfiles are matched normally.

Inside `[...]`, ranges (`a-z`) and negation (`!` or `^` as the first character) are supported. A backslash escapes the next character. `**` matches zero or more complete components, so `a/**/b` matches `a/b` and `a/**` matches `a`; adjacent `**` components are equivalent to one. `~user` is not expanded. `{`, `}`, `|`, `(` and `)` are literals. A `/` or an escaped `\/` inside a class or component cannot match a path separator, so a class that only contains `/` matches no component. Relative patterns are matched component-wise against the absolute path, so `a/b` and `**/b` match `/a/b`. An invalid pattern is a compile-time error.

The class state and the names it can derive are added to the `dir` state set at compile time. `show-writable` controls how the state is selected:

| `show-writable` | Non-writable | Non-existent |
| --- | --- | --- |
| `false` or absent | base state | base state |
| `true` | `NOT_WRITABLE` (no class suffix) | `NOT_WRITABLE` |
| `"v2"` | `<CLASS>_NOT_WRITABLE` | `<CLASS>_NOT_WRITABLE` |
| `"v3"` | `<CLASS>_NOT_WRITABLE` | `<CLASS>_NON_EXISTENT` |

When no class matches, the classless `NOT_WRITABLE` and `NON_EXISTENT` names are emitted. With a matched class, `"v2"` and `"v3"` emit that class's `<CLASS>_...` form. A class entry provides the base state. The compiler registers classless `NOT_WRITABLE` and `NON_EXISTENT`, and, for each class, `<CLASS>_NOT_WRITABLE` and `<CLASS>_NON_EXISTENT` for validation. The bare suffixes `_NOT_WRITABLE` and `_NON_EXISTENT` are not state names.

`truncate_to_unique` uses the terminal column count as its width budget. It does not reserve columns for the command line the user is typing; p10k's command-line-aware budgets are not implemented yet.

## VCS remote icons

```toml
[[vcs-remote-icons]]
pattern = "github"
icon = "git"
```

`pattern` is required and must be non-empty. `vcs` lowercases both the remote URL and the pattern, removes embedded credentials, and matches the pattern as a substring of the remaining URL. The first matching array entry wins. An omitted `icon` keeps the segment's default icon; `icon = ""` disables it. An unmatched remote uses the built-in git icon. A custom `[icons.git]` overrides that built-in glyph.

When `vcs-remote-icons` is absent, the built-in p10k domain map is used (`github.com` → `git-github`, `gitlab.com` → `git-gitlab`, `bitbucket.org` → `git-bitbucket`, `codeberg.org` → `git-codeberg`, `gitea.com`/`gitea.io` → `git-gitea`, `sr.ht` → `git-sourcehut`, `dev.azure.com`/`visualstudio.com` → `git-azure`, `archlinux.org`, `debian.org`, `freebsd.org`, `freedesktop.org`, `gnome.org`, `gnu.org`, `kde.org`, `kernel.org`). A present array, including an empty one, replaces that table.

The `vcs` behavior owns the icons and counters inside its content:

```toml
[segments.vcs.behavior]
branch-icon = "git-branch"
untracked-icon = "git-untracked"
commit-icon = "git-commit"
max-num-staged = 2
max-num-unstaged = 2
max-num-untracked = 2
loading-text = "loading"
```

These icon values are icon names in `[icons]` or `""` to hide the glyph, not the segment's visual identifier; they are validated like any other icon name. The `vcs` behavior schema defines the full p10k-compatible field set in the table above. The segment's visual icon is chosen by `vcs-remote-icons` (or the built-in map) unless the segment instance or a state overrides it.

## Validation and schema

Validation runs in this order, and the first failure stops:

1. TOML syntax.
2. Top-level closed set and value types.
3. `defaults` shape: only `fg`, `bg` and `bold`.
4. `layout` presence, row shape and item shape.
5. Segment definition, instance, state, role and part shape, including required part `text`.
6. `dir-classes` and `vcs-remote-icons` entry shape, required keys and unknown keys.
7. Colors, frame/separator pieces and icon specifications.
8. Collect `dir-classes` base states.
9. Resolve segment names in `[segments]` and layout instances.
10. Validate state and role names against the registry.
11. Validate `behavior` against the segment schema.
12. Resolve icon names and custom `[icons]` entries.
13. Parse and validate templates, including variable names.
14. Cross-checks.

Validation failure is fatal before the shell starts and prints the failing path. The engine does not continue with a partial theme.

Errors are reported in these categories: TOML syntax, table/field shape, unknown name, out-of-range value, behavior-schema violation, template error and semantic cross-check. The first error stops validation; later independent errors are not collected into one report.

Step 14 checks these rules:

- a `vcs-remote-icons.pattern` must be non-empty;
- two `dir-classes` entries must not produce the same base state;
- a segment used in `layout.input` must declare `input-row = "yes"` or `"snapshot"`; a synchronous `"snapshot"` segment is computed once per prompt, reused by repeated instances and is not refreshed while typing; an asynchronous snapshot uses the last completed header result;
- a segment definition with no configured fields is valid; it uses the segment defaults.

- `version` must be `1`.
- `layout` is required and must contain `left` and `right`.
- Optional tables may be omitted; a missing table uses built-in defaults.
- Unknown keys, tables, segment names, states, roles, variables, behavior keys and icon names are errors.
- Colors outside the accepted forms are errors. `"none"` is accepted only for `bg`.
- `layout.input` has at most one row on each side; an empty row is allowed.
- `prompt-add-newline` is a non-negative integer; `transient-prompt` is `"off"`, `"always"` or `"same-dir"` (the error message is localized); `right-indent` is an integer from 0 to 65535.
- A layout item must contain exactly one of `segment` or `text`; the string form is a segment shorthand.
- `joined` is valid only on a layout instance.
- `roles.<NAME>` contains only `fg`, `bg` and `bold`; `states.<NAME>` must not contain nested `states`.
- `icon-before-content` is `"auto"`, `true` or `false`.
- `show-writable` is `false`, `true`, `"v2"` or `"v3"`.
- Each `dir-classes` entry has `pattern` and `state`; each `vcs-remote-icons` entry has `pattern`.
- A custom `[icons.<name>]` adds that name to the set of known icon names.
- An explicit `-c` file that is missing, unreadable or invalid is an error and prevents the shell from starting. A default file that exists but cannot be read or parsed, including semantic validation errors, has the same effect. A missing default file disables only the header; the shell still starts.

Segment implementations expose their states, roles, variables and behavior schema to the registry. The schema generator builds `segments.<name>.behavior` from those declarations. `behavior` stays a JSON value during raw parsing and is handed to the segment's typed parser at compile time.

The generated schema is committed at `docs/reference/config.schema.json`. `just schema` writes it; `just schema-check` verifies that the committed file is current. The schema reflects the segments compiled into the engine, so adding a segment module also changes the generated file.

State, role and variable descriptions are added when the documentation and schema generators consume them.

## p10k compatibility

| p10k | New model |
| --- | --- |
| `LEFT_PROMPT_ELEMENTS` / `RIGHT_PROMPT_ELEMENTS` | `layout.left` / `layout.right` |
| `_joined` suffix | `joined = true` |
| `DISABLE_RPROMPT` | `layout.right = []`, no non-empty `layout.input.right`, and clear `frame.*.suffix` |
| `FOREGROUND` / `BACKGROUND` | `fg` / `bg` |
| `BACKGROUND` empty | `bg = "none"` |
| `CONTENT_EXPANSION` | `content` template, not zsh |
| `VISUAL_IDENTIFIER_EXPANSION` | `icon` name or inline mode table; no arbitrary text |
| `ICON_BEFORE_CONTENT` | `icon-before-content`; `"auto"` reproduces the side-dependent default |
| `PREFIX` / `SUFFIX` | `parts.left` / `parts.right`, literal text and templates only |
| `LEFT_MIDDLE_WHITESPACE` | `parts.middle`, only with icon and content |
| `ICON_PADDING` | no direct equivalent; `separators.icon-padding` only controls automatic icon/content spacing |
| `CONTEXT_TEMPLATE` | `segments.context.content` |
| `CONTEXT_<STATE>_TEMPLATE` | `segments.context.states.<STATE>.content` |
| `CONTEXT_<STATE>_FOREGROUND` | `segments.context.states.<STATE>.fg` |
| `DEFAULT_USER` | `segments.context.behavior.default-user`; empty disables; a matching local non-SSH user renders only `{user}` |
| `ALWAYS_SHOW_CONTEXT` | `segments.context.behavior.always-show-context`; default `false` |
| `ALWAYS_SHOW_USER` | not implemented; applies to the planned `user` segment |
| `TIME_FORMAT` | `segments.time.behavior.format`; strip p10k's `%D{...}` wrapper; the default is `%H:%M:%S` instead of `%D{%H:%M:%S}`; `TIME_UPDATE_ON_COMMAND` is not implemented |
| `EXPERIMENTAL_TIME_REALTIME` | `segments.time.behavior.realtime`; p11k defaults to `true` and updates only the header; p11k's interval is fixed at one second and does not map `EXPERIMENTAL_TIME_REALTIME_INTERVAL_SEC`; p10k's default is off and its interval comes from that variable |
| `DIR_ANCHOR_*` / `DIR_SHORTENED_*` | `segments.dir.roles.ANCHOR` / `SHORTENED` |
| `DIR_WORK_ANCHOR_*` | `segments.dir.states.WORK.roles.ANCHOR` |
| `<SEGMENT>_<STATE>_*` | `segments.<SEGMENT>.states.<STATE>` |
| `MODE=nerdfont-complete` / `MODE=nerdfont-fontconfig` | `icon-mode = "nerdfont"` (complete icon table); `nerdfont-v3` is not mapped |
| `SHOW_RULER` / `RULER_CHAR` / `RULER_FOREGROUND` | `layout.show-ruler` / `[ruler]` |
| `PROMPT_ADD_NEWLINE` / `_COUNT` | `layout.prompt-add-newline`; migrate `enabled ? count : 0` |
| `MULTILINE_*_PROMPT_PREFIX/SUFFIX` | `frame.first/newline/last`; embedded `%F...%f` colors must be split into frame `fg` |
| `LEFT/RIGHT_SEGMENT_SEPARATOR` | `separators.left/right.segment` |
| `LEFT/RIGHT_SUBSEGMENT_SEPARATOR` | `separators.left/right.sub`; embedded colors must be split into `sub-fg` |
| `{LEFT,RIGHT}_PROMPT_FIRST_SEGMENT_START_SYMBOL` / `{LEFT,RIGHT}_PROMPT_LAST_SEGMENT_END_SYMBOL` | `separators.left/right.start/end`; the built-in `left.end` and `right.start` fall back to the side's `segment` |
| `LEFT/RIGHT_{LEFT,RIGHT}_WHITESPACE` | `separators.left/right.{left,right}-space` |
| `WHITESPACE_BETWEEN_{LEFT,RIGHT}_SEGMENTS` | the default for both `separators.left/right.left-space` and `right-space` |
| `VCS_GIT_REMOTE_ICONS` | `vcs-remote-icons`; substring patterns, not zsh extended glob; absent uses the built-in p10k map |
| `SHORTEN_STRATEGY` | `segments.dir.behavior.shorten-strategy` |
| `SHORTEN_DIR_LENGTH` | `segments.dir.behavior.shorten-dir-length` |
| `SHORTEN_DELIMITER` | `segments.dir.behavior.shorten-delimiter` |
| `DIR_SHOW_WRITABLE` | `segments.dir.behavior.show-writable` |
| `SHORTEN_FOLDER_MARKER` | `segments.dir.behavior.shorten-folder-marker`; simple glob, not zsh extended glob |
| `VCS_DISABLED_WORKDIR_PATTERN` | `segments.vcs.behavior.disabled-workdir-pattern`; simple glob, not zsh extended glob |
| `VCS_BACKENDS` | not supported; only git is implemented and a `backends` field is rejected |
| `DIR_CLASSES` | `dir-classes`; the key's presence, including an empty array, replaces the built-in HOME/HOME_SUBFOLDER/ETC/DEFAULT table |
| `POWERLEVEL9K_BACKGROUND` | `defaults.bg`; frame backgrounds remain explicit |
| `VCS_BRANCH_ICON` / `VCS_UNTRACKED_ICON` / `VCS_COMMIT_ICON` and the other VCS component icons | `segments.vcs.behavior.*-icon`, values reference `[icons]` or `""` |
| `PROMPT_CHAR_*_CONTENT_EXPANSION` | `segments.prompt_char.states.{OK,ERROR,OK_VIINS,OK_VIOWR,OK_VICMD,OK_VIVIS,ERROR_VIINS,ERROR_VIOWR,ERROR_VICMD,ERROR_VIVIS}.content` covers prompt-time and keymap states |
| `PROMPT_CHAR_OVERWRITE_STATE` | `segments.prompt_char.behavior.overwrite-state`; default `false` |
| `TRANSIENT_PROMPT` | `layout.transient-prompt` (`off`, `always`, `same-dir`); the folded line is currently a fixed left-only placeholder, with prompt-char OK/ERROR content to follow |

### Status of gaps

The items below are not equivalent to "impossible". They are separated by what would have to change.

Shell limitations:

- live input-line refresh is not part of this target. zsh could do it through `zle-line-pre-redraw`, fish only through explicit widgets or `commandline -f repaint`, and bash/pwsh have no general per-keystroke prompt hook; a future version may support it per shell;
- right prompt: zsh and fish expose one; bash and pwsh do not.

Deliberate configuration boundaries:

- arbitrary zsh in `CONTENT_EXPANSION`, `VISUAL_IDENTIFIER_EXPANSION`, `PREFIX` and `SUFFIX`;
- embedded prompt escapes in separator or frame strings; use `fg`/`bg` fields instead;
- p10k `custom_*` segments and the shell segment API.

These could be added by embedding a shell evaluator or a plugin ABI, but they would make the config executable and bypass compile-time validation.

Requires a config-model extension:

- `nerdfont-v3`, `flat`, `awesome-*` and the remaining icon tables; `icon-mode` has only three values;
- `PROMPT_ON_NEWLINE`, `RPROMPT_ON_NEWLINE`, `EMPTY_LINE_*` and multiline gap characters; they need new layout fields;
- per-segment first/last column symbols; only column-level separators exist;
- `RIGHT_MIDDLE_WHITESPACE` as a value separate from `parts.middle`;
- p10k `ICON_PADDING` glyph-table transformations;
- zsh extended glob syntax in `DIR_CLASSES`, `VCS_GIT_REMOTE_ICONS`, `SHORTEN_FOLDER_MARKER` and `VCS_DISABLED_WORKDIR_PATTERN`;
- hyperlinks and delimiters for tab completion;
- italic, underline and other text effects beyond `fg`, `bg` and `bold`.

Requires engine/protocol work:

- `*_SHOW_ON_COMMAND`; it depends on live input-line refresh, which is not part of this target. Keymap-driven `prompt_char` updates are a header event and belong to the header refresh work, not the input-row refresh;
- transient prompt right column and arbitrary transient prompt templates; the current transient prompt is a fixed left-only placeholder, with p10k-compatible prompt-char states to follow;
- instant prompt, `p10k display` and asynchronous header repaint;
- `svn` and `hg` VCS backends; only git is implemented and `backends` is rejected;
- right-column overlap handling beyond hiding a row's whole right side.

Behavior fields still to be defined by segment modules:

- `DIR_MAX_LENGTH`, `DIR_MIN_COMMAND_COLUMNS(_PCT)` and `DIR_TRUNCATE_BEFORE_MARKER`;
- p10k zsh-only VCS hooks (`VCS_GIT_HOOKS`, custom `VCS_DISABLE_GITSTATUS_FORMATTING` scripts) and the p10k sync-latency setting; p11k uses the declarative default formatter, `content`/`states`/`roles`, and always-async loading with last-known results;
- `*_SHOW_ON_UPGLOB`; it is a prompt-time filesystem visibility check and does not need live input refresh.

## Implementation status

This document is the target model. The current parser and renderer still implement the earlier partial layout. Migration follows this document in this order:

The current `dir` renderer paints the unshortened current path only. All `[segments.dir.behavior]` keys, including `shorten-strategy` and `shorten-dir-length`, are schema-only; no shortening strategy, including `truncate_to_unique`, is painted yet. The other schema-only keys are `shorten-delimiter`, `shorten-folder-marker`, `home-abbreviation`, `path-absolute`, `omit-first-character`, `path-separator-foreground`, `path-highlight-foreground`, `path-highlight-bold` and `show-writable`.

1. Compiled layout, segment instances and fallback.
2. Header assembly, styles and roles.
3. Input row encoding and the prompt handshake.
4. Segment catalogue and p10k compatibility.
5. Schema and documentation generators.
