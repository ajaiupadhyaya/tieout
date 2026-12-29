//! Prices, rates and risk premia. Each comes from a named source with a date, and
//! a source that fails becomes a named gap rather than a stand-in number.

use std::io::{Cursor, Read};
use std::time::Duration;

use calamine::{Data, Reader};
use chrono::{DateTime, Datelike, NaiveDate, Utc};

pub use crate::industry::{INDUSTRIES, industry_for};
use crate::store::Store;

const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(86400);

/// A value with its source and the date it describes.
#[derive(Clone, Debug)]
pub struct Observed<T> {
    pub value: T,
    pub source: String,
    pub as_of: Option<NaiveDate>,
    /// Served from an old cache because the source was unavailable.
    pub stale: bool,
}

pub type Series = Vec<(NaiveDate, f64)>;

#[derive(Clone, Debug)]
pub struct Quote {
    pub price: f64,
    pub date: NaiveDate,
    pub currency: String,
    /// Daily closes adjusted for splits and dividends, oldest first.
    pub history: Series,
    /// Lowest and highest close of the past year, adjusted for splits but not dividends.
    pub range: Option<(f64, f64)>,
    /// How much the shares moved in the past year: a yearly standard deviation.
    pub volatility: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Curve {
    pub date: NaiveDate,
    /// (years, yield)
    pub points: Vec<(f64, f64)>,
}

impl Curve {
    /// Semiannual par coupon bootstrap, log-linear between coupon dates.
    /// Treat short maturities as interpolated par yields, not money-market quotes.
    pub fn discount(&self, years: f64) -> Option<f64> {
        if self.points.is_empty() || !(0.0..=100.).contains(&years) {
            return None;
        }
        let mut sum = 0.;
        let mut prev = 1.;
        for i in 1..=(years * 2.).ceil() as usize {
            let coupon = self.at(i as f64 / 2.) / 2.;
            let next = (1. - coupon * sum) / (1. + coupon);
            if next <= 0. || !next.is_finite() {
                return None;
            }
            if i as f64 >= years * 2. {
                return Some(prev * (next / prev).powf(years * 2. - i as f64 + 1.));
            }
            sum += next;
            prev = next;
        }
        Some(1.)
    }

    /// Yield at a maturity, interpolated linearly and held flat past the ends.
    pub fn at(&self, years: f64) -> f64 {
        let p = &self.points;
        let i = p.partition_point(|x| x.0 < years);
        if i == 0 {
            return p[0].1;
        }
        if i == p.len() {
            return p[i - 1].1;
        }
        let ((x0, y0), (x1, y1)) = (p[i - 1], p[i]);
        y0 + (y1 - y0) * (years - x0) / (x1 - x0)
    }
}

/// Interest coverage to rating and default spread, lowest coverage first.
#[derive(Clone, Debug)]
pub struct SpreadTable {
    pub updated: Option<NaiveDate>,
    pub rows: Vec<(f64, String, f64)>,
}

impl SpreadTable {
    pub fn lookup(&self, coverage: f64) -> (&str, f64) {
        let i = self.rows.partition_point(|r| r.0 <= coverage).saturating_sub(1);
        (&self.rows[i].1, self.rows[i].2)
    }
}

#[derive(Clone, Debug)]
pub struct IndustryBeta {
    pub name: String,
    pub firms: f64,
    /// Without debt or cash.
    pub unlevered_beta: f64,
    /// As traded, with the debt these companies have.
    pub levered_beta: f64,
}

#[derive(Clone, Debug)]
pub struct Beta {
    pub raw: f64,
    /// Pulled one third of the way to the market's beta of one.
    pub adjusted: f64,
    pub error: f64,
    pub r2: f64,
    pub weeks: usize,
}

#[derive(Clone, Debug)]
pub struct Regression {
    pub intercept: f64,
    pub slopes: Vec<f64>,
    pub errors: Vec<f64>,
    pub r2: f64,
}

/// Five-factor exposures and the yearly premium they imply over the riskless rate.
#[derive(Clone, Debug)]
pub struct FactorModel {
    pub regression: Regression,
    /// Yearly average premium of each factor since the file begins.
    pub premia: [f64; 5],
    pub premium: f64,
    pub days: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MarketInputs {
    pub quote: Option<Observed<Quote>>,
    pub curve: Option<Observed<Curve>>,
    pub equity_premium: Option<Observed<f64>>,
    pub spreads: Option<Observed<SpreadTable>>,
    pub industry: Option<Observed<IndustryBeta>>,
    pub beta: Option<Observed<Beta>>,
    pub factors: Option<Observed<FactorModel>>,
    pub splits: Option<Observed<Vec<Split>>>,
    /// Every source that failed, in words.
    pub problems: Vec<String>,
}

/// A change in the number of shares: `ratio` new shares for each old one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Split {
    pub date: NaiveDate,
    pub ratio: f64,
}
impl std::fmt::Display for Split {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let when = self.date.format("%-d %b %Y");
        // Written the way a company announces it: 10-for-1, 3-for-2, 1-for-8.
        for old in 1..=100 {
            let new = self.ratio * old as f64;
            if (new - new.round()).abs() < 1e-9 && new >= 1.0 {
                return write!(f, "{new:.0}-for-{old} split of {when}");
            }
        }
        write!(f, "split of {when}")
    }
}

