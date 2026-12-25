//! Gathers the reports the forecaster learns from: every annual report of the companies that were among
//! the largest at the time, as it stood on its filing day, with the forecast Tieout's defaults made of it.
//!
//! Companies come from SEC's lists of who reported total assets at the end of 2010, 2013, 2016, 2019 and 2022, not
//! from today's list, so those that later failed or were bought are in too. A company counts from the list
//! that first has it.
//!
//! Run:  cargo run --release -p tieout-models --example gather -- CACHE_FOLDER crates/models/data/panel.tsv.gz
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::NaiveDate;
use tieout_data::{Company, Store, Template};

#[path = "panel/mod.rs"]
#[allow(dead_code)]
mod panel;

const LISTS: [i32; 5] = [2010, 2013, 2016, 2019, 2022];
/// How many of the largest on each list.
const LARGEST: usize = 1500;
const FOREVER: Duration = Duration::from_secs(3650 * 86400);
/// SEC allows ten requests a second. Workers that each wait this long after a request stay below it.
const WORKERS: usize = 6;
const PAUSE: Duration = Duration::from_millis(650);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cache, to] = &args[..] else { panic!("which cache folder, and which file to write?") };
    // No contact is sent: data.sec.gov answers a plain client name.
    let store = Store::new(cache, false, None);
    let get = |url: &str| -> Result<Vec<u8>, String> {
        let r = store.get("SEC", url, FOREVER).map_err(|e| e.to_string())?;
        if (chrono::Utc::now() - r.fetched).num_seconds() < 2 {
            std::thread::sleep(PAUSE);
        }
        Ok(r.bytes)
    };
    let mut since: BTreeMap<u64, NaiveDate> = BTreeMap::new();
    for year in LISTS {
        let list = get(&format!("https://data.sec.gov/api/xbrl/frames/us-gaap/Assets/USD/CY{year}Q4I.json")).expect("a list of companies");
        let list: serde_json::Value = serde_json::from_slice(&list).expect("a list that can be read");
        let mut all: Vec<(f64, u64)> = list["data"].as_array().unwrap().iter().filter_map(|x| Some((x["val"].as_f64()?, x["cik"].as_u64()?))).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, cik) in all.into_iter().take(LARGEST) {
            since.entry(cik).or_insert(NaiveDate::from_ymd_opt(year, 12, 31).unwrap());
        }
    }
    let since: Vec<(u64, NaiveDate)> = since.into_iter().collect();
    let (next, lost, rows) = (AtomicUsize::new(0), Mutex::new(vec![]), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..WORKERS {
            s.spawn(|| {
                while let Some(&(cik, from)) = since.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let read = || -> Result<Vec<panel::Row>, String> {
                        let index = get(&format!("https://data.sec.gov/submissions/CIK{cik:010}.json"))?;
                        let c = Company::parse_index(&index).map_err(|e| e.to_string())?;
                        if Template::from_sic(c.sic) != Template::Industrial {
                            return Ok(vec![]);
                        }
                        let facts = get(&format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010}.json"))?;
                        Ok(panel::rows(&Company::parse(&facts, &index).map_err(|e| e.to_string())?, from))
                    };
                    match read() {
                        Ok(r) => rows.lock().unwrap().extend(r),
                        Err(e) => lost.lock().unwrap().push(format!("{cik}: {e}")),
                    }
                }
            });
        }
    });
    let mut rows = rows.into_inner().unwrap();
    rows.sort_by_key(|r| (r.cik, r.report.end));
    let lost = lost.into_inner().unwrap();
    for l in &lost {
        eprintln!("left out {l}");
    }
    let mut z = flate2::write::GzEncoder::new(std::fs::File::create(to).unwrap(), flate2::Compression::best());
    z.write_all(panel::write(&rows).as_bytes()).unwrap();
    z.finish().unwrap();
    let companies: std::collections::BTreeSet<u64> = rows.iter().map(|r| r.cik).collect();
    println!("{} on the lists, {} could not be read, {} reports of {} companies kept", since.len(), lost.len(), rows.len(), companies.len());
}
