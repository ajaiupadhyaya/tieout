//! Tables that run the whole model again for each of their cells.
mod common;

use common::{build, build_with, close};
use tieout_models::{CompanyModel, Down, Options, Party, SheetId};

fn full(t: &str, target: &str) -> CompanyModel {
    build_with(t, 60.0, &Options { target: Some(Party::from_model(&build(target, 80.0))), ..Default::default() })
}

#[test]
fn every_deal_and_valuation_has_its_tables() {
    let titles = |m: &CompanyModel, id: SheetId| m.grids().into_iter().filter(|g| g.sheet == id).map(|g| g.title).collect::<Vec<_>>();
    let m = full("KO", "NUE");
    assert_eq!(titles(&m, SheetId::Value), ["Value per share: discount rate × terminal growth", "Value per share if sold at a multiple: discount rate × exit multiple"]);
    assert_eq!(titles(&m, SheetId::Buyout), [
        "Yearly return: premium × exit multiple",
        "Money multiple: premium × exit multiple",
        "Yearly return: term loan × exit multiple",
        "Money multiple: term loan × exit multiple",
        "Yearly return: year of sale × exit multiple",
        "Money multiple: year of sale × exit multiple",
    ]);
    let years = &m.sheets.iter().find(|s| s.id == SheetId::Merger).unwrap().columns;
    let (a, b) = (&years[0], years.last().unwrap());
    assert_eq!(titles(&m, SheetId::Merger), [
        "What NUE costs: each figure × premium".to_string(),
        "What KO's holders give: each figure × premium".to_string(),
        format!("Change in earnings per share, {a}: premium × paid in stock"),
        format!("Change in earnings per share, {b}: premium × paid in stock"),
        format!("Change in earnings per share, {a}: premium × yearly savings"),
        format!("Change in earnings per share, {b}: premium × yearly savings"),
    ]);
    let m = build("JPM", 300.0);
    assert_eq!(m.grids().len(), 2, "a bank has no buyout");
}

#[test]
fn the_middle_of_a_table_is_the_model_as_it_stands_and_every_other_cell_a_full_run() {
    for m in [full("KO", "NUE"), full("DAL", "KO"), build("JPM", 300.0)] {
        for case in m.cases(&m.start) {
            let s = &case.state;
            for g in m.grids() {
                let table = m.table(s, &g);
                assert_eq!((table.len(), table[0].len()), (5, 5), "{}", g.title);
                for (i, row) in table.iter().enumerate() {
                    for (j, &v) in row.iter().enumerate() {
                        let mut edits = vec![(g.over.lever, m.model.get(s, g.over.lever) + g.over.steps[j])];
                        let result = match &g.down {
                            Down::Lever(a) => {
                                edits.push((a.lever, m.model.get(s, a.lever) + a.steps[i]));
                                g.result
                            }
                            Down::Years(y) | Down::Lines(y) => y[i].1,
                        };
                        let mut t = s.clone();
                        m.model.set(&mut t, &edits);
                        let want = m.model.get(&t, result);
                        assert!(close(v, want, 1e-12) || v.is_nan() && want.is_nan(), "{} {} [{i}][{j}]: {v} for {want}", m.ticker, g.title);
                    }
                }
                let live = m.model.get(s, g.result);
                let middle = if let Down::Lever(_) = g.down { table[2][2] } else { table[4][2] };
                assert!(middle == live || middle.is_nan() && live.is_nan(), "{} {}: {middle} for {live}", m.ticker, g.title);
            }
        }
    }
}

#[test]
fn tables_move_the_way_the_deal_does() {
    let m = full("KO", "NUE");
    let table = |t: &str| m.table(&m.start, m.grids().iter().find(|g| g.title.starts_with(t)).unwrap());
    let irr = table("Yearly return: premium");
    assert!((0..5).all(|j| (1..5).all(|i| irr[i][j] < irr[i - 1][j])), "paying more earns less");
    assert!((0..5).all(|i| (1..5).all(|j| irr[i][j] > irr[i][j - 1])), "selling dearer earns more");
    let last = m.sheets.iter().find(|s| s.id == SheetId::Merger).unwrap().columns.last().unwrap().clone();
    let gain = table(&format!("Change in earnings per share, {last}: premium × yearly savings"));
    assert!((0..5).all(|i| (1..5).all(|j| gain[i][j] > gain[i][j - 1])), "savings add to earnings: {gain:?}");
    // The steps in savings are round, and small beside the company bought.
    let step = m.grids().iter().find(|g| g.title.ends_with("yearly savings")).unwrap().over.steps[3];
    let sales = m.model.get(&m.start, m.model.ids().find(|&c| m.model.cell(c).key.starts_with("OtherRevenue.NUE ")).unwrap());
    assert!(sales > 1e9, "{sales}");
    assert!((0.004..=0.012).contains(&(step / sales)), "{step} of {sales}");
    let lead = step / 10f64.powf(step.log10().floor());
    assert!([1.0, 2.0, 5.0].iter().any(|x| close(lead, *x, 1e-9)), "{step}");
}

#[test]
fn a_table_has_no_answer_where_the_deal_could_not_be_done() {
    let m = full("KO", "NUE");
    let mut s = m.start.clone();
    let find = |k: &str| m.model.find(k).unwrap();
    m.model.set(&mut s, &[(find("StockShare"), 0.75), (find("TermTurns"), 0.5)]);
    let table = |what: &str| m.table(&s, m.grids().iter().find(|g| g.title.contains(what)).unwrap());
    // 25%, 50%, 75% and 100% paid in stock, but not 125%.
    for row in table("paid in stock") {
        assert!(row[..4].iter().all(|x| x.is_finite()) && row[4].is_nan(), "{row:?}");
    }
    // No loan of minus half a year's EBITDA. No loan at all is fine.
    let loans = table("term loan");
    assert!(loans[0].iter().all(|x| x.is_nan()) && loans[1..].iter().flatten().all(|x| x.is_finite()), "{loans:?}");
}
