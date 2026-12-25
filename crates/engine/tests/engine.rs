use tieout_engine::*;

/// Small deterministic generator so failures reproduce.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(b.abs()).max(1.0)
}

fn input(b: &mut Builder, key: &str, v: f64) -> CellId {
    b.input(Meta::new(key, key, Unit::Number), v)
}
fn formula(b: &mut Builder, key: &str, e: impl Into<Expr>) -> CellId {
    b.formula(Meta::new(key, key, Unit::Number), e)
}

fn random_model(seed: u64) -> (Model, Vec<CellId>) {
    let mut r = Rng(seed);
    let mut b = Builder::new();
    let inputs: Vec<_> = (0..12).map(|i| input(&mut b, &format!("i{i}"), r.next() * 4.0 - 1.0)).collect();
    let mut all = inputs.clone();
    for i in 0..150 {
        let (p, q, s) = (all[r.below(all.len())], all[r.below(all.len())], all[r.below(all.len())]);
        let e = match r.below(7) {
            0 => p + q,
            1 => p - q,
            2 => (p * q) * 0.3,
            3 => Expr::from(p) / (q * q + 1.0),
            4 => max(p, q),
            5 => if_gt(p, q, s, s * 0.5),
            _ => sum([p.into(), q.into(), s.into()]) * 0.4,
        };
        all.push(formula(&mut b, &format!("f{i}"), e));
    }
    (b.build().unwrap(), inputs)
}

#[test]
fn edit_equals_full_recompute() {
    for seed in 1..40 {
        let (m, inputs) = random_model(seed * 7919);
        let mut r = Rng(seed + 99);
        let mut live = m.state();
        let mut wanted: Vec<f64> = inputs.iter().map(|&i| m.get(&live, i)).collect();
        for _ in 0..30 {
            let k = r.below(inputs.len());
            wanted[k] = r.next() * 6.0 - 3.0;
            m.set(&mut live, &[(inputs[k], wanted[k])]);
        }
        let mut fresh = m.state();
        let edits: Vec<_> = inputs.iter().copied().zip(wanted).collect();
        m.set(&mut fresh, &edits);
        for c in m.ids() {
            assert_eq!(m.get(&live, c).to_bits(), m.get(&fresh, c).to_bits(), "{}", m.cell(c).key);
        }
    }
}

#[test]
fn edit_reports_only_changed_cells() {
    let mut b = Builder::new();
    let a = input(&mut b, "a", 1.0);
    let z = input(&mut b, "z", 5.0);
    let twice = formula(&mut b, "twice", a * 2.0);
    let floor = formula(&mut b, "floor", max(a, 10.0));
    let other = formula(&mut b, "other", z + 1.0);
    let m = b.build().unwrap();
    let mut s = m.state();
    let changed = m.set(&mut s, &[(a, 3.0)]);
    assert!(changed.contains(&a) && changed.contains(&twice));
    assert!(!changed.contains(&floor) && !changed.contains(&other));
    assert!(m.set(&mut s, &[(a, 3.0)]).is_empty());
}

#[test]
fn undeclared_loop_is_build_error() {
    let mut b = Builder::new();
    let x = b.forward(Meta::new("x", "x", Unit::Number));
    let y = formula(&mut b, "y", x * 0.5 + 1.0);
    b.define(x, y + 1.0);
    match b.build() {
        Err(BuildError::UndeclaredLoop(keys)) => {
            assert!(keys.contains(&"x".to_string()) && keys.contains(&"y".to_string()))
        }
        other => panic!("expected loop error, got {:?}", other.map(|_| ())),
    }
}

/// Interest earned on average cash: closing = opening + flow + rate * (opening + closing) / 2.
fn interest_loop() -> (Model, [CellId; 4]) {
    let mut b = Builder::new();
    let open = input(&mut b, "open", 1000.0);
    let flow = input(&mut b, "flow", 250.0);
    let rate = input(&mut b, "rate", 0.06);
    let interest = b.tear(Meta::new("interest", "interest", Unit::Money), 0.0);
    let end = formula(&mut b, "end", open + flow + interest);
    b.define(interest, rate * (open + end) / 2.0);
    (b.build().unwrap(), [open, flow, rate, end])
}

