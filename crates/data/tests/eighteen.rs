//! Real filings from eighteen companies: the permanent tie-out set.
use rust_decimal::Decimal;
use std::io::Read;
use tieout_data::{Company, How, Line, Statements, Template, TieKind, TieStatus};

const INDUSTRIAL: [&str; 16] = [
    "AAPL", "CAT", "COST", "DAL", "F", "GOOGL", "HCA", "HD", "KO", "MSFT", "NFLX", "NUE", "PFE", "UNP", "WMT", "XOM",
];

fn load(t: &str) -> Statements {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
    let mut facts = vec![];
    flate2::read::GzDecoder::new(std::fs::File::open(format!("{dir}/facts/{t}.json.gz")).unwrap())
        .read_to_end(&mut facts)
        .unwrap();
    let sub = std::fs::read(format!("{dir}/submissions/{t}.json")).unwrap();
    Statements::from_company(&Company::parse(&facts, &sub).unwrap(), 10).unwrap()
}

fn m(v: i64) -> Decimal {
    Decimal::from(v * 1_000_000)
}

#[test]
fn balance_sheets_tie_from_components() {
    for t in INDUSTRIAL.iter().chain(&["JPM", "O"]) {
        let s = load(t);
        let c = s.last_annual();
        let tie = s.ties(c).into_iter().find(|x| x.kind == TieKind::BalanceSheet).unwrap();
        match (*t, &tie.status) {
            // These three publish no total for liabilities, so there is nothing independent to test.
            ("HCA" | "KO" | "WMT", TieStatus::Untestable(_)) => {}
            ("HCA" | "KO" | "WMT", other) => panic!("{t} became testable: {other:?}"),
            (_, TieStatus::Tied) => {}
            (_, other) => panic!("{t}: {other:?}"),
        }
    }
}

#[test]
fn cash_flows_tie_within_filing_rounding() {
    for t in INDUSTRIAL.iter().chain(&["JPM", "O"]) {
        let s = load(t);
        let tie = s.ties(s.last_annual()).into_iter().find(|x| x.kind == TieKind::CashFlow).unwrap();
        assert_eq!(tie.status, TieStatus::Tied, "{t}: gap {:?}", tie.gap);
    }
}

#[test]
fn net_income_agrees_with_reported_earnings_per_share() {
    for t in INDUSTRIAL {
        let s = load(t);
        let tie = s.ties(s.last_annual()).into_iter().find(|x| x.kind == TieKind::EarningsPerShare).unwrap();
        assert!(!matches!(tie.status, TieStatus::Broken), "{t}: gap {:?}", tie.gap);
    }
}

#[test]
fn operating_income_is_right_or_labelled() {
    let oi = |t: &str| {
        let s = load(t);
        s.get(Line::OperatingIncome, s.last_annual()).cloned()
    };
    let g = oi("GOOGL").unwrap();
    assert_eq!((g.value, g.how.clone()), (m(129_039), How::Reported));
    // HCA's total costs include interest: 9,832 pre-tax + 2,248 interest.
    let h = oi("HCA").unwrap();
    assert_eq!(h.value, m(12_080));
    assert!(matches!(h.how, How::Derived(_)));
    // Nucor: revenue less cost of products sold less marketing and administrative.
    assert_eq!(oi("NUE").unwrap().value, m(32_494 - 28_616 - 1_219));
    // Pfizer: pre-tax income less its reported "other (income)/deductions".
    assert_eq!(oi("PFE").unwrap().value, m(7_520 + 6_724));
}

#[test]
fn derived_operating_income_matches_the_tag_where_both_exist() {
    for t in ["CAT", "DAL", "F", "GOOGL", "UNP", "COST", "KO", "MSFT", "AAPL"] {
        let s = load(t);
        let c = s.last_annual();
        let reported = s.get(Line::OperatingIncome, c).unwrap().value;
        if let Some(derived) = s.derive_operating_income(c) {
            let gap = (derived.value - reported).abs() / reported.abs();
            // Adding up separate costs can miss one a filer tags unusually, as Coca-Cola does.
            let limit = if format!("{:?}", derived.how).contains("each reported") { 10 } else { 1 };
            assert!(gap < Decimal::new(limit, 2), "{t}: derived {} reported {reported}", derived.value);
        }
    }
}

#[test]
fn subtotals_always_equal_their_lines() {
    for t in INDUSTRIAL {
        let s = load(t);
        for c in s.columns() {
            for (total, parts) in s.subtotals() {
                let Some(want) = s.value(total, c) else { continue };
                let got: Decimal =
                    parts.iter().filter_map(|&(l, sign)| Some(s.value(l, c)? * Decimal::from(sign))).sum();
                let remainder = parts.iter().any(|&(l, _)| s.get(l, c).is_some_and(|v| v.how == How::Remainder));
                let complete = parts.iter().all(|&(l, _)| s.get(l, c).is_some());
                if remainder || total == Line::TotalLiabilitiesEquity {
                    assert_eq!(got, want, "{t} {} {total:?}", s.column(c).label);
                } else if complete {
                    // Every part was reported separately, so only rounding may differ.
                    assert!((got - want).abs() <= m(2), "{t} {} {total:?}: {got} {want}", s.column(c).label);
                }
            }
        }
    }
}

