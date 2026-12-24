//! One open company: its cases, edits, undo history and derived analysis.

use std::collections::HashMap;

use tieout_data::market::MarketInputs;
use tieout_data::{Company, Statements};
use tieout_engine::{CellId, Kind, Model, State};
use tieout_models::{Bar, Book, Choices, CompanyModel, Hindcast, Implied, Options, Party, Range, Simulation};

use crate::app::{Opened, Subject};

pub struct Case {
    pub name: String,
    pub state: State,
    /// Figures this case sets for itself. All others follow the base case.
    pub own: HashMap<CellId, f64>,
}

struct Step {
    case: usize,
    /// Cell, value before, whether the case already had its own value, value after.
    cells: Vec<(CellId, f64, bool, f64)>,
}

/// Analysis that needs many recalculations; redone only after an edit.
pub struct Derived {
    pub bars: Vec<Bar>,
    pub implied: Implied,
    pub grid: Vec<Vec<f64>>,
}
pub const GRID_RATES: [f64; 5] = [-0.01, -0.005, 0.0, 0.005, 0.01];
pub const GRID_GROWTH: [f64; 5] = [-0.01, -0.005, 0.0, 0.005, 0.01];

pub struct Desk {
    pub subject: Subject,
    pub company: Company,
    pub statements: Statements,
    market: MarketInputs,
    pub origin: String,
    pub peers: Vec<Party>,
    /// The company bought in the merger model.
    pub target: Option<Party>,
    pub cases: Vec<Case>,
    pub active: usize,
    done: Vec<Step>,
    undone: Vec<Step>,
    derived: Option<Derived>,
    ranges: Option<Vec<Range>>,
    simulation: Option<Simulation>,
    choices: Option<Choices>,
    /// What came of past forecasts. No assumption touches it, so it is worked out once.
    past: Option<Result<Hindcast, String>>,
}

/// Futures drawn after each edit: enough to pin the median to well under 1%, and quick
/// enough to follow a key held down.
pub const FUTURES: usize = 20_000;

impl Desk {
    pub fn new(o: Opened) -> Desk {
        let Opened { subject, company, statements, market, origin } = o;
        let base = subject.book().start.clone();
        let mut d = Desk {
            subject,
            company,
            statements,
            market,
            origin,
            peers: vec![],
            target: None,
            cases: vec![Case { name: "Base".into(), state: base.clone(), own: HashMap::new() }],
            active: 0,
            done: vec![],
            undone: vec![],
            derived: None,
            ranges: None,
            simulation: None,
            choices: None,
            past: None,
        };
        if let Some(m) = d.subject.valued() {
            let (up, down) = m.default_cases(&base);
            for (name, edits) in [("Upside", up), ("Downside", down)] {
                let mut state = base.clone();
                m.model.set(&mut state, &edits);
                d.cases.push(Case { name: name.into(), state, own: edits.into_iter().collect() });
            }
        }
        d
    }

    pub fn book(&self) -> &Book {
        self.subject.book()
    }
    pub fn state(&self) -> &State {
        &self.cases[self.active].state
    }
    pub fn get(&self, c: CellId) -> f64 {
        self.book().model.get(self.state(), c)
    }
    pub fn is_input(&self, c: CellId) -> bool {
        self.book().model.cell(c).kind == Kind::Input
    }
    pub fn is_changed(&self, c: CellId) -> bool {
        let (a, b) = (self.get(c), self.book().model.get(&self.book().start, c));
        self.is_input(c) && a != b && !(a.is_nan() && b.is_nan())
    }

    fn apply(&mut self, case: usize, cells: &[(CellId, f64, bool)]) -> Vec<CellId> {
        let model = &self.subject.book().model;
        let mut changed = vec![];
        for (i, c) in self.cases.iter_mut().enumerate() {
            let edits: Vec<_> = if i == case {
                cells.iter().map(|x| (x.0, x.1)).collect()
            } else if case == 0 {
                cells.iter().filter(|x| !c.own.contains_key(&x.0)).map(|x| (x.0, x.1)).collect()
            } else {
                continue;
            };
            if i == case && case != 0 {
                for &(id, v, own) in cells {
                    if own {
                        c.own.insert(id, v);
                    } else {
                        c.own.remove(&id);
                    }
                }
            }
            let moved = model.set(&mut c.state, &edits);
            if i == self.active {
                changed = moved;
            }
        }
        self.forget();
        changed
    }

    /// Changes assumptions in the active case and returns every figure that moved.
    /// Edits to the base case reach every case that has not set its own value.
    pub fn edit(&mut self, edits: &[(CellId, f64)]) -> Vec<CellId> {
        let case = self.active;
        let own = |c: &CellId| self.cases[case].own.contains_key(c);
        let cells = edits.iter().map(|&(c, v)| (c, self.get(c), own(&c), v)).collect();
        self.done.push(Step { case, cells });
        self.undone.clear();
        let to: Vec<_> = edits.iter().map(|&(c, v)| (c, v, true)).collect();
        self.apply(case, &to)
    }

