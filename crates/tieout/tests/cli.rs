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
        (&["lbo", "JPM"], "is a bank"),
        (&["credit", "JPM"], "is a bank"),
        (&["simulate", "KO", "many"], "number of trials"),
        (&["simulate", "KO", "5"], "number of trials"),
        (&["hindcast"], "Which company"),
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
fn snapshot_cases_are_reproducible_and_reject_mapping_errors() {
    let spec = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/example/KO.json");
    let args = ["scenarios", "KO", "--snapshot", "--overrides", spec.to_str().unwrap()];
    let a = run("snapshot-a", &args);
    let b = run("snapshot-b", &args);
    assert!(a.status.success(), "{}", text(&a.stderr));
    assert_eq!(a.stdout, b.stdout);
    assert_eq!(text(&a.stdout).lines().count(), 6);
    assert!(text(&a.stdout).contains(",Analyst,"));
    let wrong = run("wrong-ticker", &["scenarios", "MSFT", "--snapshot", "--overrides", spec.to_str().unwrap()]);
    assert!(!wrong.status.success());
    let file = dir("bad-edit").join("edits.json");
    let mut input: serde_json::Value = serde_json::from_slice(&std::fs::read(spec).unwrap()).unwrap();
    for (key, value, success) in [("CostAdjustment.FY02E", 0., false), ("TerminalTax", 1.2, false), ("ValuePerShare", 2., false), ("TerminalTax", 0., true)] {
        input["edits"][0]["key"] = key.into();
        input["edits"][0]["value"] = value.into();
        std::fs::write(&file, input.to_string()).unwrap();
        let out = run("invalid-edit", &["scenarios", "KO", "--snapshot", "--overrides", file.to_str().unwrap()]);
        assert_eq!(out.status.success(), success, "{key}: {}", text(&out.stderr));
        if success {
            assert!(text(&out.stderr).contains("Changed default"));
        }
    }
}
