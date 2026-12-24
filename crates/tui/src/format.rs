//! Figures to text and back.

use tieout_engine::Unit;

fn commas(x: f64, places: usize) -> String {
    let s = format!("{:.*}", places, x.abs());
    let (whole, frac) = s.split_once('.').map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

fn signed(x: f64, body: String) -> String {
    // A value that rounds to zero has no sign.
    if x < 0.0 && body.chars().any(|c| ('1'..='9').contains(&c)) { format!("({body})") } else { body }
}

/// For a grid: money and shares in millions, without a unit.
pub fn grid(unit: Unit, x: f64) -> String {
    if !x.is_finite() {
        return "n/a".into();
    }
    match unit {
        Unit::Money | Unit::Shares => signed(x, commas(x / 1e6, 0)),
        _ => alone(unit, x),
    }
}

/// A figure without decimals, for where `alone` has no room.
pub fn whole(unit: Unit, x: f64) -> String {
    match unit {
        _ if !x.is_finite() => alone(unit, x),
        Unit::PerShare => signed(x, format!("${}", commas(x, 0))),
        Unit::Percent => signed(x, format!("{}%", commas(x * 100.0, 0))),
        Unit::Multiple => signed(x, format!("{}×", commas(x, 0))),
        _ => alone(unit, x),
    }
}

/// For a figure on its own, with its unit.
pub fn alone(unit: Unit, x: f64) -> String {
    if !x.is_finite() {
        return "n/a".into();
    }
    let scaled = |x: f64| {
        let a = x.abs();
        let (d, u) = match a {
            _ if a >= 1e12 => (1e12, "tn"),
            _ if a >= 1e9 => (1e9, "bn"),
            _ if a >= 1e6 => (1e6, "m"),
            _ => return commas(x, 0),
        };
        format!("{}{u}", commas(x / d, if a / d >= 100.0 { 1 } else { 2 }))
    };
    match unit {
        Unit::Money => signed(x, format!("${}", scaled(x))),
        Unit::Shares => signed(x, scaled(x)),
        Unit::PerShare => signed(x, format!("${}", commas(x, 2))),
        Unit::Percent => signed(x, format!("{}%", commas(x * 100.0, 1))),
        Unit::Multiple => signed(x, format!("{}×", commas(x, 1))),
        Unit::Days => signed(x, commas(x, 1)),
        Unit::Number => signed(x, commas(x, 2)),
        Unit::Switch => commas(x, 0),
        Unit::Date => tieout_models::from_serial(x).map_or("n/a".into(), |d| d.format("%-d %b %Y").to_string()),
    }
}

/// Wordings of a price, longest first, for a headline that takes the first that fits.
pub fn price_options(v: f64) -> Vec<String> {
    if !v.is_finite() {
        return vec!["n/a".into()];
    }
    let full = alone(Unit::PerShare, v);
    let bare = full.replace('$', "");
    let whole = signed(v, format!("${}", commas(v.round(), 0)));
    vec![full, bare, whole]
}

/// A change, always with a sign.
pub fn change(unit: Unit, x: f64) -> String {
    if !x.is_finite() {
        return "n/a".into();
    }
    let s = alone(unit, x.abs());
    let zero = !s.chars().any(|c| ('1'..='9').contains(&c));
    match (zero, x < 0.0) {
        (true, _) => s,
        (_, true) => format!("−{s}"),
        _ => format!("+{s}"),
    }
}

/// What a person typed. Percentages may omit the sign: `5.5` means 5.5%. Money and
/// share counts without a suffix are in millions, as on screen.
pub fn parse(unit: Unit, text: &str) -> Result<f64, String> {
    let bad = || format!("“{text}” is not a number");
    let mut t: String = text.trim().to_lowercase().replace([',', '$', ' ', '×'], "").replace('−', "-");
    if let Some(inner) = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        t = format!("-{inner}");
    }
    let mut scale = match unit {
        Unit::Percent => 0.01,
        Unit::Money | Unit::Shares => 1e6,
        _ => 1.0,
    };
    let suffixes: &[(&str, f64)] = match unit {
        Unit::Percent => &[("%", 0.01), ("pt", 0.01)],
        Unit::Money | Unit::Shares => &[("tn", 1e12), ("bn", 1e9), ("b", 1e9), ("mn", 1e6), ("m", 1e6), ("k", 1e3)],
        Unit::Multiple => &[("x", 1.0)],
        _ => &[],
    };
    for (s, k) in suffixes {
        if let Some(rest) = t.strip_suffix(s) {
            (t, scale) = (rest.to_string(), *k);
            break;
        }
    }
    // `parse` would accept “inf” and “nan”.
    if !t.chars().all(|c| c.is_ascii_digit() || "+-.".contains(c)) {
        return Err(bad());
    }
    let x: f64 = t.parse().map_err(|_| bad())?;
    if unit == Unit::Switch && x != 0.0 && x != 1.0 {
        return Err("Type 1 or 0".into());
    }
    // Dividing keeps 7% as exactly 0.07.
    Ok(if scale == 0.01 { x / 100.0 } else { x * scale })
}

