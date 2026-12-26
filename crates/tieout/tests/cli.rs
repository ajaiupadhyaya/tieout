//! Runs the built program the way a person or a script would. Offline, so it never varies.
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tieout-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn command(name: &str, args: &[&str]) -> Command {
    let d = dir(name);
    let mut c = Command::new(env!("CARGO_BIN_EXE_tieout"));
    c.args(args).arg("--offline").current_dir(&d).env("TIEOUT_HOME", d.join("home")).stdin(Stdio::null());
    c
}
fn run(name: &str, args: &[&str]) -> Output {
    command(name, args).output().unwrap()
}
fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

#[test]
fn json_is_valid_and_agrees_with_itself() {
    let o = run("json", &["dcf", "KO", "--json"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let get = |k: &str| v[k].as_f64().unwrap();
    assert!((get("value_per_share") / get("price") - 1.0 - get("value_over_price")).abs() < 1e-12);
    assert!(v["assumptions"]["TerminalGrowth"].is_number());
    let o = run("json2", &["statements", "KO", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let revenue = v["lines"].as_array().unwrap().iter().find(|l| l["key"] == "Revenue").unwrap();
    assert!(revenue["values"][0]["facts"][0]["accession"].is_string());
}

#[test]
fn export_writes_once_and_does_not_overwrite() {
    let mut c = command("export", &["export", "KO", "ko.xlsx"]);
    assert!(c.output().unwrap().status.success());
    let again = c.output().unwrap();
    assert!(!again.status.success() && text(&again.stderr).contains("already exists"));
}

#[test]
fn mistakes_get_one_clear_line_and_a_failing_status() {
    for (args, want) in [
        (&["dcf"][..], "Which company"),
        (&["dcf", "ZZZZ"], "offline"),
        (&["--colour"], "no option"),
        (&["KO", "PEP"], "more than one"),
        (&["KO"], "needs a terminal"),
        (&["export", "WMT"], "offline"),
        (&["export", "KO", "ko.xlsx", "KO"], "itself"),
        (&["export", "KO", "ko.xlsx", "JPM"], "bank"),
        (&["lbo", "JPM"], "is a bank"),
        (&["credit", "JPM"], "is a bank"),
        (&["simulate", "KO", "many"], "number of trials"),
        (&["simulate", "KO", "5"], "number of trials"),
        (&["hindcast"], "Which company"),
        (&["check"], "Which workbook"),
        (&["check", "none.xlsx"], "none.xlsx"),
        (&["refresh", "none.xlsx"], "none.xlsx"),
    ] {
        let o = run("mistakes", args);
        let e = text(&o.stderr);
        assert!(!o.status.success() && e.to_lowercase().contains(&want.to_lowercase()), "{args:?}: {e}");
        assert!(o.stdout.is_empty() && !e.contains("panicked"), "{args:?}: {e}");
    }
}

#[test]
fn a_closed_pipe_is_not_an_error() {
    let mut c = command("pipe", &["dcf", "KO", "--json"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success() && o.stderr.is_empty(), "{}", text(&o.stderr));
}

#[test]
fn deals_print_and_agree_in_both_forms() {
    for (args, want) in [
        (&["comps", "KO"][..], &["PEP", "Median", "EV ÷ EBITDA AGAINST GROWTH"][..]),
        (&["lbo", "HD"], &["Sponsor's yearly return", "Term loan", "Highest price"]),
        (&["merger", "KO", "MNST"], &["Buys", "MNST", "Change in earnings per share"]),
        (&["range", "NUE"], &["Discounted cash flow", "Buyout, highest price", "Past year", "Today's price"]),
    ] {
        let o = run("deals", args);
        let s = text(&o.stdout);
        assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
        for w in want {
            assert!(s.contains(w), "no {w:?} in {args:?}:\n{s}");
        }
        let o = run("deals-json", &[args, &["--json"]].concat());
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert!(v["rows"].as_array().unwrap().len() >= 7, "{args:?}");
    }
    // A company named twice counts once.
    let o = run("twice", &["comps", "KO", "PEP", "pep", "KDP"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = run("self", &["merger", "KO", "KO"]);
    assert!(text(&o.stderr).contains("itself"));
    let o = run("bank", &["merger", "KO", "JPM"]);
    assert!(!o.status.success() && !text(&o.stderr).contains("panicked"), "{}", text(&o.stderr));
}

fn parsed(name: &str, args: &[&str]) -> serde_json::Value {
    let o = run(name, args);
    assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn deeper_models_print_and_agree_in_both_forms() {
    for (args, want) in [
        (&["credit", "KO"][..], &["Rating implied by interest coverage: Aaa/AAA", "Debt capacity", "THE DOWNTURN"][..]),
        (&["simulate", "KO", "2000"], &["2,000 trials", "Median", "Worth more than today's price", "WHAT MOVES IT"]),
        (&["simulate", "JPM", "2,000"], &["2,000 trials", "Median"]),
        (&["options", "KO"], &["Either of the two", "Volatility of the business"]),
        (&["hindcast", "KO"], &["1 year", "not a trading signal", "No change"]),
        (&["dcf", "JPM"], &["Excess returns, forecast years", "Cost of equity"]),
    ] {
        let o = run("deeper", args);
        let s = text(&o.stdout);
        assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
        for w in want {
            assert!(s.contains(w), "{args:?}: no {w:?} in\n{s}");
        }
    }
    let v = parsed("deeper-credit", &["credit", "KO", "--json"]);
    assert_eq!(v["rating"], "Aaa/AAA");
    let v = parsed("deeper-simulate", &["simulate", "KO", "2000", "--json"]);
    assert_eq!(v["trials"], 2000);
    assert!(v["percentiles"]["5"].as_f64() < v["percentiles"]["50"].as_f64() && v["percentiles"]["50"].as_f64() < v["percentiles"]["95"].as_f64());
    let v = parsed("deeper-options", &["options", "KO", "--json"]);
    let of = |k: &str| v["choices"][k]["value"].as_f64().unwrap();
    assert!(of("either") >= of("expand").max(of("close")));
    let v = parsed("deeper-hindcast", &["hindcast", "KO", "--json"]);
    let learned = parsed("learned-hindcast", &["hindcast", "KO", "--json", "--learned"]);
    assert!(v["horizons"][0]["revenue"]["median_miss"] != learned["horizons"][0]["revenue"]["median_miss"]);
    assert_eq!(v["horizons"][0]["revenue"]["median_miss_of_no_change"], learned["horizons"][0]["revenue"]["median_miss_of_no_change"]);
    let bank = [&["dcf", "JPM", "--json"][..], &["dcf", "JPM", "--json", "--learned"]].map(|a| parsed("learned-bank", a));
    assert_eq!(bank[0]["value_per_share"], bank[1]["value_per_share"], "banks are not covered");
    assert!(v["horizons"].as_array().unwrap().len() == 5 && v["forecasts"].as_array().unwrap().len() > 10);
}

#[test]
fn an_exported_workbook_has_the_peers_the_app_would_propose() {
    use calamine::Reader;
    let mut c = command("export-peers", &["export", "KO", "ko.xlsx"]);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", text(&o.stderr));
    let mut book: calamine::Xlsx<_> = calamine::open_workbook(c.get_current_dir().unwrap().join("ko.xlsx")).unwrap();
    let peers = book.worksheet_range("Peers").unwrap();
    let names: Vec<String> = peers.used_cells().filter(|c| c.1 == 0).map(|c| c.2.to_string()).collect();
    assert!(names.iter().any(|n| n.contains("PEP")), "{names:?}");
    // A bank has none, and is written all the same.
    assert!(run("export-bank", &["export", "JPM"]).status.success());
}

#[test]
fn an_export_with_a_target_has_the_merger_on_its_summary() {
    use calamine::Reader;
    let mut c = command("export-target", &["export", "DAL", "dal.xlsx", "UAL"]);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", text(&o.stderr));
    let mut book: calamine::Xlsx<_> = calamine::open_workbook(c.get_current_dir().unwrap().join("dal.xlsx")).unwrap();
    assert!(book.sheet_names().iter().any(|n| n == "Merger"));
    let summary = book.worksheet_range("Summary").unwrap();
    assert!(summary.used_cells().any(|c| c.2.to_string().starts_with("Merger: paid with")));
}

/// The file with one cell of a tab changed to a number, as text in its XML.
fn retyped(from: &std::path::Path, to: &std::path::Path, key: &str, x: f64) {
    use calamine::Reader;
    use std::io::{Read, Write};
    let mut book: calamine::Xlsx<_> = calamine::open_workbook(from).unwrap();
    let place = book.worksheet_range("Sources").unwrap().rows().find(|r| r[0].to_string() == key).unwrap()[4].to_string();
    let (tab, cell) = place.split_once('!').unwrap();
    let part = format!("xl/worksheets/sheet{}.xml", book.sheet_names().iter().position(|n| n == tab).unwrap() + 1);
    let mut zip = zip::ZipArchive::new(std::fs::File::open(from).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create_new(to).unwrap());
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        if name == part {
            let mut xml = String::from_utf8(text).unwrap();
            let start = xml.find(&format!("<c r=\"{cell}\"")).unwrap();
            let (a, b) = (start + xml[start..].find("<v>").unwrap() + 3, start + xml[start..].find("</v>").unwrap());
            xml.replace_range(a..b, &x.to_string());
            text = xml.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&text).unwrap();
    }
    out.finish().unwrap();
}

#[test]
fn a_workbook_is_checked_and_refreshed_without_being_touched() {
    let d = dir("readback");
    let go = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_tieout")).args(args).arg("--offline").current_dir(&d).env("TIEOUT_HOME", d.join("home")).output().unwrap();
    assert!(go(&["export", "KO", "ko.xlsx"]).status.success());
    let o = go(&["check", "ko.xlsx"]);
    assert!(o.status.success() && !text(&o.stdout).contains("KEPT"), "{}{}", text(&o.stdout), text(&o.stderr));

    retyped(&d.join("ko.xlsx"), &d.join("good.xlsx"), "TaxRate.FY28E", 0.25);
    retyped(&d.join("ko.xlsx"), &d.join("bad.xlsx"), "TaxRate.FY28E", 1.25);
    let before = std::fs::read(d.join("good.xlsx")).unwrap();
    let o = go(&["refresh", "good.xlsx", "new.xlsx"]);
    assert!(o.status.success() && text(&o.stdout).contains("Tax rate, FY28E: 25.0%"), "{}{}", text(&o.stdout), text(&o.stderr));
    assert!(before == std::fs::read(d.join("good.xlsx")).unwrap(), "the file was changed");
    let again = go(&["refresh", "good.xlsx", "good.xlsx"]);
    assert!(!again.status.success() && text(&again.stderr).contains("already exists"));

    // The new one is sound and still says what was changed.
    let o = go(&["check", "new.xlsx", "--json"]);
    assert!(o.status.success(), "{}{}", text(&o.stdout), text(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["sound"] == true && v["kept"][0]["key"] == "TaxRate.FY28E" && v["kept"][0]["now"] == 0.25, "{v}");

    let o = go(&["check", "bad.xlsx"]);
    assert!(!o.status.success() && text(&o.stdout).contains("NOT KEPT") && text(&o.stdout).contains("from 0.0% to 100.0%"), "{}", text(&o.stdout));
    // It is still refreshed, and says again what was left behind.
    let o = go(&["refresh", "bad.xlsx", "new2.xlsx"]);
    assert!(o.status.success() && text(&o.stdout).contains("NOT KEPT"));
}

#[test]
fn a_workbook_keeps_the_defaults_it_was_written_with() {
    let d = dir("readback-learned");
    let go = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_tieout")).args(args).arg("--offline").current_dir(&d).env("TIEOUT_HOME", d.join("home")).output().unwrap();
    let value = |args: &[&str]| {
        let o = go(args);
        assert!(o.status.success(), "{args:?}: {}{}", text(&o.stdout), text(&o.stderr));
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert!(v["kept"].as_array().is_none_or(|k| k.is_empty()), "{v}");
        v["value_per_share"].as_f64().unwrap()
    };
    assert!(go(&["export", "KO", "learned.xlsx", "--learned"]).status.success() && go(&["export", "KO", "usual.xlsx"]).status.success());
    let (learned, usual) = (value(&["dcf", "KO", "--json", "--learned"]), value(&["dcf", "KO", "--json"]));
    assert!((learned - usual).abs() > 1.0);
    // Nobody has to say again which it was, and asking for the other does not change it.
    assert_eq!(value(&["check", "learned.xlsx", "--json"]), learned);
    assert_eq!(value(&["check", "usual.xlsx", "--json", "--learned"]), usual);
    assert!(go(&["refresh", "learned.xlsx", "new.xlsx"]).status.success());
    assert_eq!(value(&["check", "new.xlsx", "--json"]), learned);
}
