//! Finds a company and builds its model: live data, then the local cache, then the
//! copies that ship with the app.

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;

use serde::Deserialize;
use tieout_data::market::{Beta, Curve, IndustryBeta, MarketInputs, Observed, Quote, Split, SpreadTable};
use tieout_data::{Company, Facts, Statements, Store, StoreError};
use tieout_models::{Book, CompanyModel, Defaults, ModelError, Options, Party, Returned, Taken};
use tieout_tui::{Failure, Opened, Plan, Source, Subject};

use crate::index;

/// Companies to start with. The first seven also ship with their data.
const KNOWN: [(&str, u64, &str); 18] = [
    ("KO", 21344, "Coca-Cola"),
    ("AAPL", 320193, "Apple"),
    ("MSFT", 789019, "Microsoft"),
    ("HD", 354950, "Home Depot"),
    ("NUE", 73309, "Nucor"),
    ("DAL", 27904, "Delta Air Lines"),
    ("JPM", 19617, "JPMorgan Chase"),
    ("CAT", 18230, "Caterpillar"),
    ("COST", 909832, "Costco"),
    ("F", 37996, "Ford"),
    ("GOOGL", 1652044, "Alphabet"),
    ("HCA", 860730, "HCA Healthcare"),
    ("NFLX", 1065280, "Netflix"),
    ("O", 726728, "Realty Income"),
    ("PFE", 78003, "Pfizer"),
    ("UNP", 100885, "Union Pacific"),
    ("WMT", 104169, "Walmart"),
    ("XOM", 34088, "Exxon Mobil"),
];