/// Every split Yahoo lists, oldest first.
pub fn parse_splits(json: &[u8]) -> Result<Vec<Split>, String> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("unreadable reply ({e})"))?;
    let r = &v["chart"]["result"][0];
    if r.is_null() {
        return Err("no such symbol".into());
    }
    let offset = r["meta"]["gmtoffset"].as_i64().unwrap_or(0);
    let events = r["events"]["splits"].as_object().map(|o| o.values().collect::<Vec<_>>()).unwrap_or_default();
    let mut out: Vec<Split> = events
        .into_iter()
        .filter_map(|e| {
            let (new, old) = (e["numerator"].as_f64()?, e["denominator"].as_f64()?);
            let date = DateTime::from_timestamp(e["date"].as_i64()? + offset, 0)?.date_naive();
            // Real splits are ratios of small whole numbers. A ratio such as 1054:1000 is a
            // price adjustment for a spin-off, which leaves the share count alone.
            let whole = |x: f64| x >= 1.0 && x.fract() == 0.0 && x < 1e9;
            if !whole(new) || !whole(old) {
                return None;
            }
            let (mut a, mut b) = (new as u64, old as u64);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            (new / a as f64 <= 100.0 && old / a as f64 <= 100.0 && new != old).then_some(Split { date, ratio: new / old })
        })
        .collect();
    out.sort_by_key(|s| s.date);
    Ok(out)
}

/// Fetches the splits of one company.
pub fn splits(store: &Store, ticker: &str) -> Result<Observed<Vec<Split>>, String> {
    let url = format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range=max&interval=3mo&events=split", ticker.replace('.', "-"));
    let r = store.read(&format!("Yahoo Finance splits for {ticker}"), &url, DAY / 2, parse_splits).map_err(|e| format!("{e}. A recent share split would go unnoticed"))?;
    Ok(Observed { value: r.value, source:format!("Yahoo Finance splits, fetched {} SHA256 {}",r.fetched,r.hash), as_of: Some(r.fetched.date_naive()), stale: r.stale })
}

impl MarketInputs {
    /// Takes from `other` whatever is missing here. Returns whether anything was taken.
    pub fn fill_from(&mut self, other: MarketInputs) -> bool {
        fn fill<T>(a: &mut Option<Observed<T>>, b: Option<Observed<T>>) -> bool {
            let take = a.is_none() && b.is_some();
            if take {
                *a = b;
            }
            take
        }
        [
            fill(&mut self.quote, other.quote),
            fill(&mut self.curve, other.curve),
            fill(&mut self.equity_premium, other.equity_premium),
            fill(&mut self.spreads, other.spreads),
            fill(&mut self.industry, other.industry),
            fill(&mut self.beta, other.beta),
            fill(&mut self.factors, other.factors),
            fill(&mut self.splits, other.splits),
        ]
        .contains(&true)
    }