#[test]
fn missing_lines_are_absent_not_zero() {
    for (t, l) in [("NFLX", Line::Inventory), ("UNP", Line::CostOfRevenue)] {
        let s = load(t);
        assert!(s.get(l, s.last_annual()).is_none(), "{t} {l:?}");
    }
}

#[test]
fn template_follows_industry_code() {
    assert_eq!(load("JPM").template, Template::Bank);
    assert_eq!(load("O").template, Template::Reit);
    assert_eq!(load("KO").template, Template::Industrial);
    assert_eq!(Template::from_sic(6311), Template::Insurer);
}

#[test]
fn fiscal_years_are_labelled_as_the_company_labels_them() {
    let last = |t: &str| {
        let s = load(t);
        s.column(s.last_annual()).label.clone()
    };
    assert_eq!(last("AAPL"), "FY26");
    assert_eq!(last("KO"), "FY25");
    assert_eq!(last("HD"), "FY25"); // year ended 1 February 2026
    let s = load("KO");
    let years: Vec<_> = s.annual().map(|c| s.column(c).label.clone()).collect();
    assert_eq!(years, ["FY16", "FY17", "FY18", "FY19", "FY20", "FY21", "FY22", "FY23", "FY24", "FY25"]);
}

#[test]
fn year_to_date_comes_with_the_same_period_a_year_earlier() {
    let s = load("KO");
    let (now, then) = (s.year_to_date().unwrap(), s.prior_year_to_date().unwrap());
    assert_eq!(s.column(now).end.to_string(), "2026-10-02");
    assert!(s.value(Line::Revenue, now).unwrap() > m(20_000));
    assert!(s.value(Line::Revenue, then).unwrap() > m(20_000));
    // A fiscal year that has just been reported has nothing to add.
    assert!(load("AAPL").year_to_date().is_none());
}

#[test]
fn every_value_names_its_filing() {
    let s = load("KO");
    let v = s.get(Line::Revenue, s.last_annual()).unwrap();
    let f = &v.facts[0];
    assert!(f.form.starts_with("10-K") && f.accn.len() == 20 && !f.tag.is_empty());
}

#[test]
fn earnings_per_share_ties_for_every_company_and_year() {
    // Banks pay preferred dividends, so the check must start from what common holders earn.
    let mut broken = vec![];
    for t in INDUSTRIAL.into_iter().chain(["JPM", "O"]) {
        let s = load(t);
        for c in s.annual() {
            let tie = s.ties(c).into_iter().find(|x| x.kind == TieKind::EarningsPerShare).unwrap();
            if tie.status == TieStatus::Broken {
                broken.push(format!("{t} {} off by {}", s.column(c).label, tie.gap.unwrap().round_dp(3)));
            }
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

#[test]
fn short_term_investments_are_complete() {
    let latest = |t: &str| {
        let s = load(t);
        s.value(Line::ShortInvestments, s.latest_balance()).unwrap()
    };
    // Two separate lines at Coca-Cola; at Pfizer one line that includes its debt securities.
    assert_eq!(latest("KO"), m(2910 + 231));
    assert_eq!(latest("PFE"), m(12448));
    for t in INDUSTRIAL {
        let s = load(t);
        for c in s.columns() {
            assert!(s.value(Line::OtherCurrentAssets, c).is_none_or(|x| x >= Decimal::ZERO), "{t} {}", s.column(c).label);
        }
    }
}

/// Ford and Caterpillar tag no net income to shareholders by quarter, only the whole and the minority share.
#[test]
fn net_income_follows_from_the_whole_and_the_minority_share() {
    for (t, want) in [("F", 3270), ("CAT", 9429)] {
        let s = load(t);
        let c = s.year_to_date().unwrap();
        assert_eq!(s.value(Line::NetIncome, c), Some(m(want)), "{t}");
    }
}

/// Coca-Cola and Exxon name trade payables once a year, and in between only a total with accrued costs.
#[test]
fn payables_are_the_same_thing_in_every_column() {
    for (t, year, now) in [("KO", 5_649, None), ("XOM", 36_049, None), ("F", 25_809, Some(27_997)), ("UNP", 804, Some(1_038))] {
        let s = load(t);
        assert_eq!(s.value(Line::Payables, s.last_annual()), Some(m(year)), "{t}");
        assert_eq!(s.value(Line::Payables, s.year_to_date().unwrap()), now.map(m), "{t}");
    }
}

/// Never written off, and in no total of intangibles that the filing gives.
#[test]
fn trademarks_leave_the_remainder() {
    let s = load("KO");
    assert_eq!(s.value(Line::Trademarks, s.last_annual()), Some(m(12_531)));
    assert_eq!(s.value(Line::Trademarks, s.year_to_date().unwrap()), Some(m(12_459)));
    assert_eq!(load("WMT").value(Line::Trademarks, load("WMT").last_annual()), Some(m(4_300)));
    for t in ["AAPL", "GOOGL", "PFE", "JPM"] {
        let s = load(t);
        assert_eq!(s.value(Line::Trademarks, s.last_annual()), None, "{t} has them in its intangibles");
    }
}
