//! What the ten-year Treasury yielded on past days, for judging old forecasts by what
//! was known when they could have been made.

use std::sync::LazyLock;

use chrono::NaiveDate;

static YIELDS: LazyLock<Vec<(NaiveDate, f64)>> = LazyLock::new(|| {
    include_str!("yields.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let (d, y) = l.split_once('\t').expect("a date and a yield");
            (d.parse().expect("a date"), y.parse::<f64>().expect("a yield") / 100.0)
        })
        .collect()
});

/// The last yield published on or before `date`, with its own date. `None` before 2009.
pub fn ten_year(date: NaiveDate) -> Option<(NaiveDate, f64)> {
    let i = YIELDS.partition_point(|y| y.0 <= date);
    i.checked_sub(1).map(|i| YIELDS[i])
}
