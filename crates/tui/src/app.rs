//! What is open, where the cursor is, and what each key does.

use std::path::PathBuf;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use tieout_data::market::MarketInputs;
use tieout_data::{Company, Statements};
use tieout_engine::{CellId, Kind, Unit};
use tieout_models::{Book, Case, CompanyModel, Grid, Hindcast, Party, Sheet, SheetId, Style as RowStyle, limits};

use crate::desk::Desk;
use crate::theme::{Depth, Theme};
use crate::{format, view};

/// Where companies come from. The app itself never touches the network.
pub trait Source: Send + Sync + 'static {
    /// Opens a company by ticker or SEC company number. Slow; called off the main thread.
    fn open(&self, query: &str) -> Result<Opened, Failure>;
    /// Companies to suggest: ticker and name.
    fn known(&self) -> Vec<(String, String)>;
    /// Tickers of companies to compare one with, given its revenue in dollars. Quick.
    fn suggest(&self, company: &Company, revenue: f64) -> Vec<String>;
    /// Another company in brief, for a comparison or a merger. As slow as opening it.
    fn party(&self, ticker: &str) -> Result<Party, Failure>;
    /// Stores how to introduce ourselves to SEC.
    fn set_contact(&self, contact: &str) -> Result<(), String>;
}

pub struct Opened {
    pub subject: Subject,
    pub company: Company,
    pub statements: Statements,
    /// What the model was built with, to build it again with other companies in it.
    pub market: MarketInputs,
    /// Where the data came from and how fresh it is, in words.
    pub origin: String,
    /// Cases to open with in place of the usual ones, if they were read from a workbook.
    pub plan: Option<Plan>,
}

/// The cases of a workbook, for the model they were taken into.
pub struct Plan {
    pub cases: Vec<Case>,
    pub live: usize,
    /// The companies already in the model.
    pub peers: Vec<Party>,
    pub target: Option<Party>,
    /// What came of reading it, in a few words.
    pub said: String,
}

pub enum Failure {
    /// SEC's ticker list needs a contact that has not been given.
    NeedsContact,
    Other(String),
}

/// What could be built for a company.
#[allow(clippy::large_enum_variant)]
pub enum Subject {
    Valued(CompanyModel),
    /// Filed figures only, with the reason there is no valuation.
    Filings(Book, String),
}

impl Subject {
    pub fn book(&self) -> &Book {
        match self {
            Subject::Valued(m) => &m.book,
            Subject::Filings(b, _) => b,
        }
    }
    pub fn valued(&self) -> Option<&CompanyModel> {
        match self {
            Subject::Valued(m) => Some(m),
            Subject::Filings(..) => None,
        }
    }
}

pub struct Settings {
    pub motion: bool,
    pub theme: Theme,
    pub export_dir: PathBuf,
}

impl Settings {
    /// No colour, no motion, files to the current folder.
    pub fn plain() -> Settings {
        Settings { motion: false, theme: Theme { depth: Depth::None }, export_dir: ".".into() }
    }
}

pub(crate) enum Mode {
    Normal,
    Edit(String),
    /// Text and the chosen suggestion.
    Command(String, usize),
    /// Choosing another company: text and the chosen suggestion.
    Pick(String, usize),
    /// The path walked so far, with the chosen input at each step.
    Trace(Vec<(CellId, usize)>),
    Help,
    Notes,
    Compare,
    /// The tables of the screen, each worked out once, and the first pair shown.
    Grids(Vec<(Grid, Vec<Vec<f64>>)>, usize),
    NameCase(String),
    /// Text, and the lookup to repeat once it is given.
    Contact(String, String),
}

pub(crate) enum Message {
    Info(String),
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(crate) struct Cursor {
    pub row: usize,
    pub col: usize,
    pub top: usize,
    pub left: usize,
}

#[derive(Clone)]
pub(crate) enum Action {
    Open(String),
    Screen(SheetId),
    Go(CellId),
    Case(usize),
    Export,
}

#[derive(Clone, Copy)]
pub(crate) enum Hit {
    Screen(SheetId),
    Cell(usize, usize),
}

/// Another company has been read, or could not be.
struct News {
    /// Which opened company asked for it.
    round: u64,
    ticker: String,
    target: bool,
    result: Result<Party, String>,
}

/// The other companies being read for the one that is open.
#[derive(Default)]
pub(crate) struct Search {
    /// Peers have been looked for.
    started: bool,
    /// Tickers in the order proposed, which is the order they are listed in.
    order: Vec<String>,
    pub waiting: Vec<String>,
    /// Chosen to be bought while it was still being read as a peer.
    wanted: Option<String>,
    pub failed: Vec<(String, String)>,
}

/// Companies read at the same time.
const READERS: usize = 3;

struct Loading {
    query: String,
    from: Receiver<Result<Opened, Failure>>,
}

pub struct App {
    source: Arc<dyn Source>,
    pub(crate) settings: Settings,
    pub(crate) desk: Option<Desk>,
    pub(crate) known: Vec<(String, String)>,
    pub(crate) sheet: SheetId,
    pub(crate) cursors: [Cursor; SHEETS.len()],
    pub(crate) mode: Mode,
    pub(crate) message: Option<Message>,
    loading: Option<Loading>,
    pub(crate) search: Search,
    news: (Sender<News>, Receiver<News>),
    /// Counts opened companies, so that news for an earlier one is dropped.
    round: Arc<AtomicU64>,
    glow: Option<(Instant, std::collections::HashSet<CellId>)>,
    pub(crate) hits: Vec<(Rect, Hit)>,
    /// Rows a page key moves, set by the last drawing.
    pub(crate) page: usize,
    /// The window is too small to show anything, set by the last drawing.
    pub(crate) hidden: bool,
    quit: bool,
    /// Past forecasts being checked, for the company with this number.
    checking: Option<(u64, Receiver<Result<Hindcast, String>>)>,
}

pub(crate) const GLOW: Duration = Duration::from_millis(180);
/// Every screen with the key that opens it.
pub(crate) const SHEETS: [(SheetId, char); 13] = [
    (SheetId::Filings, '1'),
    (SheetId::Forecast, '2'),
    (SheetId::Stub, 'S'),
    (SheetId::Capital, '3'),
    (SheetId::Value, '4'),
    (SheetId::Peers, '5'),
    (SheetId::Buyout, '6'),
    (SheetId::Merger, '7'),
    (SheetId::Range, '8'),
    (SheetId::Credit, '9'),
    (SheetId::Risk, '0'),
    (SheetId::Options, 'O'),
    (SheetId::Hindcast, 'H'),
];

pub(crate) fn place(id: SheetId) -> usize {
    SHEETS.iter().position(|s| s.0 == id).unwrap()
}

impl App {
    pub fn new(source: Arc<dyn Source>, settings: Settings) -> App {
        let known = source.known();
        App {
            source,
            settings,
            desk: None,
            known,
            sheet: SheetId::Value,
            cursors: Default::default(),
            mode: Mode::Normal,
            message: None,
            loading: None,
            search: Search::default(),
            news: mpsc::channel(),
            round: Arc::default(),
            glow: None,
            hits: vec![],
            page: 10,
            hidden: false,
            quit: false,
            checking: None,
        }
    }