    /// Fetches everything at once. Never fails as a whole; see `problems`.
    pub fn fetch(store: &Store, ticker: &str, sic: u32) -> MarketInputs {
        let year = Utc::now().year();
        let yahoo = |t: &str| {
            let sym: String = t.chars().map(|c| if c == '.' { '-' } else { c }).collect();
            format!("https://query1.finance.yahoo.com/v8/finance/chart/{sym}?range=5y&interval=1d")
        };
        let treasury = |y: i32| {
            format!(
                "https://home.treasury.gov/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/{y}/all?type=daily_treasury_yield_curve&field_tdr_date_value={y}&_format=csv"
            )
        };
        const PC: &str = "https://pages.stern.nyu.edu/~adamodar/pc";
        // Everything is parsed before it is kept; see `Store::read`.
        fn get<T>(store: &Store, name: &str, url: &str, age: Duration, parse: impl Fn(&[u8]) -> Result<T, String>) -> Result<(T, bool, String), String> {
            store
                .read(name, url, age, parse)
                .map(|r| (r.value, r.stale, format!("{} {} SHA256 {}", if r.cached { "cached" } else { "fetched" }, r.fetched, r.hash)))
                .map_err(|e| e.to_string())
        }
        std::thread::scope(|s| {
            let quote = s.spawn(|| {
                let (q, stale, stamp) = get(store, &format!("Yahoo Finance prices for {ticker}"), &yahoo(ticker), HOUR / 4, parse_quote)?;
                Ok(Observed { as_of: Some(q.date), value: q, source: format!("Yahoo Finance, {stamp}"), stale })
            });
            let splits = s.spawn(|| splits(store, ticker));
            let index = s.spawn(|| get(store, "Yahoo Finance S&P 500", &yahoo("%5EGSPC"), 12 * HOUR, parse_quote));
            let curve = s.spawn(|| {
                let read = |y| {
                    let (c, stale, stamp) = get(store, "US Treasury yields", &treasury(y), 6 * HOUR, parse_treasury)?;
                    Ok(Observed { as_of: Some(c.date), value: c, source: format!("US Treasury daily par yields, {stamp}"), stale })
                };
                // Early in January the new year's file is still empty.
                read(year).or_else(|e: String| read(year - 1).map_err(|_| e))
            });
            let erp = s.spawn(|| {
                let parse = |b: &[u8]| parse_erp(&sheet(b, "Historical ERP")?);
                let ((as_of, value), stale, stamp) = get(store, "Damodaran equity premium", &format!("{PC}/implprem/ERPbymonth.xlsx"), 7 * DAY, parse)?;
                Ok(Observed { value, source: format!("Damodaran implied equity premium, {stamp}"), as_of: Some(as_of), stale })
            });
            let spreads = s.spawn(|| {
                let parse = |b: &[u8]| parse_spreads(&sheet(b, "Start here Ratings sheet")?);
                let (value, stale, stamp) = get(store, "Damodaran rating spreads", &format!("{PC}/ratings.xls"), 30 * DAY, parse)?;
                Ok(Observed { as_of: value.updated, value, source: format!("Damodaran ratings and spreads, {stamp}"), stale })
            });
            let industry = s.spawn(|| {
                let parse = |b: &[u8]| parse_industry(&sheet(b, "Industry Averages")?, industry_for(sic));
                let ((as_of, value), stale, stamp) = get(store, "Damodaran industry betas", &format!("{PC}/datasets/betas.xls"), 30 * DAY, parse)?;
                Ok(Observed { value, source: format!("Damodaran industry averages, {stamp}"), as_of, stale })
            });
            let french = s.spawn(|| {
                let url = "https://mba.tuck.dartmouth.edu/pages/faculty/ken.french/ftp/F-F_Research_Data_5_Factors_2x3_daily_CSV.zip";
                let parse = |b: &[u8]| {
                    let mut z = zip::ZipArchive::new(Cursor::new(b)).map_err(|e| e.to_string())?;
                    let mut text = String::new();
                    let mut f = z.by_index(0).map_err(|e| e.to_string())?;
                    f.by_ref().take(50 << 20).read_to_string(&mut text).map_err(|e| e.to_string())?;
                    parse_factors(&text)
                };
                get(store, "Ken French factors", url, 14 * DAY, parse)
            });

            let mut out = MarketInputs::default();
            let mut problems = vec![];
            fn keep<T>(r: std::thread::Result<Result<T, String>>, p: &mut Vec<String>) -> Option<T> {
                match r {
                    Ok(Ok(v)) => Some(v),
                    Ok(Err(e)) => {
                        p.push(e);
                        None
                    }
                    Err(_) => {
                        p.push("a data source could not be read".into());
                        None
                    }
                }
            }
            out.quote = keep(quote.join(), &mut problems);
            out.splits = keep(splits.join(), &mut problems);
            let index = keep(index.join(), &mut problems);
            out.curve = keep(curve.join(), &mut problems);
            out.equity_premium = keep(erp.join(), &mut problems);
            out.spreads = keep(spreads.join(), &mut problems);
            out.industry = keep(industry.join(), &mut problems);
            let french = keep(french.join(), &mut problems);
            if let Some(q) = &out.quote {
                if let Some((i, stale, stamp)) = &index {
                    match beta(&q.value.history, &i.history) {
                        Some(b) => {
                            let source = format!("{} weekly returns against the S&P 500, Yahoo Finance index {stamp}", b.weeks);
                            out.beta = Some(Observed { value: b, source, as_of: Some(q.value.date), stale: q.stale || *stale });
                        }
                        None => problems.push(format!("{ticker} has too little price history to measure a beta")),
                    }
                }
                if let Some((f, stale, stamp)) = &french
                    && let Some(m) = factor_model(&q.value.history, f)
                {
                    let source = format!("Fama–French five factors, daily, Ken French data library {stamp}");
                    let as_of = f.last().map(|x| x.0);
                    out.factors = Some(Observed { value: m, source, as_of, stale: *stale || q.stale });
                }
            }
            out.problems = problems;
            out
        })
    }
}

