use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;

/// One reported figure.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub start: Option<NaiveDate>,
    pub end: NaiveDate,
    pub val: Decimal,
    pub form: Arc<str>,
    pub accn: Arc<str>,
    pub filed: NaiveDate,
    pub fy: Option<i32>,
}

/// Where a figure was reported: enough to find it in the filing.
#[derive(Clone, Debug, PartialEq)]
pub struct FactRef {
    pub tag: Arc<str>,
    pub form: Arc<str>,
    pub accn: Arc<str>,
    pub filed: NaiveDate,
    pub start: Option<NaiveDate>,
    pub end: NaiveDate,
    pub val: Decimal,
}

#[derive(Debug)]
pub struct ParseError(pub String);
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "SEC data could not be read: {}", self.0)
    }
}
impl std::error::Error for ParseError {}

/// All figures a company has reported in annual and quarterly reports. For each
/// tag and period the most recently filed value wins.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    tags: HashMap<Arc<str>, Vec<Fact>>,
}

#[derive(Deserialize)]
struct RawTag<'a> {
    #[serde(borrow)]
    units: HashMap<&'a str, Vec<RawFact<'a>>>,
}
#[derive(Deserialize)]
struct RawFact<'a> {
    start: Option<NaiveDate>,
    end: NaiveDate,
    #[serde(borrow)]
    val: &'a RawValue,
    accn: &'a str,
    fy: Option<i32>,
    form: Option<&'a str>,
    filed: NaiveDate,
}

impl Facts {
    pub fn parse(json: &[u8]) -> Result<Facts, ParseError> {
        let root: RawRoot = serde_json::from_slice(json).map_err(|e| ParseError(e.to_string()))?;
        let mut pool: HashMap<String, Arc<str>> = HashMap::new();
        let mut intern = |s: &str| pool.entry(s.to_string()).or_insert_with(|| s.into()).clone();
        let mut tags = HashMap::new();
        for space in ["us-gaap", "dei"] {
            let Some(raw) = root.facts.get(space) else { continue };
            let raw: HashMap<String, RawTag> =
                serde_json::from_str(raw.get()).map_err(|e| ParseError(e.to_string()))?;
            for (tag, body) in raw {
                let mut v = vec![];
                for (unit, facts) in &body.units {
                    if !matches!(*unit, "USD" | "shares" | "USD/shares" | "pure") {
                        continue;
                    }
                    for x in facts {
                        let form = x.form.unwrap_or("");
                        if !form.starts_with("10-K") && !form.starts_with("10-Q") {
                            continue;
                        }
                        let text = x.val.get();
                        let val = Decimal::from_str(text)
                            .or_else(|_| Decimal::from_scientific(text))
                            .map_err(|_| ParseError(format!("{tag} has the value {text}")))?;
                        v.push(Fact {
                            start: x.start,
                            end: x.end,
                            val,
                            form: intern(form),
                            accn: intern(x.accn),
                            filed: x.filed,
                            fy: x.fy,
                        });
                    }
                }
                if !v.is_empty() {
                    v.sort_by_key(|f| (f.end, f.start, f.filed));
                    tags.insert(Arc::from(tag), v);
                }
            }
        }
        if tags.is_empty() {
            return Err(ParseError("no annual or quarterly report figures".into()));
        }
        Ok(Facts { tags })
    }

    /// Only what had been filed on or before `date`.
    pub fn as_of(&self, date: NaiveDate) -> Facts {
        let tags = self
            .tags
            .iter()
            .filter_map(|(t, v)| {
                let v: Vec<Fact> = v.iter().filter(|f| f.filed <= date).cloned().collect();
                (!v.is_empty()).then(|| (t.clone(), v))
            })
            .collect();
        Facts { tags }
    }

    pub fn tag(&self, tag: &str) -> &[Fact] {
        self.tags.get(tag).map_or(&[], |v| v)
    }

    /// A figure for a span of time. Fiscal periods shift by a few days between
    /// years and filers, so both ends may differ from the request by up to a week.
    pub fn duration(&self, tag: &str, start: NaiveDate, end: NaiveDate) -> Option<&Fact> {
        let near = |a: NaiveDate, b: NaiveDate| (a - b).num_days().abs() <= 7;
        self.tag(tag)
            .iter()
            .filter(|f| f.start.is_some_and(|s| near(s, start)) && near(f.end, end))
            .max_by_key(|f| f.filed)
    }

