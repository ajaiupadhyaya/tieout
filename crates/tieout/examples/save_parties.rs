//! Prints the peers of the saved companies in brief, from live data, for offline use.
//! `cargo run -p tieout --example save_parties > crates/tieout/snapshots/parties.json`
#[path = "../src/index.rs"]
mod index;
#[allow(dead_code)]
#[path = "../src/load.rs"]
mod load;

use tieout_models::Party;
use tieout_tui::{Failure, Source};

fn main() {
    let own = ["KO", "AAPL", "MSFT", "HD", "NUE", "DAL"];
    let mut want: Vec<String> = own.iter().map(|t| index::find(t).unwrap()).flat_map(|f| index::peers(f.cik, f.sic, f.revenue)).filter(|t| !own.contains(&t.as_str())).collect();
    want.sort();
    want.dedup();
    let library = load::Library::new(load::Library::default_home(), false);
    let mut found: Vec<Party> = std::thread::scope(|s| {
        let jobs: Vec<_> = want
            .chunks(want.len().div_ceil(3))
            .map(|c| {
                let library = &library;
                s.spawn(move || {
                    c.iter()
                        .filter_map(|t| match library.party(t) {
                            Ok(p) => Some(p),
                            Err(Failure::Other(e)) => {
                                eprintln!("{e}");
                                None
                            }
                            Err(Failure::NeedsContact) => {
                                eprintln!("{t} needs a contact");
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    found.sort_by(|a, b| a.ticker.cmp(&b.ticker));
    let lines: Vec<_> = found.iter().map(|p| serde_json::to_string(p).unwrap()).collect();
    println!("[\n{}\n]", lines.join(",\n"));
}