/// Standard deviation of daily log returns over the last 252 trading days, times √252.
/// `None` with less than a quarter of a year of prices.
pub fn volatility(history: &[(NaiveDate, f64)]) -> Option<f64> {
    let recent = &history[history.len().saturating_sub(253)..];
    let r: Vec<f64> = recent.windows(2).map(|w| (w[1].1 / w[0].1).ln()).filter(|x| x.is_finite()).collect();
    if r.len() < 60 {
        return None;
    }
    let mean = r.iter().sum::<f64>() / r.len() as f64;
    Some((r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (r.len() - 1) as f64 * 252.0).sqrt())
}

pub fn parse_quote(json: &[u8]) -> Result<Quote, String> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("unreadable reply ({e})"))?;
    let r = &v["chart"]["result"][0];
    if r.is_null() {
        return Err(v["chart"]["error"]["description"].as_str().unwrap_or("no such symbol").to_string());
    }
    let meta = &r["meta"];
    let offset = meta["gmtoffset"].as_i64().unwrap_or(0);
    let day = |t: i64| DateTime::from_timestamp(t + offset, 0).map(|d| d.date_naive());
    let price = meta["regularMarketPrice"].as_f64().filter(|p| *p > 0.0).ok_or("no price in the reply")?;
    let date = meta["regularMarketTime"].as_i64().and_then(day).ok_or("no price date in the reply")?;
    let times = r["timestamp"].as_array().map_or(&[][..], |v| v);
    let closes = r["indicators"]["adjclose"][0]["adjclose"].as_array().map_or(&[][..], |v| v);
    let history: Series = times
        .iter()
        .zip(closes)
        .filter_map(|(t, c)| Some((day(t.as_i64()?)?, c.as_f64().filter(|c| *c > 0.0)?)))
        .collect();
    let year: Vec<f64> = times
        .iter()
        .zip(r["indicators"]["quote"][0]["close"].as_array().map_or(&[][..], |v| v))
        .filter(|(t, _)| t.as_i64().and_then(day).is_some_and(|d| (date - d).num_days() <= 365))
        .filter_map(|(_, c)| c.as_f64().filter(|c| *c > 0.0))
        .chain([price])
        .collect();
    let range = (year.len() > 1).then(|| (year.iter().copied().fold(f64::INFINITY, f64::min), year.iter().copied().fold(0.0, f64::max)));
    let currency = meta["currency"].as_str().unwrap_or("").to_string();
    let volatility = volatility(&history);
    Ok(Quote { price, date, currency, history, range, volatility })
}

