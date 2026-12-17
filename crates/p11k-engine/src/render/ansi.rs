//! ANSI SGR encoding for styled header spans.

use std::fmt::Write as _;
use std::io::Write;

use crate::config::raw::{BgColor, NoneColor};
use crate::config::{Color, NamedColor};
use crate::escape::{CSI, RESET_SGR};

use super::item::StyledSpan;
use super::presentation::ResolvedStyle;

pub(crate) fn style_sequence(style: &ResolvedStyle) -> String {
    let mut out = String::new();
    match &style.fg {
        Color::Default => {}
        Color::Ansi(n) => write!(out, "{CSI}38;5;{n}m").unwrap(),
        Color::Rgb(r, g, b) => write!(out, "{CSI}38;2;{r};{g};{b}m").unwrap(),
        Color::Named(color) => write!(out, "{CSI}38;5;{}m", named_index(*color)).unwrap(),
    }
    match &style.bg {
        BgColor::None(NoneColor::None) => {}
        BgColor::Color(Color::Default) => {}
        BgColor::Color(Color::Ansi(n)) => write!(out, "{CSI}48;5;{n}m").unwrap(),
        BgColor::Color(Color::Rgb(r, g, b)) => write!(out, "{CSI}48;2;{r};{g};{b}m").unwrap(),
        BgColor::Color(Color::Named(color)) => {
            write!(out, "{CSI}48;5;{}m", named_index(*color)).unwrap();
        }
    }
    if style.bold {
        write!(out, "{CSI}1m").unwrap();
    }
    out
}

fn named_index(color: NamedColor) -> u8 {
    match color {
        NamedColor::Black => 0,
        NamedColor::Red => 1,
        NamedColor::Green => 2,
        NamedColor::Yellow => 3,
        NamedColor::Blue => 4,
        NamedColor::Magenta => 5,
        NamedColor::Cyan => 6,
        NamedColor::White => 7,
        NamedColor::BrightBlack => 8,
        NamedColor::BrightRed => 9,
        NamedColor::BrightGreen => 10,
        NamedColor::BrightYellow => 11,
        NamedColor::BrightBlue => 12,
        NamedColor::BrightMagenta => 13,
        NamedColor::BrightCyan => 14,
        NamedColor::BrightWhite => 15,
    }
}

pub(crate) fn paint_spans(spans: &[StyledSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let style = style_sequence(&span.style);
        if style.is_empty() {
            out.push_str(&span.text);
        } else {
            out.push_str(&style);
            out.push_str(&span.text);
            out.push_str(RESET_SGR);
        }
    }
    out
}

pub(crate) fn write_spans(out: &mut impl Write, spans: &[StyledSpan]) -> std::io::Result<()> {
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let style = style_sequence(&span.style);
        if !style.is_empty() {
            out.write_all(style.as_bytes())?;
        }
        out.write_all(span.text.as_bytes())?;
        if !style.is_empty() {
            out.write_all(RESET_SGR.as_bytes())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::BgColor;

    fn style(fg: Color, bg: BgColor, bold: bool) -> ResolvedStyle {
        ResolvedStyle { fg, bg, bold }
    }

    #[test]
    fn emits_named_ansi_rgb_and_bold() {
        assert_eq!(
            style_sequence(&style(
                Color::Named(NamedColor::Red),
                BgColor::Color(Color::Ansi(238)),
                true
            )),
            format!("{CSI}38;5;1m{CSI}48;5;238m{CSI}1m")
        );
        assert_eq!(
            style_sequence(&style(
                Color::Rgb(1, 2, 3),
                BgColor::None(NoneColor::None),
                false
            )),
            format!("{CSI}38;2;1;2;3m")
        );
        assert_eq!(
            style_sequence(&style(
                Color::Default,
                BgColor::Color(Color::Default),
                false
            )),
            ""
        );
    }
}