#[test]
fn declared_loop_matches_closed_form() {
    let (m, [_, _, rate, end]) = interest_loop();
    let mut s = m.state();
    for r in [0.06, 0.12, 0.0] {
        m.set(&mut s, &[(rate, r)]);
        let exact = (1000.0 * (1.0 + r / 2.0) + 250.0) / (1.0 - r / 2.0);
        assert!(close(m.get(&s, end), exact, 1e-11), "{} vs {exact}", m.get(&s, end));
    }
    assert!(m.loop_errors(&s).is_empty());
}

#[test]
fn divergent_loop_is_error_and_nan() {
    let (m, [_, _, rate, end]) = interest_loop();
    let mut s = m.state();
    m.set(&mut s, &[(rate, 2.5)]);
    assert!(m.get(&s, end).is_nan());
    assert_eq!(m.loop_errors(&s), vec!["interest".to_string()]);
    m.set(&mut s, &[(rate, 0.06)]);
    assert!(m.get(&s, end).is_finite() && m.loop_errors(&s).is_empty());
}

#[test]
fn gradient_matches_bumps() {
    for seed in 1..20 {
        let (m, inputs) = random_model(seed * 104729);
        let s = m.state();
        let out = m.ids().last().unwrap();
        let g = m.gradient(&s, out);
        for &i in &inputs {
            let v = m.get(&s, i);
            let at = |x: f64| { let mut t = s.clone(); m.set(&mut t, &[(i, x)]); m.get(&t, out) };
            let h = 1e-6;
            let (up, down) = ((at(v + h) - at(v)) / h, (at(v) - at(v - h)) / h);
            // At a kink the two sides differ; the gradient must equal one of them.
            assert!(close(g[i.index()], up, 1e-4) || close(g[i.index()], down, 1e-4), "{} vs {up}/{down}", g[i.index()]);
        }
    }
}

#[test]
fn gradient_passes_through_solved_loops() {
    let (m, [open, flow, rate, end]) = interest_loop();
    let s = m.state();
    let g = m.gradient(&s, end);
    let r = 0.06;
    let d = 1.0 - r / 2.0;
    let e = (1000.0 * (1.0 + r / 2.0) + 250.0) / d;
    assert!(close(g[open.index()], (1.0 + r / 2.0) / d, 1e-10));
    assert!(close(g[flow.index()], 1.0 / d, 1e-10));
    assert!(close(g[rate.index()], (500.0 + e / 2.0) / d, 1e-10));
}

#[test]
fn errors_propagate_instead_of_vanishing() {
    let mut b = Builder::new();
    let a = input(&mut b, "a", 0.0);
    let bad = formula(&mut b, "bad", Expr::from(1.0) / a);
    let hidden = [
        formula(&mut b, "min", min(bad, 3.0)),
        formula(&mut b, "max", max(3.0, bad)),
        formula(&mut b, "if", if_gt(bad, 0.0, 1.0, 2.0)),
        formula(&mut b, "sum", sum([bad.into(), 1.0.into()])),
    ];
    let m = b.build().unwrap();
    let s = m.state();
    for h in hidden {
        assert!(m.get(&s, h).is_nan(), "{} hid an error", m.cell(h).key);
    }
}

#[test]
fn goal_seek_finds_root_or_says_no_root() {
    let mut b = Builder::new();
    let g = input(&mut b, "g", 0.05);
    let v = formula(&mut b, "v", pow(Expr::from(1.0) + g, 5.0) * 100.0);
    let m = b.build().unwrap();
    let s = m.state();
    let x = m.goal_seek(&s, g, v, 200.0, -0.5, 1.0).unwrap();
    assert!(close(x, 2f64.powf(0.2) - 1.0, 1e-11));
    assert_eq!(m.goal_seek(&s, g, v, -5.0, -0.5, 1.0), Err(SolveError::NoSolution));
}

#[test]
fn duplicate_keys_and_missing_definitions_are_rejected() {
    let mut b = Builder::new();
    input(&mut b, "a", 0.0);
    input(&mut b, "a", 1.0);
    assert!(matches!(b.build(), Err(BuildError::DuplicateKey(k)) if k == "a"));
    let mut b = Builder::new();
    b.forward(Meta::new("x", "x", Unit::Number));
    assert!(matches!(b.build(), Err(BuildError::Undefined(k)) if k == "x"));
}