/// The text to start editing from.
pub fn editable(unit: Unit, x: f64) -> String {
    if !x.is_finite() {
        return String::new();
    }
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    match unit {
        Unit::Percent => trim(format!("{:.4}", x * 100.0)),
        Unit::Money | Unit::Shares => trim(format!("{:.3}", x / 1e6)),
        _ => trim(format!("{x:.4}")),
    }
}

/// How far one press of an arrow moves an assumption.
pub fn step(unit: Unit, x: f64) -> f64 {
    match unit {
        Unit::Percent => 0.0025,
        Unit::Multiple => 0.5,
        Unit::Days | Unit::Date | Unit::Switch => 1.0,
        Unit::Number => 0.05,
        Unit::PerShare | Unit::Money | Unit::Shares => {
            // One percent, rounded to one significant figure so that steps stay tidy.
            let raw = (x.abs() * 0.01).max(if unit == Unit::PerShare { 0.01 } else { 1e6 });
            let p = 10f64.powf(raw.log10().floor());
            (raw / p).round() * p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_as_an_analyst_expects() {
        assert_eq!(grid(Unit::Money, 47_941_000_000.0), "47,941");
        assert_eq!(grid(Unit::Money, -2_112_000_000.0), "(2,112)");
        assert_eq!(grid(Unit::Money, -100.0), "0");
        assert_eq!(alone(Unit::Money, 402_615e6), "$402.6bn");
        assert_eq!(alone(Unit::Percent, -0.0123), "(1.2%)");
        assert_eq!(alone(Unit::PerShare, 1046.5), "$1,046.50");
        assert_eq!((whole(Unit::Percent, -0.2096), whole(Unit::PerShare, 1046.5)), ("(21%)".into(), "$1,046".into()));
        assert_eq!(change(Unit::Percent, 0.164), "+16.4%");
        assert_eq!(change(Unit::Percent, -0.00001), "0.0%");
        assert_eq!(grid(Unit::Money, f64::NAN), "n/a");
    }

    #[test]
    fn a_shorter_price_is_rounded_not_cut() {
        assert_eq!(price_options(110.607), ["$110.61", "110.61", "$111"]);
        assert_eq!(price_options(-3.69), ["($3.69)", "(3.69)", "($4)"]);
        assert_eq!(price_options(1046.5), ["$1,046.50", "1,046.50", "$1,047"]);
    }

    #[test]
    fn typed_figures() {
        assert_eq!(parse(Unit::Percent, "7"), Ok(0.07));
        assert_eq!(parse(Unit::Percent, "-2.5%"), Ok(-0.025));
        assert_eq!(parse(Unit::Money, "1,500"), Ok(1.5e9));
        assert_eq!(parse(Unit::Money, "$2.5bn"), Ok(2.5e9));
        assert_eq!(parse(Unit::Money, "(300)"), Ok(-3e8));
        assert_eq!(parse(Unit::Multiple, "12.5x"), Ok(12.5));
        for bad in ["", "abc", "nan", "inf", "1e400", "%", "5 apples"] {
            assert!(parse(Unit::Percent, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn editing_without_a_change_changes_nothing_visible() {
        for (u, x) in [(Unit::Percent, 0.0531), (Unit::Money, 41_546e6), (Unit::Days, 26.0046), (Unit::PerShare, 93.59)] {
            let back = parse(u, &editable(u, x)).unwrap();
            assert_eq!(alone(u, back), alone(u, x));
        }
    }

    #[test]
    fn steps_are_tidy() {
        assert!((step(Unit::PerShare, 93.59) - 0.9).abs() < 1e-12);
        assert_eq!(step(Unit::Money, 0.0), 1e6);
    }
}
