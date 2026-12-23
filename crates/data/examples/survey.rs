//! Prints how every fixture company maps and ties. For checking rules by eye.
use std::io::Read;
use tieout_data::*;
fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
    let mut names: Vec<_> = std::fs::read_dir(format!("{dir}/facts")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap().replace(".json.gz", "")).collect();
    names.sort();
    let pick: Vec<_> = std::env::args().skip(1).collect();
    for t in names.iter().filter(|t| pick.is_empty() || pick.contains(t)) {
        let mut f = vec![];
        flate2::read::GzDecoder::new(std::fs::File::open(format!("{dir}/facts/{t}.json.gz")).unwrap()).read_to_end(&mut f).unwrap();
        let s = Statements::from_company(&Company::parse(&f, &std::fs::read(format!("{dir}/submissions/{t}.json")).unwrap()).unwrap(), 10).unwrap();
        let ties: Vec<String> = s.columns().map(|c| s.ties(c).iter().map(|t| match t.status { TieStatus::Tied => '✓', TieStatus::Broken => '✗', _ => '·' }).collect::<String>()).collect();
        println!("{t:5} {:?} mapped {:.0}% ties {}", s.template, s.mapped(s.last_annual()).unwrap_or(f64::NAN) * 100.0, ties.join(" "));
        println!("      shares {:?}", s.shares_outstanding().map(|x| (x.value, x.how)));
        if !pick.is_empty() {
            for &l in Line::ALL {
                let row: Vec<String> = s.columns().rev().take(5).map(|c| s.value(l, c).map_or("-".into(), |v| (v / rust_decimal::Decimal::from(if v.abs() > 10000.into() { 1_000_000 } else { 1 })).round_dp(1).to_string())).collect();
                println!("  {:32} {:>9} {:>9} {:>9} {:>9} {:>9}  {:?}", l.label(), row[0], row[1], row[2], row[3], row[4], s.get(l, s.last_annual()).map(|x| &x.how));
            }
        } else {
            let c = s.last_annual();
            let f = |l| s.value(l, c).and_then(|v| f64::try_from(v).ok()).unwrap_or(f64::NAN);
            let mut big = vec![];
            for (t, parts) in s.subtotals() {
                for &(l, _) in parts {
                    let share = f(l) / f(t);
                    if s.get(l, c).is_some_and(|x| x.how == How::Remainder) && share.abs() > 0.05 {
                        big.push(format!("{} {:.0}%", l.label(), share * 100.0));
                    }
                }
            }
            println!("      large remainders: {}", big.join(", "));
        }
    }
}
