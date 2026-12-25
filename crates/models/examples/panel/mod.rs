//! The file of past reports the forecaster learns from: making its rows, writing and reading them.
use std::collections::BTreeMap;
use std::fmt::Write;

use chrono::NaiveDate;
use tieout_data::market::{Curve, MarketInputs, Observed};
use tieout_data::{Company, Statements, yields};
use tieout_models::learned::{AHEAD, Ahead, Report, YEARS};
use tieout_models::{CompanyModel, Options};

/// One annual report as first filed.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub cik: u64,
    pub sic: u32,
    pub filed: NaiveDate,
    pub report: Report,
    /// What Tieout's default assumptions made of it that day.
    pub default: [Ahead; AHEAD],
}

pub fn rows(c: &Company, from: NaiveDate) -> Vec<Row> {
    let mut dates: Vec<NaiveDate> = ["Assets", "NetIncomeLoss", "ProfitLoss"].iter().flat_map(|t| c.facts.tag(t)).filter(|f| &*f.form == "10-K").map(|f| f.filed).collect();
    dates.sort();
    dates.dedup();
    // The first report of each year; a later one restates it.
    let mut found: BTreeMap<NaiveDate, Row> = BTreeMap::new();
    for filed in dates {
        let row = || {
            let then = c.as_of(filed);
            let s = Statements::from_company(&then, 10).ok()?;
            let report = Report::read(&s)?;
            if report.end < from || found.contains_key(&report.end) {
                return None;
            }
            let (date, y) = yields::ten_year(filed)?;
            let curve = Curve { date, points: vec![(10.0, y)] };
            let market = MarketInputs { curve: Some(Observed { value: curve, source: "US Treasury daily par yields".into(), as_of: Some(date), stale: false }), ..Default::default() };
            let m = CompanyModel::build(&then, &s, &market, &Options::default()).ok()?;
            let at = |key: &str, i: usize| Some(m.model.get(&m.start, m.model.find(&format!("{key}.{}", m.forecast_labels.get(i)?))?));
            let ahead = |i: usize| {
                let revenue = at("Revenue", i)?;
                Some(Ahead { growth: (revenue / report.revenue[0]).ln(), margin: at("OperatingIncome", i)? / revenue })
            };
            let default: Vec<Ahead> = (0..AHEAD).map(ahead).collect::<Option<_>>()?;
            default.iter().all(|a| a.growth.is_finite() && a.margin.is_finite()).then(|| Row { cik: c.cik, sic: c.sic, filed, report, default: default.try_into().unwrap() })
        };
        if let Some(r) = row() {
            found.insert(r.report.end, r);
        }
    }
    found.into_values().collect()
}

pub fn write(rows: &[Row]) -> String {
    let mut out = String::from("cik\tsic\tend\tfiled\trevenue0-3\tprofit0-3\tcapex\tdepreciation\tresearch\tbought\tdefault growth1-5\tdefault margin1-5\n");
    for r in rows {
        let p = &r.report;
        write!(out, "{}\t{}\t{}\t{}", r.cik, r.sic, p.end, r.filed).unwrap();
        for x in p.revenue.iter().chain(&p.profit).chain([&p.capex, &p.depreciation, &p.research, &p.bought]) {
            write!(out, "\t{x}").unwrap();
        }
        for x in r.default.iter().map(|a| a.growth).chain(r.default.iter().map(|a| a.margin)) {
            write!(out, "\t{x:.6}").unwrap();
        }
        out.push('\n');
    }
    out
}

pub fn read(text: &str) -> Vec<Row> {
    let line = |l: &str| {
        let f: Vec<&str> = l.split('\t').collect();
        let n: Vec<f64> = f[4..].iter().map(|x| x.parse().unwrap()).collect();
        let at = 2 * YEARS;
        let report = Report {
            end: f[2].parse().unwrap(),
            revenue: std::array::from_fn(|i| n[i]),
            profit: std::array::from_fn(|i| n[YEARS + i]),
            capex: n[at],
            depreciation: n[at + 1],
            research: n[at + 2],
            bought: n[at + 3],
        };
        let default = std::array::from_fn(|i| Ahead { growth: n[at + 4 + i], margin: n[at + 4 + AHEAD + i] });
        Row { cik: f[0].parse().unwrap(), sic: f[1].parse().unwrap(), filed: f[3].parse().unwrap(), report, default }
    };
    text.lines().skip(1).map(line).collect()
}
