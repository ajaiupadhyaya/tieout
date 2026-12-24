//! Large US companies by industry, so that common tickers need no lookup and every
//! company gets sensible peers.
//!
//! Drawn from SEC's own data on 23 Dec 2026: everyone who reported revenue above a
//! billion dollars for 2025 and has a ticker.

use std::sync::OnceLock;

use tieout_data::Template;

pub struct Firm {
    pub ticker: &'static str,
    pub cik: u64,
    pub sic: u32,
    /// Millions of dollars.
    pub revenue: f64,
    pub name: &'static str,
}

pub fn firms() -> &'static [Firm] {
    static ALL: OnceLock<Vec<Firm>> = OnceLock::new();
    ALL.get_or_init(|| {
        let line = |l: &'static str| {
            let mut f = l.split('\t');
            Some(Firm { ticker: f.next()?, cik: f.next()?.parse().ok()?, sic: f.next()?.parse().ok()?, revenue: f.next()?.parse().ok()?, name: f.next()? })
        };
        include_str!("../snapshots/companies.tsv").lines().map(|l| line(l).expect("the list of companies is intact")).collect()
    })
}

pub fn find(ticker: &str) -> Option<&'static Firm> {
    firms().iter().find(|f| f.ticker == ticker)
}

/// How many peers to propose.
const PEERS: usize = 6;

/// Companies in the same line of business, closest in size first. `revenue` is in millions.
pub fn peers(cik: u64, sic: u32, revenue: f64) -> Vec<String> {
    let comparable = |sic| Template::from_sic(sic).unsupported().is_none();
    if !comparable(sic) || revenue.is_nan() || revenue <= 0.0 {
        return vec![];
    }
    let mut found: Vec<(f64, &str)> = firms()
        .iter()
        .filter(|f| f.cik != cik && comparable(f.sic))
        .filter_map(|f| {
            // Industry codes nest: the more leading digits agree, the closer the business.
            // Under the same two digits, near numbers are nearer trades: farm machinery is
            // 3523, construction machinery 3531 and computers 3571. A looser match has to
            // be made up for by a closer size.
            let apart = match (f.sic == sic, f.sic / 10 == sic / 10, f.sic / 100 == sic / 100) {
                (true, ..) => 0.0,
                (_, true, _) => 0.25,
                (_, _, true) => 1.3 + 0.35 * (f.sic / 10).abs_diff(sic / 10) as f64,
                _ => return None,
            };
            Some((apart + (f.revenue / revenue).ln().abs(), f.ticker))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().take(PEERS).map(|f| f.1.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_neighbouring_trade_beats_a_distant_one_of_the_same_size() {
        let f = find("CAT").unwrap();
        let p = peers(f.cik, f.sic, f.revenue);
        assert!(p.iter().any(|t| t == "DE") && !p.iter().any(|t| t == "CSCO" || t == "IBM"), "{p:?}");
    }

    #[test]
    fn peers_share_the_business_and_never_include_the_company() {
        let near = |t: &str| {
            let f = find(t).unwrap_or_else(|| panic!("{t} is not in the list"));
            peers(f.cik, f.sic, f.revenue)
        };
        let ko = near("KO");
        for want in ["PEP", "KDP", "MNST"] {
            assert!(ko.iter().any(|x| x == want), "no {want} in {ko:?}");
        }
        assert!(!ko.contains(&"KO".to_string()));
        assert!(near("DAL").iter().any(|x| x == "UAL"), "{:?}", near("DAL"));
        assert!(near("NUE").iter().any(|x| x == "STLD"), "{:?}", near("NUE"));
        // A bank is not valued, and is nobody's peer.
        assert!(peers(19617, 6021, 180_000.0).is_empty());
        assert!(peers(0, 2080, f64::NAN).is_empty());
    }

    #[test]
    fn tickers_and_numbers_are_unique() {
        let mut t: Vec<_> = firms().iter().map(|f| f.ticker).collect();
        let mut n: Vec<_> = firms().iter().map(|f| f.cik).collect();
        (t.sort(), n.sort());
        let (a, b) = (t.len(), n.len());
        (t.dedup(), n.dedup());
        assert_eq!((t.len(), n.len()), (a, b));
        assert!(a > 1000);
    }
}