/// Statistics over figures of which some may be missing.
#[test]
fn quantiles_skip_errors_and_match_the_spreadsheet_definition() {
    let mut b = Builder::new();
    let xs: Vec<CellId> = [4.0, f64::NAN, 1.0, 3.0, 2.0].iter().enumerate().map(|(i, &x)| b.input(Meta::new(format!("x{i}"), "", Unit::Number), x)).collect();
    let q: Vec<CellId> = [0.0, 0.25, 0.5, 1.0].iter().map(|&q| b.formula(Meta::new(format!("q{q}"), "", Unit::Number), quantile(q, xs.clone()))).collect();
    let alt = b.formula(Meta::new("alt", "", Unit::Number), if_err(xs[1], 7.0) + if_err(xs[0], 7.0));
    let m = b.build().unwrap();
    let mut s = m.state();
    let get = |s: &State| q.iter().map(|&c| m.get(s, c)).collect::<Vec<_>>();
    assert_eq!(get(&s), [1.0, 1.75, 2.5, 4.0]);
    assert_eq!(m.get(&s, alt), 11.0);
    // The slope reaches exactly the figures that decide the answer.
    let g = m.gradient(&s, q[1]);
    assert_eq!(xs.iter().map(|c| g[c.index()]).collect::<Vec<_>>(), [0.0, 0.0, 0.25, 0.0, 0.75]);
    let g = m.gradient(&s, alt);
    assert_eq!((g[xs[0].index()], g[xs[1].index()]), (1.0, 0.0));
    m.set(&mut s, &[(xs[1], 10.0)]);
    assert_eq!(get(&s), [1.0, 2.0, 3.0, 10.0]);
    m.set(&mut s, &xs.iter().map(|&c| (c, f64::NAN)).collect::<Vec<_>>());
    assert!(get(&s).iter().all(|x| x.is_nan()));
}

/// Loops, conditions, statistics and errors, with a tail that nothing swept reaches.
fn swept_model() -> (Model, [CellId; 3], Vec<CellId>) {
    let mut b = Builder::new();
    let rate = input(&mut b, "rate", 0.05);
    let sales = input(&mut b, "sales", 100.0);
    let floor = input(&mut b, "floor", 10.0);
    let fixed = input(&mut b, "fixed", 3.0);
    let still = formula(&mut b, "still", fixed * 2.0);
    let interest = b.tear(Meta::new("interest", "interest", Unit::Number), 0.0);
    let cash = formula(&mut b, "cash", sales * 0.2 - interest);
    let debt = formula(&mut b, "debt", 80.0 - Expr::from(cash));
    b.define(interest, debt * rate);
    let held = formula(&mut b, "held", if_gt(cash, floor, cash, floor));
    let share = formula(&mut b, "share", Expr::from(cash) / (Expr::from(sales) - 50.0));
    let middle = formula(&mut b, "middle", quantile(0.3, [held, share, debt, still]));
    let safe = formula(&mut b, "safe", if_err(share, -1.0));
    let power = formula(&mut b, "power", pow(Expr::from(rate) + 1.0, 3.0) * exp(-Expr::from(rate)) + still);
    let unread = formula(&mut b, "unread", max(min(power, middle), safe));
    let paid = formula(&mut b, "paid", -sales);
    let gain = formula(&mut b, "gain", irr([paid, held, still, held], rate));
    let m = b.build().unwrap();
    (m, [rate, sales, floor], vec![interest, held, share, middle, safe, power, still, unread, gain])
}

#[test]
fn a_sweep_gives_every_trial_what_an_edit_gives() {
    let (m, inputs, outputs) = swept_model();
    let sweep = m.sweep(&inputs, &outputs);
    let draw = |trial: usize, x: &mut [f64]| {
        let mut r = Rng(trial as u64 * 7919 + 1);
        r.next();
        // Rates beyond one never settle, and sales of 50 divide by zero.
        x[0] = r.next() * 1.6 - 0.2;
        x[1] = if trial % 11 == 3 { 50.0 } else { r.next() * 200.0 };
        x[2] = r.next() * 30.0;
    };
    for trials in [1, 7, 8, 9, 1000] {
        let found = sweep.run(&m.state(), trials, draw);
        assert_eq!(found.len(), trials * outputs.len());
        let mut failed = 0;
        for (t, row) in found.chunks(outputs.len()).enumerate() {
            let mut x = [0.0; 3];
            draw(t, &mut x);
            let mut s = m.state();
            m.set(&mut s, &[(inputs[0], x[0]), (inputs[1], x[1]), (inputs[2], x[2])]);
            failed += usize::from(m.get(&s, outputs[0]).is_nan());
            for (&o, v) in outputs.iter().zip(row) {
                let want = m.get(&s, o);
                assert!(v.to_bits() == want.to_bits() || (v.is_nan() && want.is_nan()), "trial {t} of {trials}, {}: {v} against {want}", m.cell(o).key);
            }
        }
        assert!(trials < 1000 || (failed > 50 && failed < 500), "{failed} loops failed");
    }
    assert_eq!(sweep.run_on(1, &m.state(), 500, draw).iter().map(|v| v.to_bits()).collect::<Vec<_>>(), sweep.run_on(5, &m.state(), 500, draw).iter().map(|v| v.to_bits()).collect::<Vec<_>>());
}

