//! Pixel lettering and small charts, drawn with half blocks: two pixels to a cell.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Ten pixels tall, heavy, with rounded shoulders.
fn glyph(c: char) -> Option<[&'static str; 10]> {
    Some(match c {
        '0' => [" ##### ", "#######", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "#######", " ##### "],
        '1' => ["  ##", " ###", "####", "  ##", "  ##", "  ##", "  ##", "  ##", "  ##", "  ##"],
        '2' => [" ##### ", "#######", "##   ##", "     ##", "    ###", "  #### ", " ###   ", "###    ", "#######", "#######"],
        '3' => [" ##### ", "#######", "##   ##", "     ##", "  #### ", "  #### ", "     ##", "##   ##", "#######", " ##### "],
        '4' => ["    ###", "   ####", "  ## ##", " ##  ##", "##   ##", "#######", "#######", "     ##", "     ##", "     ##"],
        '5' => ["#######", "#######", "##     ", "###### ", "#######", "     ##", "     ##", "##   ##", "#######", " ##### "],
        '6' => [" ##### ", "#######", "##   ##", "##     ", "###### ", "#######", "##   ##", "##   ##", "#######", " ##### "],
        '7' => ["#######", "#######", "     ##", "    ###", "    ## ", "   ### ", "   ##  ", "  ###  ", "  ##   ", "  ##   "],
        '8' => [" ##### ", "#######", "##   ##", "##   ##", " ##### ", " ##### ", "##   ##", "##   ##", "#######", " ##### "],
        '9' => [" ##### ", "#######", "##   ##", "##   ##", "#######", " ######", "     ##", "##   ##", "#######", " ##### "],
        '$' => ["  ###  ", " ##### ", "#######", "## #   ", "###### ", " ######", "   # ##", "#######", " ##### ", "  ###  "],
        '%' => ["##   ##", "##   ##", "    ## ", "    ## ", "   ##  ", "   ##  ", "  ##   ", "  ##   ", "##   ##", "##   ##"],
        '/' => ["     ##", "     ##", "    ## ", "    ## ", "   ##  ", "   ##  ", "  ##   ", "  ##   ", " ##    ", " ##    "],
        '.' => ["  ", "  ", "  ", "  ", "  ", "  ", "  ", "  ", "##", "##"],
        ',' => ["  ", "  ", "  ", "  ", "  ", "  ", "  ", "##", "##", "# "],
        '-' => ["     ", "     ", "     ", "     ", "#####", "#####", "     ", "     ", "     ", "     "],
        '(' => ["  ##", " ###", "### ", "##  ", "##  ", "##  ", "##  ", "### ", " ###", "  ##"],
        ')' => ["##  ", "### ", " ###", "  ##", "  ##", "  ##", "  ##", " ###", "### ", "##  "],
        'T' => ["########", "########", "   ##   ", "   ##   ", "   ##   ", "   ##   ", "   ##   ", "   ##   ", "   ##   ", "   ##   "],
        'I' => ["##", "##", "##", "##", "##", "##", "##", "##", "##", "##"],
        'E' => ["#######", "#######", "##     ", "##     ", "###### ", "###### ", "##     ", "##     ", "#######", "#######"],
        'A' => [" ##### ", "#######", "##   ##", "##   ##", "#######", "#######", "##   ##", "##   ##", "##   ##", "##   ##"],
        'B' => ["###### ", "#######", "##   ##", "##   ##", "###### ", "###### ", "##   ##", "##   ##", "#######", "###### "],
        'C' => [" ##### ", "#######", "##   ##", "##     ", "##     ", "##     ", "##     ", "##   ##", "#######", " ##### "],
        'D' => ["###### ", "#######", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "#######", "###### "],
        '+' => ["      ", "      ", "  ##  ", "  ##  ", "######", "######", "  ##  ", "  ##  ", "      ", "      "],
        'O' => return glyph('0'),
        'U' => ["##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##", "#######", " ##### "],
        'n' => ["       ", "       ", "       ", "###### ", "#######", "##   ##", "##   ##", "##   ##", "##   ##", "##   ##"],
        'a' => ["       ", "       ", "       ", " ##### ", "     ##", " ######", "#######", "##   ##", "#######", " ######"],
        _ => return None,
    })
}

