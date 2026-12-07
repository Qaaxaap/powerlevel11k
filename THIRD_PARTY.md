# Third-party notices

## Powerlevel10k icon tables

`crates/p11k-engine/src/icons/data/p10k.tsv` contains glyph values derived from
`internal/icons.zsh` in [romkatv/powerlevel10k](https://github.com/romkatv/powerlevel10k),
revision `d05a1b00f9a61f9578bf9dc19b8451942dde8734`. `crates/p11k-engine/build.rs` turns
the data into the static table.

The table uses the `nerdfont-complete`, default powerline (plus the `compatible` branch
override), and `ascii` modes. Powerlevel10k's `$s`/`$q` padding is removed. Two entries,
`USER_ICON` and `STAR_ICON`, are p11k additions because powerlevel10k has no icons with those
names. They use `USER_ICON` = U+F007 / U+1F464 / `u` and `STAR_ICON` = U+F005 / U+2605 / `*`
for the nf / compat / ascii modes.

Powerlevel10k is distributed under the MIT License:

```text
Copyright (c) 2009-2014 Robby Russell and contributors
(see https://github.com/robbyrussell/oh-my-zsh/contributors)
Copyright (c) 2014-2017 Ben Hilburn <bhilburn@gmail.com>
Copyright (c) 2019 Roman Perepelitsa <roman.perepelitsa@gmail.com> and contributors
(see https://github.com/romkatv/powerlevel10k/contributors)

MIT LICENSE

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```
