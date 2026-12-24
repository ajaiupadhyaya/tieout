//! Seven banks and brokers, from the largest lender to one that reports no fees.
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use tieout_data::*;

const BANKS: [&str; 7] = ["JPM", "BAC", "WFC", "GS", "PNC", "SCHW", "USB"];

fn load(t: &str) -> Statements {
    use std::io::Read;
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
    let mut f = vec![];
    flate2::read::GzDecoder::new(std::fs::File::open(format!("{dir}/facts/{t}.json.gz")).unwrap()).read_to_end(&mut f).unwrap();
    Statements::from_company(&Company::parse(&f, &std::fs::read(format!("{dir}/submissions/{t}.json")).unwrap()).unwrap(), 10).unwrap()
}
fn m(s: &Statements, l: Line, c: Col) -> i64 {
    (s.value(l, c).unwrap_or_else(|| panic!("no {}", l.label())) / Decimal::from(1_000_000)).round().to_i64().unwrap()
}

#[test]
fn jpmorgans_income_statement_reads_as_filed() {
    let s = load("JPM");
    let c = s.last_annual();
    assert_eq!((s.template, s.column(c).label.as_str()), (Template::Bank, "FY25"));
    use Line::*;
    for (l, want) in [
        (InterestEarned, 193_341), (InterestPaid, 97_898), (NetInterestIncome, 95_443), (Fees, 87_004), (Revenue, 182_447),
        (BankCosts, 95_640), (Provision, 14_212), (PretaxIncome, 72_595), (IncomeTax, 15_547), (NetIncome, 57_048),
        (PreferredDividends, 1_099), (Deposits, 2_559_320), (Loans, 1_467_664), (PreferredEquity, 20_045), (TotalAssets, 4_424_900),
    ] {
        assert_eq!(m(&s, l, c), want, "{}", l.label());
    }
    assert!(s.get(Provision, c).unwrap().how == How::Reported);
}

#[test]
fn every_banks_income_statement_adds_up_for_ten_years() {
    use Line::*;
    for t in BANKS {
        let s = load(t);
        assert_eq!(s.annual().count(), 10, "{t}");
        for c in s.annual() {
            let year = &s.column(c).label;
            let v = |l| s.value(l, c).unwrap_or_else(|| panic!("{t} {year} has no {}", l.label()));
            assert_eq!(v(NetInterestIncome) + v(Fees), v(Revenue), "{t} {year}");
            assert_eq!(v(Revenue) - v(BankCosts) - v(Provision), v(PretaxIncome), "{t} {year}");
            assert!(v(Provision).abs() < v(Revenue) / Decimal::from(5), "{t} {year}: a provision of {}", v(Provision));
            assert!(v(Fees) > Decimal::ZERO && v(TotalAssets) > v(ParentEquity));
            assert!(s.get(OperatingIncome, c).is_none() && s.get(CostOfRevenue, c).is_none(), "no industrial lines");
        }
        let c = s.last_annual();
        assert!(s.is_tied(c), "{t} {:?}", s.ties(c));
        // Goldman's trading book and secured lending have no line of their own.
        assert!(s.mapped(c).is_some_and(|x| x > if t == "GS" { 0.25 } else { 0.5 }), "{t} {:?}", s.mapped(c));
        assert!(s.get(Deposits, c).is_some() && s.get(PreferredDividends, c).is_some(), "{t}");
    }
}

#[test]
fn what_a_bank_does_not_report_is_missing_or_explained() {
    use Line::*;
    // Wells Fargo stopped tagging total loans.
    let s = load("WFC");
    assert!(s.get(Loans, s.last_annual()).is_none());
    // Preferred stock counted at its par value of nothing is not preferred stock of nothing.
    let s = load("PNC");
    assert!(s.get(PreferredEquity, s.last_annual()).is_none());
    // Schwab gives net revenue and net interest, but no total for the rest.
    let s = load("SCHW");
    assert!(matches!(&s.get(Fees, s.last_annual()).unwrap().how, How::Derived(d) if d.contains("net interest")));
    // U.S. Bancorp's reported revenue is on a tax-equivalent basis and does not add up to its profit.
    let s = load("USB");
    assert_eq!(m(&s, Revenue, s.last_annual()), 16_649 + 11_891);
    // Bank of America's narrower provision tag leaves out unused commitments.
    let s = load("BAC");
    assert_eq!(m(&s, Provision, s.last_annual()), 5_675);
    assert!(matches!(&s.get(Provision, s.last_annual()).unwrap().how, How::Derived(_)));
}

#[test]
fn industrial_companies_have_no_bank_lines() {
    use Line::*;
    let s = load("KO");
    for l in [InterestEarned, InterestPaid, NetInterestIncome, Fees, BankCosts, Provision, Loans, Deposits, PreferredEquity, PreferredDividends] {
        assert!(s.columns().all(|c| s.get(l, c).is_none()), "{}", l.label());
    }
}
