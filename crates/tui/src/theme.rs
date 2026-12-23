//! Ink, bone and one lamp. Colour is never the only signal.

use ratatui::style::{Color, Modifier, Style};

pub type Rgb = (u8, u8, u8);

const INK: Rgb = (0x11, 0x10, 0x10);
const RAISED: Rgb = (0x2A, 0x25, 0x21);
const BONE: Rgb = (0xF7, 0xF5, 0xE9);
const QUIET: Rgb = (0xA6, 0xA0, 0x92);
const RULE: Rgb = (0x4A, 0x44, 0x3D);
const AMBER: Rgb = (0xDC, 0x63, 0x10);
const TEAL: Rgb = (0x6F, 0xB0, 0xBB);
const LICHEN: Rgb = (0x8F, 0xAE, 0x76);
const RED: Rgb = (0xBB, 0x11, 0x24);

/// How many colours the terminal can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Depth {
    Full,
    Indexed,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub depth: Depth,
}

impl Theme {
    /// Judges the terminal from its environment. `NO_COLOR` is respected.
    pub fn detect() -> Theme {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let depth = if !var("NO_COLOR").is_empty() || var("TERM") == "dumb" {
            Depth::None
        } else if matches!(var("COLORTERM").as_str(), "truecolor" | "24bit") {
            Depth::Full
        } else {
            Depth::Indexed
        };
        Theme { depth }
    }

    fn color(&self, c: Rgb) -> Color {
        match self.depth {
            Depth::Full => Color::Rgb(c.0, c.1, c.2),
            Depth::Indexed => Color::Indexed(nearest(c)),
            Depth::None => Color::Reset,
        }
    }
    fn fg(&self, c: Rgb) -> Style {
        Style::new().fg(self.color(c)).bg(self.color(INK))
    }

    pub fn text(&self) -> Style {
        self.fg(BONE)
    }
    pub fn strong(&self) -> Style {
        self.fg(BONE).add_modifier(Modifier::BOLD)
    }
    pub fn quiet(&self) -> Style {
        self.fg(QUIET)
    }
    pub fn rule(&self) -> Style {
        self.fg(RULE)
    }
    pub fn accent(&self) -> Style {
        self.fg(AMBER)
    }
    /// An assumption that can be changed.
    pub fn input(&self) -> Style {
        self.fg(TEAL)
    }
    pub fn good(&self) -> Style {
        self.fg(LICHEN)
    }
    /// Only for “does not tie” and errors.
    pub fn bad(&self) -> Style {
        let s = Style::new().fg(self.color(BONE)).bg(self.color(RED));
        if self.depth == Depth::None { s.add_modifier(Modifier::BOLD) } else { s }
    }
    /// The row the cursor is on.
    pub fn raised(&self, s: Style) -> Style {
        s.bg(self.color(if self.depth == Depth::None { INK } else { RAISED }))
    }
    /// The figure the cursor is on.
    pub fn cursor(&self) -> Style {
        if self.depth == Depth::None {
            return Style::new().add_modifier(Modifier::REVERSED);
        }
        Style::new().fg(self.color(INK)).bg(self.color(AMBER)).add_modifier(Modifier::BOLD)
    }
    /// A figure that has just changed: amber at 1, back to its own colour at 0.
    pub fn glow(&self, s: Style, heat: f32) -> Style {
        if heat <= 0.0 {
            return s;
        }
        match (self.depth, s.fg) {
            (Depth::Full, Some(Color::Rgb(r, g, b))) => {
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * heat) as u8;
                s.fg(Color::Rgb(mix(r, 0xFF), mix(g, 0x9A), mix(b, 0x3C)))
            }
            (Depth::None, _) => s.add_modifier(Modifier::BOLD),
            _ => s.fg(self.color(AMBER)),
        }
    }
}

/// The closest colour in the 256-colour cube or its grey ramp.
fn nearest((r, g, b): Rgb) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| (0..6).min_by_key(|&i| (STEPS[i] - v as i32).abs()).unwrap();
    let dist = |x: [i32; 3]| (x[0] - r as i32).pow(2) + (x[1] - g as i32).pow(2) + (x[2] - b as i32).pow(2);
    let c = [level(r), level(g), level(b)];
    let grey = (((r as i32 + g as i32 + b as i32) / 3 - 8 + 5) / 10).clamp(0, 23);
    if dist([8 + 10 * grey; 3]) < dist(c.map(|i| STEPS[i])) {
        232 + grey as u8
    } else {
        (16 + 36 * c[0] + 6 * c[1] + c[2]) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_colours_stay_close() {
        assert_eq!(nearest((0, 0, 0)), 16);
        assert_eq!(nearest((255, 255, 255)), 231);
        assert_eq!(nearest(INK), 233);
        assert_eq!(nearest(AMBER), 166);
    }

    /// Text has to be readable: at least 4.5 to 1 against its background.
    #[test]
    fn text_has_enough_contrast() {
        let lum = |c: Rgb| {
            let f = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
        };
        let ratio = |a, b| {
            let (x, y) = (lum(a), lum(b));
            (f64::max(x, y) + 0.05) / (f64::min(x, y) + 0.05)
        };
        for c in [BONE, QUIET, AMBER, TEAL, LICHEN] {
            assert!(ratio(c, INK) >= 4.5, "{c:?} {}", ratio(c, INK));
        }
        for c in [BONE, QUIET, TEAL] {
            assert!(ratio(c, RAISED) >= 4.5, "{c:?} {}", ratio(c, RAISED));
        }
        assert!(ratio(BONE, RED) >= 4.5 && ratio(INK, AMBER) >= 4.5);
    }
}