#[test]
fn a_sweep_starts_from_the_state_it_is_given() {
    let (m, inputs, outputs) = swept_model();
    let mut s = m.state();
    m.set(&mut s, &[(m.find("fixed").unwrap(), 9.0)]);
    let found = m.sweep(&inputs[..1], &outputs).run(&s, 3, |_, x| x[0] = 0.05);
    for row in found.chunks(outputs.len()) {
        for (&o, v) in outputs.iter().zip(row) {
            assert_eq!(m.get(&s, o), *v, "{}", m.cell(o).key);
        }
    }
}

#[test]
fn a_lookup_takes_the_last_row_reached() {
    let mut b = Builder::new();
    let x = input(&mut b, "x", 2.5);
    let keys: Vec<_> = [-10.0, 1.0, 2.5, 4.0].iter().enumerate().map(|(i, v)| input(&mut b, &format!("k{i}"), *v)).collect();
    let values: Vec<_> = [9.0, 7.0, 5.0, 3.0].iter().enumerate().map(|(i, v)| input(&mut b, &format!("v{i}"), *v)).collect();
    let y = formula(&mut b, "y", lookup(x, keys, values.clone()) * 2.0);
    let m = b.build().unwrap();
    let mut s = m.state();
    assert_eq!(m.get(&s, y), 10.0, "a row is reached at its own key");
    for (at, want) in [(-50.0, 18.0), (0.0, 18.0), (1.0, 14.0), (2.4999, 14.0), (100.0, 6.0)] {
        m.set(&mut s, &[(x, at)]);
        assert_eq!(m.get(&s, y), want, "{at}");
    }
    let g = m.gradient(&s, y);
    assert_eq!((g[values[3].index()], g[values[2].index()], g[x.index()]), (2.0, 0.0, 0.0));
    m.set(&mut s, &[(x, f64::NAN)]);
    assert!(m.get(&s, y).is_nan());
}

#[test]
fn a_mean_leaves_errors_out_and_products_do_not() {
    let mut b = Builder::new();
    let a: Vec<_> = [1.0, f64::NAN, 4.0].iter().enumerate().map(|(i, v)| input(&mut b, &format!("a{i}"), *v)).collect();
    let c: Vec<_> = [2.0, 3.0, 5.0].iter().enumerate().map(|(i, v)| input(&mut b, &format!("c{i}"), *v)).collect();
    let mean_of = formula(&mut b, "mean", mean(a.clone()));
    let dot = formula(&mut b, "dot", sum_product(a.clone(), c));
    let m = b.build().unwrap();
    let mut s = m.state();
    assert_eq!(m.get(&s, mean_of), 2.5);
    assert!(m.get(&s, dot).is_nan());
    m.set(&mut s, &[(a[1], 7.0)]);
    assert_eq!((m.get(&s, mean_of), m.get(&s, dot)), (4.0, 43.0));
    m.set(&mut s, &[(a[0], f64::NAN), (a[1], f64::NAN), (a[2], f64::NAN)]);
    assert!(m.get(&s, mean_of).is_nan(), "there is no mean of nothing");
}

#[test]
fn a_model_lists_its_loops_in_order() {
    let mut b = Builder::new();
    let x = input(&mut b, "x", 100.0);
    let mut open = x;
    for y in 1..=2 {
        let t = b.tear(Meta::new(format!("interest{y}"), "", Unit::Money), 0.0);
        let close = formula(&mut b, &format!("close{y}"), open + t);
        b.define(t, (open + close) * 0.01);
        open = close;
    }
    let m = b.build().unwrap();
    let names: Vec<Vec<&str>> = m.loops().iter().map(|l| l.iter().map(|&c| m.cell(c).key.as_str()).collect()).collect();
    assert_eq!(names, [["interest1", "close1"], ["interest2", "close2"]]);
}

