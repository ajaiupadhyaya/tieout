//! Another company in brief: what a comparison or a merger needs to know about it.

use chrono::{Months, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::company::CompanyModel;

/// Figures of one year, in dollars. `None` when the filings do not give them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    pub revenue: Option<f64>,
    pub ebitda: Option<f64>,
    pub ebit: Option<f64>,
    pub net_income: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Year {
    pub label: String,
    pub end: NaiveDate,
    /// Filed, as opposed to forecast.
    pub actual: bool,
    pub f: Figures,
}

/// Taken from the company's own [`CompanyModel`] at its default assumptions. Small
/// enough to ship with the app and to keep in the graph of another company.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Party {
    pub ticker: String,
    pub name: String,
    pub price: Option<f64>,
    pub price_date: NaiveDate,
    /// Shares outstanding, unvested awards, and options with their average strike.
    pub basic: Option<f64>,
    pub unvested: Option<f64>,
    pub options: Option<(f64, f64)>,
    /// Debt, preferred stock and minorities, less cash and investments: what
    /// enterprise value adds to the market value of the shares.
    pub claims: Option<f64>,
    pub debt: Option<f64>,
    /// Cash and investments.
    pub cash: Option<f64>,
    pub assets: Option<f64>,
    pub goodwill: Option<f64>,
    pub book_equity: Option<f64>,
    pub balance_date: NaiveDate,
    pub ltm: Figures,
    /// Three filed years, then the forecast, oldest first.
    pub years: Vec<Year>,
    /// Kept with the app, not fetched.
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub filings: Vec<String>,
}

/// Fiscal years that end within this many days of each other are the same year.
const SAME: i64 = 10;

impl Party {
    pub fn from_model(m: &CompanyModel) -> Party {
        let get = |key: &str| m.model.find(key).map(|c| m.model.get(&m.start, c)).filter(|x| x.is_finite());
        let figures = |p: &str| Figures {
            revenue: get(&format!("Revenue.{p}")),
            ebitda: get(&format!("Ebitda.{p}")),
            ebit: get(&format!("OperatingIncome.{p}")),
            net_income: get(&format!("NetIncome.{p}")),
        };
        let plan = m.sheets.iter().find(|s| s.id == crate::SheetId::Forecast).expect("a model has a forecast");
        let years = plan
            .columns
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let gap = i as i32 + 1 - plan.actual as i32;
                let months = Months::new(12 * gap.unsigned_abs());
                let end = if gap < 0 { m.year_end - months } else { m.year_end + months };
                Year { label: label.clone(), end, actual: i < plan.actual, f: figures(label) }
            })
            .collect();
        let bs = &m.balance.0;
        let balance = |line: &str| get(&format!("{line}.{bs}")).or_else(|| get(&format!("Carried{line}")));
        Party {
            ticker: m.ticker.clone(),
            name: m.name.clone(),
            price: get("Price"),
            price_date: m.price_date,
            basic: get("BasicShares"),
            unvested: m.awards.0,
            options: m.awards.1,
            claims: get("MarketEnterprise").zip(get("MarketCap")).map(|(ev, cap)| ev - cap),
            debt: get("Debt"),
            cash: get("BridgeAssets"),
            assets: balance("TotalAssets"),
            goodwill: balance("Goodwill"),
            book_equity: balance("ParentEquity"),
            balance_date: m.balance.1,
            ltm: figures("LTM"),
            years,
            saved: false,
            filings: m
                .sources
                .values()
                .flat_map(|x| &x.facts)
                .filter(|f| f.end >= m.year_end - chrono::Duration::days(370))
                .map(|f| format!("{} {} {}", f.filed, f.form, f.accn))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
        }
    }

    /// The two fiscal years that a twelve-month period ending on `end` falls in, and the
    /// share of the period that belongs to the later one. `None` outside the years known.
    pub fn share_of_years(&self, end: NaiveDate) -> Option<(usize, usize, f64)> {
        if let Some(i) = self.years.iter().position(|y| (y.end - end).num_days().abs() <= SAME) {
            return Some((i, i, 1.0));
        }
        let i = self.years.windows(2).position(|w| w[0].end < end && end < w[1].end)?;
        let (a, b) = (self.years[i].end, self.years[i + 1].end);
        Some((i, i + 1, (end - a).num_days() as f64 / (b - a).num_days() as f64))
    }

    /// A figure for the twelve months ending on `end`, weighted by days between the two
    /// fiscal years it falls in.
    pub fn in_year_to(&self, end: NaiveDate, f: fn(&Figures) -> Option<f64>) -> Option<f64> {
        let (a, b, w) = self.share_of_years(end)?;
        if a == b {
            return f(&self.years[a].f);
        }
        Some(f(&self.years[a].f)? * (1.0 - w) + f(&self.years[b].f)? * w)
    }
}