pub fn parse_treasury(csv: &[u8]) -> Result<Curve, String> {
    let text = std::str::from_utf8(csv).map_err(|_| "not text")?;
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head = lines.next().ok_or("empty file")?;
    let cells = |l: &str| l.split(',').map(|c| c.trim().trim_matches('"').to_string()).collect::<Vec<_>>();
    let head = cells(head);
    if head.first().map(String::as_str) != Some("Date") {
        return Err("not a yield table".into());
    }
    let years: Vec<Option<f64>> = head
        .iter()
        .map(|h| {
            let (n, unit) = h.split_once(' ')?;
            let n: f64 = n.parse().ok()?;
            Some(if unit.starts_with("Yr") { n } else { n / 12.0 })
        })
        .collect();
    lines
        .filter_map(|l| {
            let c = cells(l);
            let date = NaiveDate::parse_from_str(c.first()?, "%m/%d/%Y").ok()?;
            let points: Vec<(f64, f64)> =
                years.iter().zip(&c).filter_map(|(y, v)| Some(((*y)?, (v.parse::<f64>().ok()? * 1e4).round() / 1e6))).collect();
            (!points.is_empty()).then_some(Curve { date, points })
        })
        .max_by_key(|c| c.date)
        .ok_or_else(|| "no yields in the file yet".into())
}

/// Daily factor returns as fractions: market excess, size, value, profitability,
/// investment, riskless rate.
pub fn parse_factors(csv: &str) -> Result<Vec<(NaiveDate, [f64; 6])>, String> {
    let rows: Vec<_> = csv
        .lines()
        .filter_map(|l| {
            let mut c = l.split(',').map(str::trim);
            let date = c.next().filter(|d| d.len() == 8)?;
            let date = NaiveDate::parse_from_str(date, "%Y%m%d").ok()?;
            let mut v = [0.0; 6];
            for x in &mut v {
                *x = c.next()?.parse::<f64>().ok()? / 100.0;
            }
            Some((date, v))
        })
        .collect();
    if rows.is_empty() { Err("no factor returns in the file".into()) } else { Ok(rows) }
}

type Rows = Vec<Vec<Data>>;

fn sheet(bytes: &[u8], name: &str) -> Result<Rows, String> {
    let mut w = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| format!("Damodaran workbook: {e}"))?;
    let r = w.worksheet_range(name).map_err(|e| format!("Damodaran workbook has no sheet {name}: {e}"))?;
    Ok(r.rows().map(|r| r.to_vec()).collect())
}

fn number(d: Option<&Data>) -> Option<f64> {
    match d? {
        Data::Float(f) => Some(*f),
        Data::Int(i) => Some(*i as f64),
        Data::DateTime(t) => Some(t.as_f64()),
        _ => None,
    }
}
fn text(d: Option<&Data>) -> Option<&str> {
    match d? {
        Data::String(s) => Some(s.trim()),
        _ => None,
    }
}
/// A date cell. Some workbooks count days from 1904 instead of 1900, and say so.
fn day(d: Option<&Data>) -> Option<NaiveDate> {
    match d? {
        Data::DateTime(t) => Some(t.as_datetime()?.date()),
        _ => None,
    }
}

fn parse_erp(rows: &Rows) -> Result<(NaiveDate, f64), String> {
    let bad = "Damodaran equity premium: the layout has changed";
    let head = rows.iter().position(|r| text(r.first()) == Some("Start of month")).ok_or(bad)?;
    let col = rows[head].iter().position(|c| text(Some(c)) == Some("ERP (T12m)")).ok_or(bad)?;
    let (date, v) = rows[head + 1..]
        .iter()
        .filter_map(|r| Some((day(r.first())?, number(r.get(col))?)))
        .max_by_key(|x| x.0)
        .ok_or(bad)?;
    if (0.005..0.2).contains(&v) { Ok((date, v)) } else { Err(bad.into()) }
}

