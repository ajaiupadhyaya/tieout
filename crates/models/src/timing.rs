//! When each forecast year ends, how much of it is still to come, and how far off its cash is.

use chrono::NaiveDate;
use tieout_engine::{CellId, Expr, Unit, max, min};

use crate::company::Work;

/// A date as spreadsheets count them: days since 30 December 1899.
pub fn serial(d: NaiveDate) -> f64 {
    (d - NaiveDate::from_ymd_opt(1899, 12, 30).expect("a date")).num_days() as f64
}

/// The date behind a spreadsheet's count of days.
pub fn from_serial(x: f64) -> Option<NaiveDate> {
    let day = x.is_finite().then_some(x.round() as i64)?;
    NaiveDate::from_ymd_opt(1899, 12, 30)?.checked_add_signed(chrono::TimeDelta::try_days(day)?)
}

impl Work<'_> {
    /// Rows that every present value reads. The balance sheet can fall within the first year.
    pub fn timing(&mut self, labels: &[String]) {
        use Unit::*;
        let balance = self.given("BalanceDate", None, "Balance sheet date", Date, "the latest balance sheet: what falls after it is still to come", serial(self.s.column(self.balance).end));
        let price = self.given("PriceDate", None, "Price date", Date, "the day the shares are valued for", serial(self.price_date));
        self.formula("Elapsed", None, "Years from the balance sheet to the price", Number, "", max(price - balance, 0.0) / 365.0);
        for c in self.recent(3) {
            let (p, end) = (self.label(c), self.s.column(c).end);
            self.given("YearEnd", Some(&p), "Year ends", Date, "as filed", serial(end));
        }
        let mut open = self.label(self.s.last_annual());
        let mut count = self.given("YearCount", Some(&open), "Forecast year", Number, "the last year reported is year zero", 0.0);
        let mut far = self.given("YearsToEnd", Some(&open), "Years to the year end", Number, "counted from the balance sheet", 0.0);
        for (i, p) in labels.iter().enumerate() {
            let here = Some(p.as_str());
            self.given("YearEnd", here, "Year ends", Date, "a year after the one before", serial(self.year_end_after(i + 1)));
            count = self.formula("YearCount", here, "Forecast year", Number, "", count + 1.0);
            let begins = self.find("YearEnd", &open).expect("every year has an end");
            let part = self.formula("YearPart", here, "Part of the year still to come", Number, "days after the latest balance sheet, over 365", max(min(1.0 - (balance - begins) / 365.0, 1.0), 0.0));
            far = self.formula("YearsToEnd", here, "Years to the year end", Number, "counted from the balance sheet", far + part);
            self.formula("MidPoint", here, "Years to the middle of it", Number, "cash arrives through the year, so on average half way through what is left", far - part / 2.0);
            open = p.clone();
        }
    }

    pub fn years_to_end(&self, p: &str) -> CellId {
        self.find("YearsToEnd", p).expect("every forecast year has its timing")
    }
}

/// `x` moved part of the way: the whole average of two balances when `switch` is 1, the opening one at 0.
pub fn over_the_year(open: Expr, close: Expr, switch: CellId) -> Expr {
    open.clone() + switch * (close - open) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_counted_as_spreadsheets_count_them() {
        let day = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
        assert_eq!(serial(day), 36526.0);
        assert_eq!(from_serial(36526.0), Some(day));
        assert_eq!(from_serial(f64::NAN), None);
        assert_eq!(from_serial(1e300), None);
    }
}