    // --- Reading the state -----------------------------------------------------

    pub fn finished(&self) -> bool {
        self.quit
    }
    pub fn sheet(&self) -> SheetId {
        self.sheet
    }
    pub fn value_per_share(&self) -> Option<f64> {
        let d = self.desk.as_ref()?;
        Some(d.get(d.subject.valued()?.keys.value))
    }
    pub fn figure(&self, key: &str) -> Option<f64> {
        let d = self.desk.as_ref()?;
        Some(d.get(d.book().model.find(key)?))
    }
    pub fn selected_label(&self) -> Option<String> {
        let c = self.selected()?;
        Some(self.desk.as_ref()?.book().model.cell(c).label.clone())
    }
    pub(crate) fn is_loading(&self) -> Option<&str> {
        self.loading.as_ref().map(|l| l.query.as_str())
    }

    pub(crate) fn current(&self) -> Option<&Sheet> {
        self.desk.as_ref()?.book().sheets.iter().find(|s| s.id == self.sheet)
    }
    pub(crate) fn cursor(&self) -> Cursor {
        self.cursors[place(self.sheet)]
    }
    pub(crate) fn selected(&self) -> Option<CellId> {
        let (c, s) = (self.cursor(), self.current()?);
        let cells = &s.rows.get(c.row)?.cells;
        match (s.id, cells.len()) {
            (_, 1) => cells[0],
            // One bar is one thing: its middle, or for past prices the low.
            (SheetId::Range, 3) => cells[1].or(cells[0]),
            _ => *cells.get(c.col)?,
        }
    }

    /// How warm a changed figure still is, from 1 down to 0.
    pub(crate) fn heat(&self, c: CellId) -> f32 {
        match &self.glow {
            Some((t, set)) if set.contains(&c) => 1.0 - (t.elapsed().as_secs_f32() / GLOW.as_secs_f32()).min(1.0),
            _ => 0.0,
        }
    }
    /// True while something on screen is still moving.
    pub fn animating(&self) -> bool {
        self.glow.as_ref().is_some_and(|(t, _)| t.elapsed() < GLOW)
    }
    pub fn waiting(&self) -> bool {
        self.loading.is_some() || !self.search.waiting.is_empty() || self.checking.is_some()
    }

    // --- Opening companies -----------------------------------------------------