macro_rules! saved {
    ($($t:literal),*) => {
        &[$(($t, include_bytes!(concat!("../snapshots/", $t, ".facts.json.gz")), include_bytes!(concat!("../snapshots/", $t, ".filings.json")))),*]
    };
}
type Saved = (&'static str, &'static [u8], &'static [u8]);
static SAVED: &[Saved] = saved!["KO", "AAPL", "MSFT", "HD", "NUE", "DAL", "JPM"];
static SAVED_MARKET: &str = include_str!("../snapshots/market.json");
/// The peers of the six that are not a bank, in brief, for use without a connection.
static SAVED_PARTIES: &str = include_str!("../snapshots/parties.json");

#[derive(Deserialize)]
struct SavedMarket {
    date: chrono::NaiveDate,
    treasury: Vec<(f64, f64)>,
    equity_premium: f64,
    equity_premium_date: chrono::NaiveDate,
    /// Lowest interest cover for each rating, and its default spread.
    ratings: Vec<(f64, String, f64)>,
    companies: std::collections::HashMap<String, SavedCompany>,
    splits: std::collections::HashMap<String, Vec<(chrono::NaiveDate, f64)>>,
}
#[derive(Deserialize)]
struct SavedCompany {
    price: f64,
    year: (f64, f64),
    volatility: f64,
    industry: String,
    firms: f64,
    unlevered_beta: f64,
    /// Only banks need it.
    #[serde(default = "unknown")]
    levered_beta: f64,
    beta: f64,
    beta_error: f64,
    weeks: usize,
}

fn unknown() -> f64 {
    f64::NAN
}

/// The single dated market figures kept for a company that ships with the app.
fn saved_market(ticker: &str) -> Option<MarketInputs> {
    let mut m: SavedMarket = serde_json::from_str(SAVED_MARKET).expect("the saved market figures are valid");
    let c = m.companies.remove(ticker)?;
    fn kept<T>(value: T, source: &str, as_of: chrono::NaiveDate) -> Option<Observed<T>> {
        Some(Observed { value, source: format!("{source}, saved with the app"), as_of: Some(as_of), stale: false })
    }
    let date = m.date;
    Some(MarketInputs {
        quote: kept(Quote { price: c.price, date, currency: "USD".into(), history: vec![], range: Some(c.year), volatility: Some(c.volatility) }, "Yahoo Finance", date),
        curve: kept(Curve { date, points: m.treasury }, "US Treasury daily par yields", date),
        equity_premium: kept(m.equity_premium, "Damodaran implied equity premium", m.equity_premium_date),
        spreads: kept(SpreadTable { updated: None, rows: m.ratings }, "Damodaran ratings and spreads", date),
        industry: kept(IndustryBeta { name: c.industry, firms: c.firms, unlevered_beta: c.unlevered_beta, levered_beta: c.levered_beta }, "Damodaran industry averages", date),
        beta: kept(
            Beta { raw: c.beta, adjusted: c.beta * 2.0 / 3.0 + 1.0 / 3.0, error: c.beta_error, r2: f64::NAN, weeks: c.weeks },
            "weekly returns against the S&P 500, Yahoo Finance",
            date,
        ),
        splits: kept(
            m.splits.remove(ticker).unwrap_or_default().into_iter().map(|(date, ratio)| Split { date, ratio }).collect(),
            "Yahoo Finance",
            date,
        ),
        ..Default::default()
    })
}

fn unzip(gz: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut v = vec![];
    flate2::read::GzDecoder::new(gz).read_to_end(&mut v).expect("the saved filings are intact");
    v
}

pub struct Library {
    home: PathBuf,
    offline: bool,
    contact: RwLock<Option<String>>,
    defaults: Defaults,
}

const DAY: Duration = Duration::from_secs(86400);
const TICKERS: &str = "https://www.sec.gov/files/company_tickers.json";

impl Library {
    /// `home` holds the cache and the contact for SEC.
    pub fn new(home: PathBuf, offline: bool) -> Library {
        let contact = std::fs::read_to_string(home.join("contact.txt")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        Library { home, offline, contact: RwLock::new(contact), defaults: Defaults::default() }
    }

    /// Where companies opened from now on get their growth and margins. Peers keep the averages, as the saved ones have.
    pub fn with(self, defaults: Defaults) -> Library {
        Library { defaults, ..self }
    }

    pub fn default_home() -> PathBuf {
        if let Some(p) = std::env::var_os("TIEOUT_HOME") {
            return p.into();
        }
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()));
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Tieout")
        } else {
            std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from).join("tieout")
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn has_contact(&self) -> bool {
        self.contact.read().unwrap().is_some()
    }
    pub fn forget_contact(&self) -> std::io::Result<()> {
        *self.contact.write().unwrap() = None;
        match std::fs::remove_file(self.home.join("contact.txt")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn store(&self) -> Store {
        Store::new(self.home.join("cache"), self.offline, self.contact.read().unwrap().clone())
    }

    /// SEC's ticker list as (ticker, company number, name).
    fn tickers(&self, store: &Store) -> Result<Vec<(String, u64, String)>, StoreError> {
        #[derive(Deserialize)]
        struct Row {
            cik_str: u64,
            ticker: String,
            title: String,
        }
        let parse = |b: &[u8]| serde_json::from_slice::<std::collections::BTreeMap<u32, Row>>(b).map_err(|e| e.to_string());
        let rows = store.read("SEC ticker list", TICKERS, 7 * DAY, parse)?.value;
        Ok(rows.into_values().map(|r| (r.ticker, r.cik_str, r.title)).collect())
    }

    fn number(&self, store: &Store, query: &str) -> Result<(u64, Option<String>), Failure> {
        let q = query.trim().to_uppercase().replace('.', "-");
        if let Some(k) = KNOWN.iter().find(|k| k.0 == q) {
            return Ok((k.1, Some(q)));
        }
        if let Some(f) = index::find(&q) {
            return Ok((f.cik, Some(q)));
        }
        let digits = q.strip_prefix("CIK").unwrap_or(&q).trim();
        if !digits.is_empty() && digits.len() <= 10 && digits.chars().all(|c| c.is_ascii_digit()) {
            return Ok((digits.parse().unwrap(), None));
        }
        match self.tickers(store) {
            Ok(list) => match list.into_iter().find(|r| r.0 == q) {
                Some(r) => Ok((r.1, Some(q))),
                None => Err(Failure::Other(format!("SEC lists no company with the ticker {q}"))),
            },
            Err(_) if !self.has_contact() && !self.offline => Err(Failure::NeedsContact),
            Err(e) => Err(Failure::Other(e.to_string())),
        }
    }

    fn brief(&self, ticker: &str) -> Result<Party, Failure> {
        let why = match self.load_with(ticker, Defaults::Averages) {
            Ok(o) => match o.subject {
                Subject::Valued(m) if m.is_bank() => {
                    return Err(Failure::Other(format!("{ticker} is a bank. Peers and mergers here compare enterprise value and EBITDA, which banks do not have")));
                }
                Subject::Valued(m) => {
                    let mut p = Party::from_model(&m);
                    p.saved = o.origin.contains("saved with the app");
                    // A comparison needs a price. A saved copy has one.
                    if p.price.is_some() {
                        return Ok(p);
                    }
                    Failure::Other(format!("{ticker} has no market price"))
                }
                Subject::Filings(_, why) => return Err(Failure::Other(format!("{ticker}: {why}"))),
            },
            Err(e) => e,
        };
        let saved: Vec<Party> = serde_json::from_str(SAVED_PARTIES).expect("the saved peers are valid");
        saved.into_iter().find(|p| p.ticker == ticker).map(|p| Party { saved: true, ..p }).ok_or(why)
    }

    /// Reads several companies in brief, a few at a time, in the order given, and says in
    /// words which could not be read.
    pub fn parties(&self, tickers: &[String]) -> (Vec<Party>, Vec<String>) {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut all: Vec<(usize, Result<Party, String>)> = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..tickers.len().min(3))
                .map(|_| {
                    s.spawn(|| {
                        let mut mine = vec![];
                        while let Some((i, t)) = Some(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).and_then(|i| Some((i, tickers.get(i)?))) {
                            mine.push((i, self.party(t).map_err(|e| match e {
                                Failure::Other(e) => e,
                                Failure::NeedsContact => format!("{t} is not in the list that ships with the app, and looking it up needs a contact: see tieout --help"),
                            })));
                        }
                        mine
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("reading a company does not panic")).collect()
        });
        all.sort_by_key(|x| x.0);
        let (mut found, mut failed) = (vec![], vec![]);
        for (_, r) in all {
            match r {
                Ok(p) => found.push(p),
                Err(e) => failed.push(e),
            }
        }
        (found, failed)
    }

    pub fn load(&self, query: &str) -> Result<Opened, Failure> {
        self.load_with(query, self.defaults)
    }

    fn load_with(&self, query: &str, defaults: Defaults) -> Result<Opened, Failure> {
        let store = self.store();
        let (cik, ticker) = self.number(&store, query)?;
        let (facts, index) = std::thread::scope(|s| {
            let a = s.spawn(|| {
                let url = format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010}.json");
                store.read("SEC company facts", &url, DAY, |b| Facts::parse(b).map_err(|e| e.to_string()))
            });
            let url = format!("https://data.sec.gov/submissions/CIK{cik:010}.json");
            let b = store.read("SEC filing index", &url, DAY, |b| Company::parse_index(b).map_err(|e| e.to_string()));
            (a.join().expect("the download does not panic"), b)
        });
        let saved = ticker.as_deref().and_then(|t| SAVED.iter().find(|s| s.0 == t));
        let mut notes: Vec<String> = vec![];
        let (company, origin, live) = match (facts, index) {
            (Ok(f), Ok(i)) => {
                let old = if f.stale { ", an old copy because SEC could not be reached" } else { "" };
                let origin = format!("SEC filings fetched {}{old}", f.fetched.with_timezone(&chrono::Local).format("%-d %b %Y"));
                (Company { facts: f.value, ..i.value }, origin, true)
            }
            (Err(e), _) | (_, Err(e)) => match saved {
                Some(s) => {
                    let c = Company::parse(&unzip(s.1), s.2).map_err(|e| Failure::Other(e.to_string()))?;
                    if !self.offline {
                        notes.push(format!("{e}. Using the filings saved with the app."));
                    }
                    (c, "SEC filings saved with the app".to_string(), false)
                }
                None if matches!(e, StoreError::Refused { status: 404, .. }) => {
                    return Err(Failure::Other(format!("SEC has no financial data for {query}")));
                }
                None => return Err(Failure::Other(e.to_string())),
            },
        };
        let mut company = company;
        // SEC lists several share classes; keep the one that was asked for first, since its
        // price is the one used.
        if let Some(t) = &ticker {
            company.tickers.retain(|x| x != t);
            company.tickers.insert(0, t.clone());
        }
        let statements = Statements::from_company(&company, 10).map_err(|e| Failure::Other(format!("{}: {e}", company.name)))?;

        let refuse = |e: ModelError| Failure::Other(format!("{}: {e}", company.name));
        if let Some(why) = statements.template.unsupported() {
            let splits = company.tickers.first().and_then(|t| tieout_data::market::splits(&store, t).ok());
            let restated = statements.clone().restated(splits.as_ref().map_or(&[], |x| &x.value));
            let book = Book::filings(&company, &restated).map_err(refuse)?;
            return Ok(Opened { subject: Subject::Filings(book, why.to_string()), company, statements, market: MarketInputs::default(), origin, plan: None });
        }
        let mut market = match company.tickers.first() {
            // Offline with nothing cached, the saved figures stand alone and need no list of failures.
            Some(t) if !(self.offline && !live && saved.is_some()) => MarketInputs::fetch(&store, t, company.sic),
            Some(_) => MarketInputs::default(),
            None => MarketInputs { problems: vec![format!("{} has no ticker, so it has no market price", company.name)], ..Default::default() },
        };
        if let Some(more) = ticker.as_deref().and_then(saved_market)
            && market.fill_from(more)
        {
            notes.push("Some or all market figures are the ones saved with the app on 23 Dec 2026. Each says so where it is used.".into());
        }
        market.problems.extend(notes);
        let subject = match CompanyModel::build(&company, &statements, &market, &Options { defaults, ..Default::default() }) {
            Ok(m) => Subject::Valued(m),
            Err(e) => Subject::Filings(Book::filings(&company, &statements.clone().restated(market.splits.as_ref().map_or(&[], |x| &x.value))).map_err(refuse)?, e.to_string()),
        };
        Ok(Opened { subject, company, statements, market, origin, plan: None })
    }
}

/// A workbook that was read back, and the model its changes were taken into.
pub struct Reopened {
    pub opened: Opened,
    pub model: CompanyModel,
    pub options: Options,
    pub returned: Returned,
    pub taken: Taken,
    /// Companies it uses that could not be read.
    pub failed: Vec<String>,
}

/// Whether what a person typed names a workbook and not a company.
pub fn is_workbook(query: &str) -> bool {
    Path::new(query).extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
}

impl Library {
    /// Reads a workbook back into a model of its company as it is now, with the same peers.
    pub fn reopen(&self, path: &Path) -> Result<Reopened, Failure> {
        let say = |e: String| Failure::Other(format!("{}: {e}", path.display()));
        let bytes = std::fs::read(path).map_err(|e| say(e.to_string()))?;
        let returned = Returned::read(&bytes).map_err(|e| say(e.to_string()))?;
        let opened = match self.load(&returned.ticker) {
            // The number is always enough to find it.
            Err(Failure::NeedsContact) => self.load(&returned.cik.to_string()),
            x => x,
        }?;
        if opened.company.cik != returned.cik {
            return Err(say(format!("it is about another company than {}: SEC number {}, not {}", returned.ticker, returned.cik, opened.company.cik)));
        }
        if let Subject::Filings(_, why) = &opened.subject {
            return Err(Failure::Other(format!("{}: {why}", opened.company.name)));
        }
        let mut names = returned.peers.clone();
        names.extend(returned.buys.iter().filter(|t| !returned.peers.contains(t)).cloned());
        let (found, failed) = self.parties(&names);
        let target = returned.buys.as_ref().and_then(|t| found.iter().find(|p| p.ticker == *t)).cloned();
        let peers = found.into_iter().filter(|p| returned.peers.contains(&p.ticker)).collect();
        // A workbook stays with the defaults it was written with, whatever was asked for.
        let options = Options { peers, target, defaults: returned.defaults, ..Default::default() };
        let model = CompanyModel::build(&opened.company, &opened.statements, &opened.market, &options).map_err(|e| Failure::Other(e.to_string()))?;
        let taken = model.take(&returned);
        Ok(Reopened { opened, model, options, returned, taken, failed })
    }
}

impl Source for Library {
    fn open(&self, query: &str) -> Result<Opened, Failure> {
        if !is_workbook(query) {
            return self.load(query);
        }
        let r = self.reopen(Path::new(query))?;
        let count = |n: usize, what: &str| if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") };
        let mut said = format!("{} read from {query}", count(r.taken.kept.len(), "change"));
        if !r.taken.refused.is_empty() {
            said += &format!("; {} not. To see why: tieout check {query}", r.taken.refused.len());
        }
        let plan = Plan { cases: r.taken.cases, live: r.taken.live, peers: r.options.peers, target: r.options.target, said };
        Ok(Opened { subject: Subject::Valued(r.model), plan: Some(plan), ..r.opened })
    }

    fn suggest(&self, company: &Company, revenue: f64) -> Vec<String> {
        // Peers are measured by the list's own year where possible, so that they stay the
        // same from one quarter to the next.
        let listed = index::firms().iter().find(|f| f.cik == company.cik).map(|f| f.revenue);
        index::peers(company.cik, company.sic, listed.unwrap_or(revenue / 1e6))
    }

    fn party(&self, ticker: &str) -> Result<Party, Failure> {
        // Several are read at once, so every failure names its company.
        self.brief(ticker).map_err(|e| match e {
            Failure::Other(e) if !e.contains(ticker) => Failure::Other(format!("{ticker}: {e}")),
            e => e,
        })
    }

    fn known(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = KNOWN.iter().map(|k| (k.0.to_string(), k.2.to_string())).collect();
        v.extend(index::firms().iter().filter(|f| !KNOWN.iter().any(|k| k.0 == f.ticker)).map(|f| (f.ticker.to_string(), f.name.to_string())));
        let have: std::collections::HashSet<String> = v.iter().map(|x| x.0.clone()).collect();
        // The full list, if it has been fetched before.
        let cache = Store::new(self.home.join("cache"), true, None);
        for (t, _, name) in self.tickers(&cache).unwrap_or_default() {
            if !have.contains(&t) {
                v.push((t, name));
            }
        }
        v
    }

    fn set_contact(&self, contact: &str) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let clean: String = contact.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).collect();
        if !clean.contains('@') {
            return Err("SEC asks for a name and an email address".into());
        }
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.home)?;
            // Readable by this user only.
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(self.home.join("contact.txt"))?;
            // An older file keeps its own permissions unless told otherwise.
            f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
            f.write_all(clean.trim().as_bytes())
        };
        write().map_err(|e| format!("The contact could not be saved: {e}"))?;
        *self.contact.write().unwrap() = Some(clean.trim().to_string());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str, offline: bool) -> Library {
        let home = std::env::temp_dir().join(format!("tieout-load-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        Library::new(home, offline)
    }
    fn why(r: Result<Opened, Failure>) -> String {
        match r {
            Err(Failure::Other(e)) => e,
            Err(Failure::NeedsContact) => "needs contact".into(),
            Ok(o) => panic!("opened {}", o.company.name),
        }
    }

    #[test]
    fn every_saved_company_opens_offline_with_a_value_and_dated_assumptions() {
        let l = library("saved", true);
        for (t, ..) in SAVED {
            let o = l.load(t).unwrap_or_else(|e| panic!("{t}: {}", match e { Failure::Other(e) => e, _ => "contact".into() }));
            let m = o.subject.valued().unwrap();
            let v = m.model.get(&m.start, m.keys.value);
            assert!(v.is_finite() && v > 0.0, "{t} {v}");
            assert!(m.warnings.iter().any(|w| w.contains("saved with the app")), "{:?}", m.warnings);
            for key in ["RiskFree", "Price"] {
                if let Some(c) = m.model.find(key) {
                    let note = &m.model.cell(c).note;
                    assert!(note.contains("2026") && note.contains("saved with the app"), "{t} {key}: {note}");
                }
            }
        }
        assert!(!l.home().exists(), "opening saved companies writes nothing");
    }

    #[test]
    fn saved_companies_have_saved_peers() {
        let l = library("peers", true);
        for (t, ..) in SAVED {
            let o = l.load(t).unwrap_or_else(|_| panic!("{t} did not open"));
            let m = o.subject.valued().unwrap();
            if m.is_bank() {
                assert!(l.suggest(&o.company, 1e11).is_empty(), "{t}");
                continue;
            }
            let revenue = m.model.get(&m.start, m.model.find("Revenue.LTM").unwrap());
            let found: Vec<Party> = l.suggest(&o.company, revenue).iter().filter_map(|p| l.party(p).ok()).collect();
            assert!(found.len() == 6, "{t} has {:?}", found.iter().map(|p| &p.ticker).collect::<Vec<_>>());
            assert!(found.iter().all(|p| p.saved && p.price.is_some()));
            assert!(found.iter().filter(|p| p.claims.is_some()).count() >= 3, "{t}");
            let spread = m.model.get(&m.start, m.model.find("TermSpread").unwrap());
            assert!(spread > 0.01 && spread < 0.1, "{t} {spread}");
        }
        let e = l.party("ZZZZ");
        assert!(matches!(e, Err(Failure::Other(e)) if e.contains("offline")));
        assert!(matches!(l.party("JPM"), Err(Failure::Other(e)) if e.contains("is a bank")));
    }

    #[test]
    fn unknown_companies_say_what_to_do() {
        let e = why(library("unknown", true).load("ZZZZ"));
        assert!(e.contains("offline") && e.contains("SEC ticker list"), "{e}");
        // Asked before anything is sent.
        assert_eq!(why(library("contact", false).load("ZZZZ")), "needs contact");
    }

    #[test]
    fn contact_is_private_and_can_be_deleted() {
        use std::os::unix::fs::PermissionsExt;
        let l = library("private", true);
        assert!(l.set_contact("no address").is_err());
        // Even over a file that others could read.
        std::fs::create_dir_all(l.home()).unwrap();
        std::fs::write(l.home().join("contact.txt"), "old").unwrap();
        std::fs::set_permissions(l.home().join("contact.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
        l.set_contact(" Jane Doe jane@example.com\r\nX-Injected: 1 ").unwrap();
        let path = l.home().join("contact.txt");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.starts_with("Jane Doe jane@example.com") && !saved.contains(['\r', '\n']), "{saved:?}");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(Library::new(l.home().into(), true).has_contact());
        l.forget_contact().unwrap();
        assert!(!path.exists() && !l.has_contact());
    }

    #[test]
    fn damaged_cache_falls_back_to_the_saved_copy() {
        let l = library("damaged", true);
        let url = "https://data.sec.gov/api/xbrl/companyfacts/CIK0000021344.json";
        l.store().put("SEC company facts", url, b"<html>Access denied</html>").unwrap();
        let o = l.load("KO").unwrap_or_else(|_| panic!("KO did not open"));
        assert!(o.origin.contains("saved with the app"), "{}", o.origin);
    }
}