fn parse_spreads(rows: &Rows) -> Result<SpreadTable, String> {
    let bad = "Damodaran rating spreads: the layout has changed";
    // The first table is for large non-financial companies.
    let head = rows
        .iter()
        .position(|r| r.iter().any(|c| text(Some(c)) == Some("Rating is")) && r.iter().any(|c| text(Some(c)) == Some("Spread is")))
        .ok_or(bad)?;
    let rating = rows[head].iter().position(|c| text(Some(c)) == Some("Rating is")).ok_or(bad)?;
    if rating < 2 {
        return Err(bad.into());
    }
    let table: Vec<_> = rows[head + 1..]
        .iter()
        .map_while(|r| Some((number(r.get(rating - 2))?, text(r.get(rating))?.to_string(), number(r.get(rating + 1))?)))
        .collect();
    let ordered = table.windows(2).all(|w| w[0].0 < w[1].0 && w[0].2 >= w[1].2);
    if table.len() < 10 || !ordered {
        return Err(bad.into());
    }
    Ok(SpreadTable { updated: None, rows: table })
}

fn parse_industry(rows: &Rows, name: &str) -> Result<(Option<NaiveDate>, IndustryBeta), String> {
    let bad = "Damodaran industry betas: the layout has changed";
    let head = rows.iter().position(|r| text(r.first()) == Some("Industry Name")).ok_or(bad)?;
    let at = |want: &str| rows[head].iter().position(|c| text(Some(c)) == Some(want)).ok_or(bad);
    let (firms, beta, traded) = (at("Number of firms")?, at("Unlevered beta corrected for cash")?, at("Beta")?);
    let row = rows.iter().find(|r| text(r.first()) == Some(name)).ok_or(format!("Damodaran has no industry called {name}"))?;
    let updated = rows.iter().find(|r| text(r.first()) == Some("Date updated:")).and_then(|r| day(r.get(1)));
    let get = |i| number(row.get(i)).ok_or(bad);
    Ok((updated, IndustryBeta { name: name.into(), firms: get(firms)?, unlevered_beta: get(beta)?, levered_beta: get(traded)? }))
}

/// Least squares with an intercept. `None` if there are too few points or the
/// explanatory series cannot be told apart.
pub fn regress(y: &[f64], xs: &[Vec<f64>]) -> Option<Regression> {
    let (n, k) = (y.len(), xs.len() + 1);
    if n < k + 10 || xs.iter().any(|x| x.len() != n) {
        return None;
    }
    let col = |j: usize, i: usize| if j == 0 { 1.0 } else { xs[j - 1][i] };
    // Householder QR with column pivoting. Apply the same reflectors to the response.
    if y.iter().chain(xs.iter().flatten()).any(|v| !v.is_finite()) {
        return None;
    }
    let dot = |x: &[f64], z: &[f64]| x.iter().zip(z).map(|(a, b)| a * b).sum::<f64>();
    let mut cols: Vec<Vec<f64>> = (0..k).map(|j| (0..n).map(|i| col(j, i)).collect()).collect();
    let mut order: Vec<_> = (0..k).collect();
    let mut qty = y.to_vec();
    let mut scale = 0.;
    for p in 0..k {
        let norm = |j: usize| dot(&cols[j][p..], &cols[j][p..]).sqrt();
        let j = (p..k).max_by(|&i, &j| norm(i).total_cmp(&norm(j)))?;
        let len = norm(j);
        if p == 0 {
            scale = len;
        }
        if !len.is_finite() || len <= f64::EPSILON * n as f64 * scale {
            return None;
        }
        order.swap(p, j);
        cols.swap(p, j);
        let mut v = cols[p][p..].to_vec();
        v[0] += len.copysign(v[0]);
        let denom = dot(&v, &v) / 2.;
        for column in cols[p..].iter_mut().chain([&mut qty]) {
            let factor = dot(&column[p..], &v) / denom;
            for (x, u) in column[p..].iter_mut().zip(&v) {
                *x -= factor * u;
            }
        }
    }
    qty.truncate(k);
    let r: Vec<Vec<f64>> = (0..k).map(|i| cols.iter().map(|c| c[i]).collect()).collect();
    let solve = |mut rhs: Vec<f64>| {
        let mut result = vec![0.; k];
        for i in (0..k).rev() {
            rhs[i] = (rhs[i] - dot(&r[i][i + 1..], &rhs[i + 1..])) / r[i][i];
            result[order[i]] = rhs[i];
        }
        result
    };
    let b = solve(qty);
    let mut variance = vec![0.; k];
    for j in 0..k {
        let mut unit = vec![0.; k];
        unit[j] = 1.;
        for (v, x) in variance.iter_mut().zip(solve(unit)) {
            *v += x * x;
        }
    }
    let mean = y.iter().sum::<f64>() / n as f64;
    let (mut sse, mut sst) = (0.0, 0.0);
    for i in 0..n {
        let fit: f64 = (0..k).map(|j| b[j] * col(j, i)).sum();
        sse += (y[i] - fit).powi(2);
        sst += (y[i] - mean).powi(2);
    }
    let var = sse / (n - k) as f64;
    let errors = (1..k).map(|j| (var * variance[j]).sqrt()).collect();
    Some(Regression { intercept: b[0], slopes: b[1..].to_vec(), errors, r2: 1.0 - sse / sst })
}

