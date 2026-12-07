//! Powerlevel10k icon tables.
//!
//! The table data lives in `data/p10k.tsv`; `build.rs` turns it into the static table below.
//! See `THIRD_PARTY.md` for the source revision and MIT license.
//!
//! The three columns are:
//! - `nf`: p10k `nerdfont-complete`
//! - `compat`: p10k's default powerline table plus the `compatible` branch override
//! - `ascii`: p10k `ascii`
//!
//! p10k applies `$s`/`$q` padding in its own table. This module stores the glyph only; p11k
//! handles icon padding in the renderer.

/// Glyphs for one icon in each icon mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyphs {
    pub nf: &'static str,
    pub compat: &'static str,
    pub ascii: &'static str,
}

/// One p10k icon entry. The key keeps p10k's spelling so a later segment can add an alias
/// without changing the vendored table.
#[derive(Debug, Clone, Copy)]
pub struct P10kIcon {
    pub key: &'static str,
    pub glyphs: Glyphs,
}

include!(concat!(env!("OUT_DIR"), "/p10k_icons.rs"));