    pub fn undo(&mut self) -> Option<Vec<CellId>> {
        let s = self.done.pop()?;
        self.active = s.case;
        let to: Vec<_> = s.cells.iter().map(|&(c, before, own, _)| (c, before, own)).collect();
        let r = self.apply(s.case, &to);
        self.undone.push(s);
        Some(r)
    }

    pub fn redo(&mut self) -> Option<Vec<CellId>> {
        let s = self.undone.pop()?;
        self.active = s.case;
        let to: Vec<_> = s.cells.iter().map(|&(c, _, _, after)| (c, after, true)).collect();
        let r = self.apply(s.case, &to);
        self.done.push(s);
        Some(r)
    }

    pub fn next_case(&mut self) {
        self.active = (self.active + 1) % self.cases.len();
        self.forget();
    }

    /// A copy of the active case under a new name, which becomes the active one.
    pub fn add_case(&mut self, name: &str) {
        let c = &self.cases[self.active];
        let (state, own) = (c.state.clone(), c.own.clone());
        self.cases.push(Case { name: name.into(), state, own });
        self.active = self.cases.len() - 1;
        self.forget();
    }

    /// Builds the model again with other companies in it. Every edit in every case stays,
    /// and so does the undo history, as long as the figure it is about still exists.
    pub fn rebuild(&mut self, peers: Vec<Party>, target: Option<Party>) -> Result<(), String> {
        let options = Options { peers, target, ..Default::default() };
        let new = CompanyModel::build(&self.company, &self.statements, &self.market, &options).map_err(|e| e.to_string())?;
        {
            let (old, start) = (&self.subject.book().model, &self.subject.book().start);
            let moved = |c: CellId| same_input(old, &new.model, c);
            for case in &mut self.cases {
                let mut state = new.start.clone();
                let edits: Vec<_> = old
                    .ids()
                    .filter(|&c| old.cell(c).kind == Kind::Input && old.get(&case.state, c).to_bits() != old.get(start, c).to_bits())
                    .filter_map(|c| Some((moved(c)?, old.get(&case.state, c))))
                    .collect();
                new.model.set(&mut state, &edits);
                case.state = state;
                case.own = case.own.iter().filter_map(|(&c, &v)| Some((moved(c)?, v))).collect();
            }
            for s in self.done.iter_mut().chain(&mut self.undone) {
                s.cells = s.cells.iter().filter_map(|x| Some((moved(x.0)?, x.1, x.2, x.3))).collect();
            }
        }
        self.done.retain(|s| !s.cells.is_empty());
        self.undone.retain(|s| !s.cells.is_empty());
        self.subject = Subject::Valued(new);
        (self.peers, self.target) = (options.peers, options.target);
        self.forget();
        Ok(())
    }

    /// Drops everything worked out from the assumptions as they were.
    fn forget(&mut self) {
        (self.derived, self.ranges, self.simulation, self.choices) = (None, None, None, None);
    }

    /// The same seed every time, so that a change in the result comes from the edit alone.
    pub fn simulation(&mut self) -> Option<&Simulation> {
        if self.simulation.is_none() {
            let m = self.subject.valued()?;
            self.simulation = Some(m.simulate(&self.cases[self.active].state, FUTURES, 1));
        }
        self.simulation.as_ref()
    }

    pub fn choices(&mut self) -> Option<&Choices> {
        if self.choices.is_none() {
            self.choices = self.subject.valued()?.options(&self.cases[self.active].state);
        }
        self.choices.as_ref()
    }

    pub fn past(&self) -> Option<&Result<Hindcast, String>> {
        self.past.as_ref()
    }
    pub fn set_past(&mut self, h: Result<Hindcast, String>) {
        self.past = Some(h);
    }

    pub fn ranges(&mut self) -> &[Range] {
        if self.ranges.is_none() {
            let s = &self.cases[self.active].state;
            self.ranges = Some(self.subject.valued().map_or(vec![], |m| m.ranges(s)));
        }
        self.ranges.as_deref().unwrap()
    }

    pub fn derived(&mut self) -> Option<&Derived> {
        if self.derived.is_none() {
            let m = self.subject.valued()?;
            let s = &self.cases[self.active].state;
            self.derived = Some(Derived { bars: m.sensitivities(s), implied: m.implied(s), grid: m.grid(s, &GRID_RATES, &GRID_GROWTH) });
        }
        self.derived.as_ref()
    }
}

/// The assumption in `new` with the same key as `c` in `old`.
fn same_input(old: &Model, new: &Model, c: CellId) -> Option<CellId> {
    let key = &old.cell(c).key;
    new.find(key).filter(|&n| new.cell(n).kind == Kind::Input)
}