pub const HEIGHT: u16 = 5;

/// Width in cells, or `None` if a character has no drawing.
pub fn width(text: &str) -> Option<u16> {
    let w: usize = text.chars().map(|c| glyph(c).map(|g| g[0].len() + 1)).sum::<Option<usize>>()?;
    Some(w.saturating_sub(1) as u16)
}

/// Draws a grid of pixels, two to a cell, clipped to `area`.
fn pixels(buf: &mut Buffer, area: Rect, height: usize, width: usize, on: impl Fn(usize, usize) -> bool, style: impl Fn(usize) -> Style) {
    let area = area.intersection(buf.area);
    for y in 0..height.div_ceil(2).min(area.height as usize) {
        for x in 0..width.min(area.width as usize) {
            let (up, down) = (on(x, 2 * y), 2 * y + 1 < height && on(x, 2 * y + 1));
            let s = match (up, down) {
                (true, true) => "█",
                (true, false) => "▀",
                (false, true) => "▄",
                _ => continue,
            };
            buf[(area.x + x as u16, area.y + y as u16)].set_symbol(s).set_style(style(x));
        }
    }
}

/// Draws `text` in block digits. Characters without a drawing are skipped.
pub fn draw(buf: &mut Buffer, area: Rect, text: &str, style: Style) {
    let mut x = area.x;
    for g in text.chars().filter_map(glyph) {
        let w = g[0].len();
        if x + w as u16 > area.right() {
            return;
        }
        pixels(buf, Rect { x, y: area.y, width: w as u16, height: area.height.min(HEIGHT) }, 10, w, |i, j| g[j].as_bytes()[i] == b'#', |_| style);
        x += w as u16 + 1;
    }
}

/// A bar for each value, rising or falling from a shared zero line. Missing values
/// leave a gap.
pub fn bars(buf: &mut Buffer, area: Rect, values: &[f64], bar: u16, gap: u16, style: impl Fn(usize) -> Style) {
    let h = area.height as usize * 2;
    let top = values.iter().copied().filter(|v| v.is_finite()).fold(0.0, f64::max);
    let low = values.iter().copied().filter(|v| v.is_finite()).fold(0.0, f64::min);
    if h == 0 || top - low <= 0.0 {
        return;
    }
    let scale = h as f64 / (top - low);
    let zero = (top * scale).round() as usize;
    let pitch = (bar + gap) as usize;
    let on = |x: usize, y: usize| {
        let (i, inside) = (x / pitch, x % pitch < bar as usize);
        let v = values.get(i).copied().unwrap_or(f64::NAN);
        if !inside || !v.is_finite() || v == 0.0 {
            return false;
        }
        // Every figure other than zero shows at least one pixel.
        let len = ((v.abs() * scale).round() as usize).max(1);
        if v > 0.0 { y < zero.max(1) && y + len >= zero.max(1) } else { y >= zero.min(h - 1) && y < zero.min(h - 1) + len }
    };
    pixels(buf, area, h, values.len() * pitch, on, |x| style(x / pitch));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_are_rectangular() {
        for c in "0123456789$%/.,-+()TIEOUnaABCD".chars() {
            let g = glyph(c).unwrap();
            assert!(g.iter().all(|r| r.len() == g[0].len()), "{c}");
        }
    }

    #[test]
    fn bars_share_a_zero_line() {
        let area = Rect::new(0, 0, 8, 3);
        let mut b = Buffer::empty(area);
        bars(&mut b, area, &[4.0, -2.0, f64::NAN, 2.0], 1, 1, |_| Style::new());
        let row = |y: u16| (0..8).map(|x| b[(x, y)].symbol().to_string()).collect::<String>();
        assert_eq!([row(0), row(1), row(2)], ["█       ", "█     █ ", "  █     "]);
    }

    #[test]
    fn drawing_outside_the_screen_is_harmless() {
        let area = Rect::new(0, 0, 3, 2);
        let mut b = Buffer::empty(area);
        draw(&mut b, Rect::new(2, 1, 50, 9), "$1,234.50", Style::new());
        bars(&mut b, Rect::new(1, 1, 90, 9), &[1.0; 20], 3, 1, |_| Style::new());
    }
}