    /// Starts opening a company. The app stays usable meanwhile.
    pub fn open(&mut self, query: &str) {
        let (to, from) = mpsc::channel();
        let (source, q) = (self.source.clone(), query.to_string());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.open(&q)));
            // The app may have closed or moved on.
            let _ = to.send(r.unwrap_or_else(|_| Err(Failure::Other(format!("{q} could not be read: its data has an unexpected form")))));
        });
        self.loading = Some(Loading { query: query.to_string(), from });
        self.message = None;
    }

    /// Picks up a finished lookup. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        if let Some((_, from)) = &self.checking
            && let Ok(h) = from.try_recv()
        {
            self.learn(h);
            any = true;
        }
        while let Ok(n) = self.news.1.try_recv() {
            self.hear(n);
            any = true;
        }
        let Some(l) = &self.loading else { return any };
        match l.from.try_recv() {
            Ok(r) => self.arrive(r),
            Err(TryRecvError::Empty) => return any,
            Err(TryRecvError::Disconnected) => self.loading = None,
        }
        true
    }

    /// Waits for everything being read.
    pub fn finish_loading(&mut self) {
        while !self.search.waiting.is_empty() {
            match self.news.1.recv() {
                Ok(n) => self.hear(n),
                Err(_) => break,
            }
        }
        if let Some((_, from)) = &self.checking {
            let h = from.recv().unwrap_or_else(|_| Err("Its past reports could not be read".into()));
            self.learn(h);
        }
        if let Some(l) = &self.loading {
            match l.from.recv() {
                Ok(r) => self.arrive(r),
                Err(_) => self.loading = None,
            }
        }
    }

    fn arrive(&mut self, r: Result<Opened, Failure>) {
        let query = self.loading.take().map(|l| l.query).unwrap_or_default();
        match r {
            Ok(o) => {
                let said = o.plan.as_ref().map(|p| p.said.clone());
                let d = Desk::new(o);
                self.round.fetch_add(1, Ordering::Relaxed);
                // A workbook brings its own peers, so none are looked for.
                self.search = Search { started: !d.peers.is_empty() || d.target.is_some(), order: d.peers.iter().map(|p| p.ticker.clone()).collect(), ..Search::default() };
                self.message = match &d.subject {
                    Subject::Filings(_, why) => Some(Message::Info(why.clone())),
                    Subject::Valued(_) => said.map(Message::Info),
                };
                self.sheet = if d.subject.valued().is_some() { SheetId::Value } else { SheetId::Filings };
                for s in &d.book().sheets {
                    self.cursors[place(s.id)] = first_place(s, &d);
                }
                self.desk = Some(d);
                self.glow = None;
                self.mode = Mode::Normal;
            }
            Err(Failure::NeedsContact) => self.mode = Mode::Contact(String::new(), query),
            Err(Failure::Other(e)) => self.message = Some(Message::Error(e)),
        }
    }

    // --- Other companies -------------------------------------------------------------

    /// Starts checking past forecasts the first time that screen is open. It takes a
    /// moment, because it builds a model for every annual report.
    fn look_back(&mut self) {
        let round = self.round.load(Ordering::Relaxed);
        let Some(d) = self.desk.as_ref().filter(|d| self.sheet == SheetId::Hindcast && d.past().is_none()) else { return };
        if self.checking.as_ref().is_some_and(|c| c.0 == round) {
            return;
        }
        let (to, from) = mpsc::channel();
        let company = d.company.clone();
        let defaults = d.subject.valued().map_or_else(Default::default, |m| m.defaults);
        std::thread::spawn(move || {
            let h = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Hindcast::with(&company, defaults)));
            let _ = to.send(h.unwrap_or_else(|_| Err("Its past reports have an unexpected form".into())));
        });
        self.checking = Some((round, from));
    }

    fn learn(&mut self, h: Result<Hindcast, String>) {
        let round = self.checking.take().map(|c| c.0);
        if round != Some(self.round.load(Ordering::Relaxed)) {
            return;
        }
        if let Some(d) = &mut self.desk {
            // Start on the newest report whose five years are all known.
            let at = h.as_ref().map_or(0, |h| h.vintages.iter().rposition(|v| v.points.len() == 5).unwrap_or(0));
            self.cursors[place(SheetId::Hindcast)].row = at;
            d.set_past(h);
        }
    }

    /// Finds what a screen needs the first time it is open.
    fn look_around(&mut self) {
        self.look_back();
        if self.search.started || !matches!(self.sheet, SheetId::Peers | SheetId::Merger | SheetId::Range) {
            return;
        }
        let Some(d) = self.desk.as_ref().filter(|d| d.subject.valued().is_some()) else { return };
        self.search.started = true;
        let m = &d.book().model;
        let revenue = ["Revenue.LTM".to_string(), format!("Revenue.{}", d.book().last_actual)].iter().find_map(|k| m.find(k)).map_or(f64::NAN, |c| d.get(c));
        let found = self.source.suggest(&d.company, revenue);
        self.search.order = found.clone();
        self.read(found.into_iter().map(|t| (t, false)).collect());
    }

    /// Reads other companies off the main thread, a few at a time.
    fn read(&mut self, list: Vec<(String, bool)>) {
        self.search.failed.retain(|f| !list.iter().any(|l| l.0 == f.0));
        self.search.waiting.extend(list.iter().map(|l| l.0.clone()));
        let round = self.round.load(Ordering::Relaxed);
        let n = list.len().min(READERS);
        let list = Arc::new(Mutex::new(VecDeque::from(list)));
        for _ in 0..n {
            let (list, source, to, now) = (list.clone(), self.source.clone(), self.news.0.clone(), self.round.clone());
            std::thread::spawn(move || {
                while now.load(Ordering::Relaxed) == round {
                    let Some((ticker, target)) = list.lock().unwrap().pop_front() else { break };
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.party(&ticker)));
                    let result = match r {
                        Ok(Ok(p)) => Ok(p),
                        Ok(Err(Failure::Other(e))) => Err(e),
                        Ok(Err(Failure::NeedsContact)) => Err(format!("{ticker} is not in the list that ships with the app. Open it with / once, and give the contact SEC asks for")),
                        Err(_) => Err(format!("{ticker} could not be read: its data has an unexpected form")),
                    };
                    let _ = to.send(News { round, ticker, target, result });
                }
            });
        }
    }

    fn hear(&mut self, n: News) {
        if n.round != self.round.load(Ordering::Relaxed) {
            return;
        }
        if let Some(i) = self.search.waiting.iter().position(|t| *t == n.ticker) {
            self.search.waiting.remove(i);
        }
        let Some(d) = &self.desk else { return };
        let (mut peers, mut target) = (d.peers.clone(), d.target.clone());
        let wanted = self.search.wanted.as_ref() == Some(&n.ticker);
        if wanted {
            self.search.wanted = None;
        }
        match n.result {
            Ok(p) if n.target => target = Some(p),
            Ok(p) => {
                if wanted {
                    target = Some(p.clone());
                }
                peers.retain(|x| x.ticker != p.ticker);
                peers.push(p);
                let place = |t: &str| self.search.order.iter().position(|x| x == t).unwrap_or(usize::MAX);
                peers.sort_by_key(|p| place(&p.ticker));
            }
            Err(e) => {
                self.search.failed.push((n.ticker, e.clone()));
                if n.target || wanted {
                    self.message = Some(Message::Error(e));
                }
            }
        }
        // To start with, the merger buys the largest peer that is smaller than the company.
        if target.is_none() && self.search.waiting.is_empty() {
            let cap = |p: &Party| p.price.zip(p.basic).map(|(a, b)| a * b);
            let own = d.book().model.find("MarketCap").map_or(f64::NAN, |c| d.get(c));
            let smaller = peers.iter().filter(|p| cap(p).is_some_and(|c| c < own));
            target = smaller.max_by(|a, b| cap(a).unwrap().total_cmp(&cap(b).unwrap())).cloned();
        }
        self.rebuild(peers, target);
    }

    /// Puts other companies in the model and keeps every cursor on the figure it was on.
    fn rebuild(&mut self, peers: Vec<Party>, target: Option<Party>) {
        let Some(d) = &mut self.desk else { return };
        let key = |d: &Desk, c: CellId| d.book().model.cell(c).key.clone();
        // The figure under each cursor or, on an empty cell, another one of its row.
        let at: Vec<Option<(String, bool)>> = SHEETS
            .iter()
            .map(|(id, _)| {
                let s = d.book().sheets.iter().find(|s| s.id == *id)?;
                let c = self.cursors[place(*id)];
                let cells = &s.rows.get(c.row)?.cells;
                let here = cells.get(c.col).or(cells.first()).copied().flatten();
                let any = || cells.iter().rev().copied().flatten().next();
                Some((key(d, here.or_else(any)?), here.is_some()))
            })
            .collect();
        let path: Option<Vec<(String, usize)>> = match &self.mode {
            Mode::Trace(p) => Some(p.iter().map(|x| (key(d, x.0), x.1)).collect()),
            _ => None,
        };
        if let Err(e) = d.rebuild(peers, target) {
            self.message = Some(Message::Error(e));
            return;
        }
        let m = &d.book().model;
        if let Some(path) = path {
            let same: Option<Vec<_>> = path.into_iter().map(|(k, i)| Some((m.find(&k)?, i))).collect();
            self.mode = same.map_or(Mode::Normal, Mode::Trace);
        }
        for s in d.book().sheets.iter().filter(|s| s.id != SheetId::Hindcast) {
            let cur = &mut self.cursors[place(s.id)];
            let (cell, exact) = at[place(s.id)].as_ref().map_or((None, false), |(k, exact)| (m.find(k), *exact));
            let found = cell.and_then(|c| s.rows.iter().enumerate().find_map(|(r, row)| Some((r, row.cells.iter().position(|x| *x == Some(c))?))));
            match found {
                Some((r, _)) if s.rows[r].cells.len() == 1 || !exact => cur.row = r,
                Some((r, col)) => (cur.row, cur.col) = (r, col),
                None => *cur = first_place(s, d),
            }
        }
        self.glow = None;
    }

    /// The peer whose row the cursor is on.
    fn peer_here(&self) -> Option<String> {
        let row = self.current().filter(|s| s.id == SheetId::Peers)?.rows.get(self.cursor().row)?;
        let ticker = row.label.split(' ').next()?;
        self.desk.as_ref()?.peers.iter().find(|p| p.ticker == ticker && row.style != RowStyle::Heading).map(|p| p.ticker.clone())
    }

    fn drop_peer(&mut self) {
        let Some(t) = self.peer_here() else {
            self.message = Some(Message::Info("Put the cursor on a peer to drop it".into()));
            return;
        };
        let d = self.desk.as_ref().unwrap();
        let (peers, target) = (d.peers.iter().filter(|p| p.ticker != t).cloned().collect(), d.target.clone());
        let row = self.cursor().row;
        self.rebuild(peers, target);
        // Stay in place, so that several can be dropped in a row.
        self.cursors[place(SheetId::Peers)].row = row;
        self.step_row(0);
        self.message = Some(Message::Info(format!("{t} dropped. Press a to add it back")));
    }

    /// Adds a peer or, on the merger screen, chooses the company to buy.
    fn choose(&mut self, ticker: &str) {
        let target = self.sheet == SheetId::Merger;
        let Some(d) = &self.desk else { return };
        if target && self.search.waiting.iter().any(|t| t == ticker) {
            self.search.wanted = Some(ticker.into());
            self.message = Some(Message::Info(format!("Buying {ticker} as soon as it has been read")));
            return;
        }
        let why = match () {
            _ if d.book().ticker == ticker => Some(format!("{ticker} is the company that is open")),
            _ if self.search.waiting.iter().any(|t| t == ticker) => Some(format!("{ticker} is already being read")),
            _ if !target && d.peers.iter().any(|p| p.ticker == ticker) => Some(format!("{ticker} is already here")),
            _ => None,
        };
        if let Some(why) = why {
            self.message = Some(Message::Info(why));
            return;
        }
        if target && let Some(p) = d.peers.iter().find(|p| p.ticker == ticker).cloned() {
            let peers = d.peers.clone();
            self.rebuild(peers, Some(p));
            return;
        }
        if !target && !self.search.order.iter().any(|t| t == ticker) {
            self.search.order.push(ticker.into());
        }
        self.read(vec![(ticker.into(), target)]);
    }

    /// Companies that match, best first.
    pub(crate) fn companies(&self, text: &str) -> Vec<(String, String)> {
        self.suggestions(text)
            .into_iter()
            .filter_map(|(s, a)| match a {
                Action::Open(t) => Some((s, t)),
                _ => None,
            })
            .collect()
    }

    // --- Moving ------------------------------------------------------------------

    /// The company bought on the merger screen.
    pub fn target(&self) -> Option<&str> {
        self.desk.as_ref()?.target.as_ref().map(|t| t.ticker.as_str())
    }

    /// Puts the cursor on a cell by its key, changing screen if it has to.
    pub fn select(&mut self, key: &str) -> bool {
        let Some(c) = self.desk.as_ref().and_then(|d| d.book().model.find(key)) else { return false };
        let found = self.go(c);
        self.look_around();
        found
    }

    fn go(&mut self, c: CellId) -> bool {
        let Some(d) = &self.desk else { return false };
        let sheets = &d.book().sheets;
        let here = sheets.iter().filter(|s| s.id == self.sheet);
        for s in here.chain(sheets.iter()) {
            for (r, row) in s.rows.iter().enumerate() {
                if let Some(col) = row.cells.iter().position(|x| *x == Some(c)) {
                    self.sheet = s.id;
                    let cur = &mut self.cursors[place(s.id)];
                    (cur.row, cur.col) = (r, col);
                    return true;
                }
            }
        }
        false
    }

    fn step_row(&mut self, by: isize) {
        if let (SheetId::Hindcast, Some(Ok(h))) = (self.sheet, self.desk.as_ref().and_then(|d| d.past())) {
            let c = &mut self.cursors[place(SheetId::Hindcast)];
            c.row = (c.row as isize).saturating_add(by).clamp(0, h.vintages.len() as isize - 1) as usize;
            return;
        }
        let Some(s) = self.current() else { return };
        let stops: Vec<usize> = (0..s.rows.len()).filter(|&r| s.rows[r].style != RowStyle::Heading).collect();
        if stops.is_empty() {
            return;
        }
        let now = stops.partition_point(|&r| r < self.cursor().row) as isize;
        let to = (now + by).clamp(0, stops.len() as isize - 1);
        self.cursors[place(self.sheet)].row = stops[to as usize];
    }

    fn step_col(&mut self, by: isize) {
        if self.sheet == SheetId::Hindcast {
            return self.step_row(by);
        }
        let Some(s) = self.current() else { return };
        // On Peers each part has its own columns.
        let here = s.rows.get(self.cursor().row).map_or(0, |r| r.cells.len());
        let n = if s.id == SheetId::Peers && here > 1 { here } else { s.columns.len().max(1) } as isize;
        let c = &mut self.cursors[place(self.sheet)].col;
        *c = (*c as isize + by).clamp(0, n - 1) as usize;
    }

    fn next_section(&mut self, back: bool) {
        let Some(s) = self.current() else { return };
        let starts: Vec<usize> = (0..s.rows.len()).filter(|&r| s.rows[r].style == RowStyle::Heading).map(|r| r + 1).collect();
        let row = self.cursor().row;
        let to = if back {
            let here = starts.iter().rev().find(|&&r| r <= row).copied().unwrap_or(0);
            starts.iter().rev().find(|&&r| r < here).or(starts.last())
        } else {
            starts.iter().find(|&&r| r > row).or(starts.first())
        };
        if let Some(&to) = to {
            self.cursors[place(self.sheet)].row = to;
        }
    }

    pub(crate) fn is_table(&self) -> bool {
        self.current().is_some_and(|s| self.cursor().row >= s.terms)
    }

    // --- Editing -----------------------------------------------------------------

    fn warm(&mut self, changed: Vec<CellId>) {
        if self.settings.motion {
            self.glow = Some((Instant::now(), changed.into_iter().collect()));
        }
    }

    /// The selected assumption, or a message saying why it cannot be changed.
    fn editable(&mut self) -> Option<CellId> {
        let c = self.selected();
        let book = self.desk.as_ref().map(|d| d.book());
        let kind = c.and_then(|c| Some(book?.model.cell(c).kind));
        let filed = c.is_some_and(|c| book.is_some_and(|b| b.is_filed(c)));
        let why = match kind {
            Some(Kind::Input) => return c,
            Some(Kind::Filed) if !filed => "That is fixed. Change an assumption, shown in teal, instead",
            Some(Kind::Filed) => "That is a filed figure. Change an assumption, shown in teal, instead",
            Some(Kind::Formula) => "That is calculated. Press Enter to see what it is made of",
            None => "There is no figure here",
        };
        self.message = Some(Message::Info(why.into()));
        None
    }

    fn edit(&mut self, edits: Vec<(CellId, f64)>) {
        if let Some(d) = &mut self.desk {
            let changed = d.edit(&edits);
            self.warm(changed);
        }
    }

    fn nudge(&mut self, by: f64) {
        let Some(c) = self.editable() else { return };
        let d = self.desk.as_ref().unwrap();
        let (x, unit) = (d.get(c), d.book().model.cell(c).unit);
        if x.is_nan() {
            self.message = Some(Message::Info("No source gave this figure. Press e to type it".into()));
            return;
        }
        let to = x + by * format::step(unit, x);
        let to = if unit == Unit::Switch { to.clamp(0.0, 1.0) } else { to };
        let (lo, hi) = limits(d.book().model.cell(c));
        let to = if (lo..=hi).contains(&x) { to.clamp(lo, hi) } else { to };
        // Keep steps free of floating-point crumbs.
        let to = if to.abs() < 1e6 { (to * 1e10).round() / 1e10 } else { to.round() };
        self.edit(vec![(c, to)]);
    }

    fn commit(&mut self, text: &str) {
        let Some(c) = self.editable() else {
            self.mode = Mode::Normal;
            return;
        };
        let unit = self.desk.as_ref().unwrap().book().model.cell(c).unit;
        let (lo, hi) = limits(self.desk.as_ref().unwrap().book().model.cell(c));
        match format::parse(unit, text) {
            Ok(x) if !(lo..=hi).contains(&x) => {
                let say = |x| format::alone(unit, x);
                let words = match (lo <= -1e15, hi >= 1e15) {
                    (false, true) => format!("This cannot be below {}", say(lo)),
                    _ => format!("This goes from {} to {}", say(lo), say(hi)),
                };
                self.message = Some(Message::Error(words));
            }
            Ok(x) => {
                self.mode = Mode::Normal;
                self.edit(vec![(c, x)]);
            }
            Err(e) => self.message = Some(Message::Error(e)),
        }
    }

    fn fill_right(&mut self) {
        let Some(c) = self.editable() else { return };
        let (d, at) = (self.desk.as_ref().unwrap(), self.cursor());
        let x = d.get(c);
        let row = &self.current().unwrap().rows[at.row];
        let later = if row.cells.len() == 1 { &[][..] } else { &row.cells[at.col + 1..] };
        let edits: Vec<_> = later.iter().flatten().filter(|&&c| d.is_input(c)).map(|&c| (c, x)).collect();
        if edits.is_empty() {
            self.message = Some(Message::Info("There are no later years to fill".into()));
        } else {
            self.edit(edits);
        }
    }

    fn reset(&mut self) {
        let Some(c) = self.editable() else { return };
        let b = self.desk.as_ref().unwrap().book();
        let x = b.model.get(&b.start, c);
        self.edit(vec![(c, x)]);
    }

    fn turn_back(&mut self, redo: bool) {
        let Some(d) = &mut self.desk else { return };
        match if redo { d.redo() } else { d.undo() } {
            Some(changed) => self.warm(changed),
            None => self.message = Some(Message::Info(if redo { "Nothing to redo" } else { "Nothing to undo" }.into())),
        }
    }

    /// Opens the tables of this screen: the model run again for every cell.
    fn grids(&mut self) {
        let Some((d, m)) = self.desk.as_ref().and_then(|d| Some((d, d.subject.valued()?))) else { return };
        let all: Vec<_> = m.grids().into_iter().filter(|g| g.sheet == self.sheet).map(|g| (g.clone(), m.table(d.state(), &g))).collect();
        if all.is_empty() {
            self.message = Some(Message::Info("Value, LBO and Merger have tables across two assumptions".into()));
        } else {
            self.mode = Mode::Grids(all, 0);
        }
    }

    fn export(&mut self) {
        let Some(d) = &self.desk else { return };
        let Some(m) = d.subject.valued() else {
            self.message = Some(Message::Info("There is no model to export for this company".into()));
            return;
        };
        let stem = format!("{}-{}", d.book().ticker.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), m.price_date);
        let result = m.workbook(&d.cases, d.active).map_err(|e| e.to_string()).and_then(|bytes| {
            use std::io::Write;
            for n in 1..1000 {
                let name = if n == 1 { format!("{stem}.xlsx") } else { format!("{stem} ({n}).xlsx") };
                let path = self.settings.export_dir.join(name);
                match std::fs::File::create_new(&path) {
                    Ok(mut f) => return f.write_all(&bytes).map(|_| path).map_err(|e| e.to_string()),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(format!("{} could not be written: {e}", path.display())),
                }
            }
            Err("too many files with that name".into())
        });
        self.message = Some(match result {
            Ok(p) => Message::Info(format!("Saved {}", p.display())),
            Err(e) => Message::Error(e),
        });
    }

    // --- The command bar -----------------------------------------------------------

    /// What a command could mean, best guess first.
    pub(crate) fn suggestions(&self, text: &str) -> Vec<(String, Action)> {
        let t = text.trim().to_lowercase();
        let mut out: Vec<(u8, String, Action)> = vec![];
        let rank = |s: &str| {
            let s = s.to_lowercase();
            match () {
                _ if s == t => Some(0),
                _ if s.starts_with(&t) => Some(2),
                _ if s.contains(&t) => Some(4),
                _ => None,
            }
        };
        for (ticker, name) in &self.known {
            let r = match (rank(ticker), rank(name)) {
                (Some(0), _) => Some(0),
                (a, b) => a.or(b).map(|r| r + 1),
            };
            if let Some(r) = r {
                out.push((r, format!("{ticker}  {name}"), Action::Open(ticker.clone())));
            }
        }
        if let (Some(d), false) = (&self.desk, t.is_empty()) {
            let b = d.book();
            for s in &b.sheets {
                if let Some(r) = rank(s.title) {
                    out.push((r, format!("{} screen", s.title), Action::Screen(s.id)));
                }
            }
            for (i, c) in d.cases.iter().enumerate() {
                if let Some(r) = rank(&c.name) {
                    out.push((r, format!("{} case", c.name), Action::Case(i)));
                }
            }
            if let Some(r) = rank("export") {
                out.push((r, "Export to Excel".into(), Action::Export));
            }
            let here = b.sheets.iter().filter(|s| s.id == self.sheet);
            let other = b.sheets.iter().filter(|s| s.id != self.sheet);
            for (away, s) in here.map(|s| (0, s)).chain(other.map(|s| (1, s))) {
                for row in s.rows.iter().filter(|r| r.style != RowStyle::Heading) {
                    let Some(r) = rank(&row.label) else { continue };
                    // In a table, the last reported year or the first forecast year.
                    let want = if s.id == SheetId::Forecast { s.actual } else { s.columns.iter().position(|c| *c == b.last_actual).unwrap_or(0) };
                    if let Some(c) = row.cells.get(want).copied().flatten().or(row.cells.iter().flatten().next().copied()) {
                        out.push((r + 1 + away, format!("{}, {}", row.label, s.title), Action::Go(c)));
                    }
                }
            }
        }
        out.sort_by_key(|x| x.0);
        let ticker = !t.is_empty() && t.len() <= 10 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if ticker && !out.iter().any(|x| matches!(&x.2, Action::Open(q) if q.eq_ignore_ascii_case(&t))) {
            let q = t.to_uppercase();
            out.push((9, format!("Look up {q} at SEC"), Action::Open(q)));
        }
        out.into_iter().map(|(_, s, a)| (s, a)).collect()
    }

    fn act(&mut self, a: Action) {
        self.mode = Mode::Normal;
        match a {
            Action::Open(q) => self.open(&q),
            Action::Screen(s) => self.sheet = s,
            Action::Go(c) => {
                self.go(c);
            }
            Action::Case(i) => {
                if let Some(d) = &mut self.desk {
                    while d.active != i {
                        d.next_case();
                    }
                }
            }
            Action::Export => self.export(),
        }
    }

    // --- Keys ------------------------------------------------------------------------

    pub fn on_key(&mut self, k: KeyEvent) {
        self.press(k);
        self.look_around();
    }

    fn press(&mut self, k: KeyEvent) {
        if k.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.hidden {
            // Nothing else is on screen, so nothing else may change.
            self.quit |= k.code == KeyCode::Char('q');
            return;
        }
        self.message = None;
        let mode = std::mem::replace(&mut self.mode, Mode::Normal);
        match mode {
            Mode::Normal => self.on_normal(k, ctrl),
            Mode::Edit(t) => self.on_text(k, t, Mode::Edit, |a, t| a.commit(&t)),
            Mode::NameCase(t) => self.on_text(k, t, Mode::NameCase, |a, t| {
                let t = t.trim();
                if let (Some(d), false) = (&mut a.desk, t.is_empty()) {
                    d.add_case(t);
                    a.message = Some(Message::Info(format!("{t} starts as a copy. Changes you make now belong to it alone")));
                }
            }),
            Mode::Contact(t, query) => {
                let q = query.clone();
                self.on_text(k, t, |t| Mode::Contact(t, query), |a, t| {
                    if !t.contains('@') {
                        a.message = Some(Message::Error("SEC asks for a name and an email address".into()));
                        a.mode = Mode::Contact(t, q);
                        return;
                    }
                    match a.source.set_contact(t.trim()) {
                        Ok(()) => a.open(&q),
                        Err(e) => a.message = Some(Message::Error(e)),
                    }
                });
            }
            Mode::Command(t, i) => self.on_command(k, t, i),
            Mode::Pick(t, i) => self.on_pick(k, t, i),
            Mode::Trace(path) => self.on_trace(k, path),
            Mode::Grids(all, at) => {
                // On to the next pair where the window is too low for all of them. Any other key closes them.
                let pairs = all.len().div_ceil(2);
                match k.code {
                    KeyCode::Char('g') | KeyCode::Down => self.mode = Mode::Grids(all, (at + 1) % pairs),
                    KeyCode::Up => self.mode = Mode::Grids(all, (at + pairs - 1) % pairs),
                    _ => {}
                }
            }
            Mode::Help | Mode::Notes | Mode::Compare => {
                // Any key closes these, and `c` still changes case while comparing.
                if matches!((&mode, k.code), (Mode::Compare, KeyCode::Char('c'))) {
                    self.on_normal(k, ctrl);
                    self.mode = Mode::Compare;
                }
            }
        }
    }

    /// Text entry: typing, deleting, Esc to leave, Enter to finish.
    fn on_text(&mut self, k: KeyEvent, mut t: String, back: impl FnOnce(String) -> Mode, done: impl FnOnce(&mut Self, String)) {
        match k.code {
            KeyCode::Esc => return,
            KeyCode::Enter => {
                let kept = t.clone();
                done(self, t);
                // A rejected entry stays open for correction.
                if matches!(self.message, Some(Message::Error(_))) && matches!(self.mode, Mode::Normal) {
                    self.mode = back(kept);
                }
                return;
            }
            KeyCode::Backspace => {
                t.pop();
            }
            KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => t.clear(),
            KeyCode::Char(c) if t.chars().count() < 200 => t.push(c),
            _ => {}
        }
        self.mode = back(t);
    }

    pub fn on_paste(&mut self, text: &str) {
        if self.hidden {
            return;
        }
        let clean = text.chars().filter(|c| !c.is_control()).take(200);
        match &mut self.mode {
            Mode::Edit(t) | Mode::NameCase(t) | Mode::Contact(t, _) | Mode::Command(t, _) | Mode::Pick(t, _) => t.extend(clean),
            _ => {}
        }
    }

    fn on_command(&mut self, k: KeyEvent, t: String, i: usize) {
        let n = self.suggestions(&t).len();
        match k.code {
            KeyCode::Down | KeyCode::Tab => self.mode = Mode::Command(t, if n == 0 { 0 } else { (i + 1) % n }),
            KeyCode::Up | KeyCode::BackTab => self.mode = Mode::Command(t, if n == 0 { 0 } else { (i + n - 1) % n }),
            _ => self.on_text(k, t, |t| Mode::Command(t, 0), |a, t| {
                match a.suggestions(&t).into_iter().nth(i) {
                    Some((_, action)) => a.act(action),
                    None if t.trim().is_empty() => {}
                    None => a.message = Some(Message::Error(format!("Nothing here is called “{}”", t.trim()))),
                }
            }),
        }
    }

    fn on_pick(&mut self, k: KeyEvent, t: String, i: usize) {
        let n = self.companies(&t).len().max(1);
        match k.code {
            KeyCode::Down | KeyCode::Tab => self.mode = Mode::Pick(t, (i + 1) % n),
            KeyCode::Up | KeyCode::BackTab => self.mode = Mode::Pick(t, (i + n - 1) % n),
            _ => self.on_text(k, t, |t| Mode::Pick(t, 0), |a, t| {
                if let Some((_, ticker)) = a.companies(&t).into_iter().nth(i).filter(|_| !t.trim().is_empty()) {
                    a.choose(&ticker);
                }
            }),
        }
    }

    fn on_trace(&mut self, k: KeyEvent, mut path: Vec<(CellId, usize)>) {
        let Some(d) = &self.desk else { return };
        let Some((cell, at)) = path.last().copied() else { return };
        let from = d.book().model.precedents(cell);
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => return,
            KeyCode::Up | KeyCode::Char('k') => path.last_mut().unwrap().1 = at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => path.last_mut().unwrap().1 = (at + 1).min(from.len().saturating_sub(1)),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some(&c) = from.get(at) {
                    path.push((c, 0));
                }
            }
            KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                path.pop();
                if path.is_empty() {
                    return;
                }
            }
            KeyCode::Char('g') => {
                if self.go(cell) {
                    return;
                }
                self.message = Some(Message::Info("That figure is not on any screen".into()));
            }
            KeyCode::Char('o') => {
                let fact = d.book().sources.get(&cell).and_then(|s| s.facts.first());
                self.message = Some(match fact {
                    None => Message::Info("Only filed figures have a filing to open".into()),
                    Some(f) => {
                        let url = d.company.filing_url(&f.accn);
                        match std::process::Command::new("open").arg(&url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
                            Ok(_) => Message::Info(format!("Opened {url}")),
                            Err(_) => Message::Info(url),
                        }
                    }
                });
            }
            _ => {}
        }
        self.mode = Mode::Trace(path);
    }

    fn on_normal(&mut self, k: KeyEvent, ctrl: bool) {
        use KeyCode::*;
        match k.code {
            Char('q') if self.desk.is_some() => self.quit = true,
            Char('/') => self.mode = Mode::Command(String::new(), 0),
            Char('?') => self.mode = Mode::Help,
            Enter if self.desk.is_none() => self.mode = Mode::Command(String::new(), 0),
            _ if self.desk.is_none() => {
                // On the opening screen, typing a letter starts a lookup.
                if let Char(c) = k.code
                    && c.is_ascii_alphanumeric()
                    && !ctrl
                {
                    self.mode = Mode::Command(c.to_string(), 0);
                }
            }
            Char('r') if ctrl => self.turn_back(true),
            Char(c) if SHEETS.iter().any(|s| s.1 == c) => {
                let id = SHEETS.iter().find(|s| s.1 == c).unwrap().0;
                if self.desk.as_ref().unwrap().book().sheets.iter().any(|s| s.id == id) {
                    self.sheet = id;
                }
            }
            Char(c @ ('[' | ']')) => {
                let all: Vec<SheetId> = self.desk.as_ref().unwrap().book().sheets.iter().map(|s| s.id).collect();
                let at = all.iter().position(|s| *s == self.sheet).unwrap_or(0);
                self.sheet = all[(at + if c == ']' { 1 } else { all.len() - 1 }) % all.len()];
            }
            Up | Char('k') => self.step_row(-1),
            Down | Char('j') => self.step_row(1),
            PageUp => self.step_row(-(self.page as isize)),
            PageDown => self.step_row(self.page as isize),
            Home => self.step_row(isize::MIN / 2),
            End => self.step_row(isize::MAX / 2),
            Tab => self.next_section(false),
            BackTab => self.next_section(true),
            Left | Right | Char('h' | 'l') => {
                let sign = if matches!(k.code, Left | Char('h')) { -1 } else { 1 };
                if self.is_table() {
                    self.step_col(sign);
                } else {
                    let big = if k.modifiers.contains(KeyModifiers::SHIFT) { 4.0 } else { 1.0 };
                    self.nudge(sign as f64 * big);
                }
            }
            Char('-') => self.nudge(-1.0),
            Char('+' | '=') => self.nudge(1.0),
            Char('_') => self.nudge(-4.0),
            Char('e') => {
                if self.editable().is_some() {
                    self.mode = Mode::Edit(String::new());
                }
            }
            Char('f') => self.fill_right(),
            Char('r') => self.reset(),
            Char('u') => self.turn_back(false),
            Char('U') => self.turn_back(true),
            Char('c') => {
                if let Some(d) = &mut self.desk
                    && d.cases.len() > 1
                {
                    d.next_case();
                }
            }
            Char('n') if self.desk.as_ref().unwrap().subject.valued().is_some() => self.mode = Mode::NameCase(String::new()),
            Char('v') if self.desk.as_ref().unwrap().subject.valued().is_some() => self.mode = Mode::Compare,
            Char('g') => self.grids(),
            Char('a') => match self.sheet {
                SheetId::Peers | SheetId::Merger => self.mode = Mode::Pick(String::new(), 0),
                _ => self.message = Some(Message::Info("On Peers, a adds a company. On Merger, it chooses the one to buy".into())),
            },
            Char('d') if self.sheet == SheetId::Peers => self.drop_peer(),
            Char('i') => self.mode = Mode::Notes,
            Char('x') => self.export(),
            Enter => {
                if let Some(c) = self.selected() {
                    self.mode = Mode::Trace(vec![(c, 0)]);
                }
            }
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, e: MouseEvent) {
        self.point(e);
        self.look_around();
    }

    fn point(&mut self, e: MouseEvent) {
        if self.hidden || !matches!(self.mode, Mode::Normal) {
            return;
        }
        match e.kind {
            MouseEventKind::ScrollDown => self.step_row(1),
            MouseEventKind::ScrollUp => self.step_row(-1),
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(e.column, e.row);
                match self.hits.iter().rev().find(|(r, _)| r.contains(at)).map(|h| h.1) {
                    Some(Hit::Screen(s)) => self.sheet = s,
                    Some(Hit::Cell(row, col)) => {
                        let c = &mut self.cursors[place(self.sheet)];
                        // A second click on the same figure opens it.
                        if (c.row, c.col) == (row, col) {
                            if let Some(id) = self.selected() {
                                self.mode = Mode::Trace(vec![(id, 0)]);
                            }
                        } else {
                            (c.row, c.col) = (row, col);
                        }
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    pub fn draw(&mut self, f: &mut Frame) {
        view::draw(self, f);
    }
}

/// Where the cursor starts: the first assumption, or the last reported year.
fn first_place(s: &Sheet, d: &Desk) -> Cursor {
    let col = match s.id {
        SheetId::Filings => s.columns.iter().position(|c| *c == d.book().last_actual).unwrap_or(0),
        SheetId::Forecast | SheetId::Stub => s.actual,
        SheetId::Buyout => 1,
        _ => 0,
    };
    let is_input = |r: &tieout_models::Row| r.cells.get(if r.cells.len() == 1 { 0 } else { col }).copied().flatten().is_some_and(|c| d.is_input(c));
    // Peers is there to be read, and its first input is far down.
    let typed = s.rows.iter().position(is_input).filter(|_| s.id != SheetId::Peers);
    let row = typed.or(s.rows.iter().position(|r| r.style != RowStyle::Heading)).unwrap_or(0);
    Cursor { row, col, top: 0, left: 0 }
}