    /// A figure at a point in time.
    pub fn instant(&self, tag: &str, at: NaiveDate) -> Option<&Fact> {
        self.tag(tag).iter().filter(|f| f.start.is_none() && f.end == at).max_by_key(|f| f.filed)
    }

    pub fn reference(&self, tag: &str, f: &Fact) -> FactRef {
        FactRef {
            tag: self.tags.get_key_value(tag).map(|(k, _)| k.clone()).unwrap_or_else(|| tag.into()),
            form: f.form.clone(),
            accn: f.accn.clone(),
            filed: f.filed,
            start: f.start,
            end: f.end,
            val: f.val,
        }
    }
}

/// First pass: split by taxonomy without reading the ones we ignore.
#[derive(Deserialize)]
struct RawRoot<'a> {
    #[serde(borrow)]
    facts: HashMap<String, &'a RawValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FilingRef {
    pub form: String,
    pub accn: String,
    pub filed: NaiveDate,
    pub period: Option<NaiveDate>,
    pub document: String,
}

/// A registrant and everything it has reported.
#[derive(Clone, Debug)]
pub struct Company {
    pub cik: u64,
    pub name: String,
    pub tickers: Vec<String>,
    pub sic: u32,
    pub industry: String,
    pub filings: Vec<FilingRef>,
    pub facts: Facts,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCompany {
    cik: serde_json::Value,
    name: String,
    #[serde(default)]
    sic: String,
    #[serde(default)]
    sic_description: String,
    #[serde(default)]
    tickers: Vec<String>,
    filings: RawFilings,
}
#[derive(Deserialize)]
struct RawFilings {
    recent: RawRecent,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRecent {
    accession_number: Vec<String>,
    form: Vec<String>,
    filing_date: Vec<NaiveDate>,
    report_date: Vec<String>,
    primary_document: Vec<String>,
}

impl Company {
    /// `facts` is SEC's company facts document and `submissions` its filing index.
    pub fn parse(facts: &[u8], submissions: &[u8]) -> Result<Company, ParseError> {
        Ok(Company { facts: Facts::parse(facts)?, ..Self::parse_index(submissions)? })
    }

    /// The company and its list of filings, without any figures.
    pub fn parse_index(submissions: &[u8]) -> Result<Company, ParseError> {
        let c: RawCompany = serde_json::from_slice(submissions).map_err(|e| ParseError(e.to_string()))?;
        let cik = match &c.cik {
            serde_json::Value::String(s) => s.parse().ok(),
            v => v.as_u64(),
        };
        let r = c.filings.recent;
        let filings = (0..r.form.len())
            .filter(|&i| r.form[i].starts_with("10-K") || r.form[i].starts_with("10-Q"))
            .filter_map(|i| {
                Some(FilingRef {
                    form: r.form[i].clone(),
                    accn: r.accession_number.get(i)?.clone(),
                    filed: *r.filing_date.get(i)?,
                    period: r.report_date.get(i)?.parse().ok(),
                    document: r.primary_document.get(i)?.clone(),
                })
            })
            .collect();
        Ok(Company {
            cik: cik.ok_or_else(|| ParseError("no company number".into()))?,
            name: c.name,
            tickers: c.tickers,
            sic: c.sic.parse().unwrap_or(0),
            industry: c.sic_description,
            filings,
            facts: Facts::default(),
        })
    }

    pub fn as_of(&self, date: NaiveDate) -> Company {
        let mut c = self.clone();
        c.facts = self.facts.as_of(date);
        c.filings.retain(|f| f.filed <= date);
        c
    }

    pub fn filing_url(&self, accn: &str) -> String {
        filing_url(self.cik, accn)
    }
}

/// Web address of the filing index page for a company and accession number.
pub fn filing_url(cik: u64, accn: &str) -> String {
    format!("https://www.sec.gov/Archives/edgar/data/{cik}/{}/{accn}-index.htm", accn.replace('-', ""))
}