/// Beta from weekly returns over the shared history.
pub fn beta(stock: &Series, index: &Series) -> Option<Beta> {
    let other: std::collections::HashMap<_, _> = index.iter().copied().collect();
    let mut weeks: Vec<((i32, u32), f64, f64)> = vec![];
    for &(d, p) in stock {
        let Some(&q) = other.get(&d) else { continue };
        let w = d.iso_week();
        let key = (w.year(), w.week());
        match weeks.last_mut() {
            Some(l) if l.0 == key => *l = (key, p, q),
            _ => weeks.push((key, p, q)),
        }
    }
    // The current week may not be over.
    weeks.pop();
    let (y, x): (Vec<f64>, Vec<f64>) = weeks.windows(2).map(|w| (w[1].1 / w[0].1 - 1.0, w[1].2 / w[0].2 - 1.0)).unzip();
    if y.len() < 50 {
        return None;
    }
    let r = regress(&y, &[x])?;
    let raw = r.slopes[0];
    Some(Beta { raw, adjusted: raw * 2.0 / 3.0 + 1.0 / 3.0, error: r.errors[0], r2: r.r2, weeks: y.len() })
}

/// Regresses daily excess returns on the five factors, and prices the exposures
/// at each factor's average since the file begins.
pub fn factor_model(stock: &Series, factors: &[(NaiveDate, [f64; 6])]) -> Option<FactorModel> {
    if factors.windows(2).any(|w| w[1].0 <= w[0].0) {
        return None;
    }
    let by_day: std::collections::HashMap<_, _> = factors.windows(2).map(|w| (w[1].0, (w[0].0, w[1].1))).collect();
    let mut y = vec![];
    let mut xs = vec![vec![]; 5];
    for w in stock.windows(2) {
        // Skip gaps, where one return would span several factor days.
        if (w[1].0 - w[0].0).num_days() > 5 {
            continue;
        }
        let Some((prev, f)) = by_day.get(&w[1].0) else { continue };
        if *prev != w[0].0 {
            continue;
        }
        y.push(w[1].1 / w[0].1 - 1.0 - f[5]);
        for (x, v) in xs.iter_mut().zip(f) {
            x.push(*v);
        }
    }
    if y.len() < 250 {
        return None;
    }
    let regression = regress(&y, &xs)?;
    let premia: [f64; 5] = std::array::from_fn(|k| 252.0 * factors.iter().map(|f| f.1[k]).sum::<f64>() / factors.len() as f64);
    let premium = regression.slopes.iter().zip(premia).map(|(b, p)| b * p).sum();
    Some(FactorModel { regression, premia, premium, days: y.len() })
}