#[test]
fn a_loop_written_out_as_passes_ends_where_the_solver_does() {
    let mut b = Builder::new();
    let open = input(&mut b, "open", 100.0);
    let rate = input(&mut b, "rate", 0.1);
    let t = b.tear(Meta::new("interest", "", Unit::Money), 0.0);
    let close = formula(&mut b, "close", open + t);
    b.define(t, (open + close) * rate / 2.0);
    let m = b.build().unwrap();
    let mut s = m.state();
    m.set(&mut s, &[(open, 200.0)]);
    let passes = m.passes(&s, &m.loops()[0], 20);
    let near = |a: &[f64], b: [f64; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-12);
    assert!(near(&passes[0], [20.0, 200.0]), "the first pass knows no interest: {:?}", passes[0]);
    assert!(near(&passes[1], [21.0, 220.0]), "{:?}", passes[1]);
    for (x, c) in passes[19].iter().zip(&m.loops()[0]) {
        assert!((x / m.get(&s, *c) - 1.0).abs() < 1e-14);
    }
}

/// Published: a buyout that borrows to pay a dividend after two years, and two deals taken together.
#[test]
fn a_return_over_dated_flows_matches_published_examples() {
    for (flows, want) in [
        (vec![-100.0, 0.0, 40.0, 0.0, 0.0, 150.0], 0.163), // wallstreetplaybook.org, paper LBO with a dividend recap
        (vec![-100.0, 0.0, 0.0, 0.0, 0.0, 190.0], 0.137),
        (vec![-80.0, 0.0, 0.0, 60.0, 0.0, 174.0], 0.277), // uplevered.com, IRR against MOIC
        (vec![-200.0, 200.0, 100.0], 0.366),
    ] {
        let mut b = Builder::new();
        let cells: Vec<_> = flows.iter().enumerate().map(|(i, v)| input(&mut b, &format!("f{i}"), *v)).collect();
        let r = formula(&mut b, "r", irr(cells, 0.1));
        let m = b.build().unwrap();
        let got = m.get(&m.state(), r);
        assert!((got - want).abs() < 0.0005, "{flows:?}: {got}");
        let left: f64 = flows.iter().enumerate().map(|(t, c)| c / (1.0 + got).powi(t as i32)).sum();
        assert!(left.abs() < 1e-11, "{flows:?} leaves {left}");
    }
}

#[test]
fn a_return_has_one_answer_or_none() {
    let mut b = Builder::new();
    let cells: Vec<_> = [-100.0, 5.0, 2.0, 30.0].iter().enumerate().map(|(i, v)| input(&mut b, &format!("f{i}"), *v)).collect();
    let guess = input(&mut b, "guess", 0.1);
    let r = formula(&mut b, "r", irr(cells.clone(), guess) * 2.0);
    let m = b.build().unwrap();
    let mut s = m.state();
    let base = m.get(&s, r);
    assert!(base < 0.0, "a loss is a negative return: {base}");
    let g = m.gradient(&s, r);
    for &c in &cells {
        let was = m.get(&s, c);
        let mut near = |d: f64| { m.set(&mut s, &[(c, was + d)]); let x = m.get(&s, r); m.set(&mut s, &[(c, was)]); x };
        let slope = (near(1e-4) - near(-1e-4)) / 2e-4;
        assert!((g[c.index()] - slope).abs() < 1e-7, "{} against {slope}", g[c.index()]);
    }
    assert_eq!(g[guess.index()], 0.0);
    // Nothing put in, nothing back, an error, or money put in later: no single answer.
    for (at, x) in [(cells[0], 0.0), (cells[0], 10.0), (cells[1], f64::NAN), (cells[2], -1.0), (guess, f64::NAN)] {
        let was = m.get(&s, at);
        m.set(&mut s, &[(at, x)]);
        assert!(m.get(&s, r).is_nan(), "{x}");
        m.set(&mut s, &[(at, was)]);
    }
    m.set(&mut s, &[(cells[1], 0.0), (cells[2], 0.0), (cells[3], 0.0)]);
    assert!(m.get(&s, r).is_nan());
    // From next to nothing to a thousandfold.
    for end in [1e-6, 1.0, 1e5] {
        m.set(&mut s, &[(cells[3], end)]);
        assert!(close(m.get(&s, r) / 2.0, (end / 100.0_f64).powf(1.0 / 3.0) - 1.0, 1e-13), "{end}");
    }
}
