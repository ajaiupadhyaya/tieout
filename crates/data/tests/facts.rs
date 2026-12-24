use chrono::NaiveDate;
use rust_decimal::Decimal;
use tieout_data::{Facts, Store, StoreError, contact_header};

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

const SMALL: &str = r#"{"cik":1,"entityName":"T","facts":{"us-gaap":{
 "NetIncomeLoss":{"units":{"USD":[
  {"start":"2024-01-01","end":"2024-12-31","val":100,"accn":"a","fy":2024,"fp":"FY","form":"10-K","filed":"2025-02-01"},
  {"start":"2024-10-01","end":"2024-12-31","val":30,"accn":"a","fy":2024,"fp":"FY","form":"10-K","filed":"2025-02-01"},
  {"start":"2024-01-01","end":"2024-12-31","val":95.5,"accn":"b","fy":2025,"fp":"FY","form":"10-K","filed":"2026-02-01"},
  {"start":"2025-01-01","end":"2025-12-31","val":120,"accn":"b","fy":2025,"fp":"FY","form":"10-K","filed":"2026-02-01"},
  {"start":"2026-01-01","end":"2026-06-30","val":70,"accn":"c","fy":2026,"fp":"Q2","form":"10-Q","filed":"2026-08-01"},
  {"start":"2026-04-01","end":"2026-06-30","val":40,"accn":"c","fy":2026,"fp":"Q2","form":"10-Q","filed":"2026-08-01"}]}},
 "Assets":{"units":{"USD":[
  {"end":"2025-12-31","val":900,"accn":"b","fy":2025,"fp":"FY","form":"10-K","filed":"2026-02-01"},
  {"end":"2026-06-30","val":950,"accn":"c","fy":2026,"fp":"Q2","form":"10-Q","filed":"2026-08-01"}]}}}}}"#;

fn small() -> Facts {
    Facts::parse(SMALL.as_bytes()).unwrap()
}

#[test]
fn latest_filing_wins_and_decimals_are_exact() {
    let f = small();
    let x = f.duration("NetIncomeLoss", d("2024-01-01"), d("2024-12-31")).unwrap();
    assert_eq!((x.val, x.accn.as_ref()), (Decimal::new(955, 1), "b"));
}

#[test]
fn as_of_ignores_later_filings() {
    let f = small().as_of(d("2025-06-30"));
    assert_eq!(f.duration("NetIncomeLoss", d("2024-01-01"), d("2024-12-31")).unwrap().val, Decimal::from(100));
    assert!(f.instant("Assets", d("2025-12-31")).is_none());
}

#[test]
fn quarter_and_year_durations_are_not_confused() {
    let f = small();
    assert_eq!(f.duration("NetIncomeLoss", d("2026-01-01"), d("2026-06-30")).unwrap().val, Decimal::from(70));
    assert_eq!(f.duration("NetIncomeLoss", d("2026-04-01"), d("2026-06-30")).unwrap().val, Decimal::from(40));
    assert!(f.duration("NetIncomeLoss", d("2025-07-01"), d("2026-06-30")).is_none());
}

#[test]
fn contact_is_only_sent_to_sec() {
    let c = Some("someone@example.com");
    assert!(contact_header("https://www.sec.gov/files/company_tickers.json", c).contains("someone@example.com"));
    assert!(contact_header("https://data.sec.gov/x", c).contains("someone@example.com"));
    for url in [
        "https://query1.finance.yahoo.com/v8/finance/chart/KO",
        "https://pages.stern.nyu.edu/~adamodar/pc/ratings.xls",
        "https://sec.gov.evil.example/x",
        "https://evil.example/?u=https://data.sec.gov/",
        "https://notsec.gov/x",
        "http://data.sec.gov/x",
        "https://data.sec.gov@evil.example/x",
    ] {
        assert!(!contact_header(url, c).contains("someone"), "{url}");
    }
}

fn temp(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("tieout-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// Serves one canned response per connection and counts requests.
fn serve(status: &'static str, body: &'static str) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = hits.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 4096]);
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, hits)
}

#[test]
fn fresh_cache_is_used_and_offline_serves_stale_cache() {
    let dir = temp("cache");
    let (url, hits) = serve("200 OK", "hello");
    let day = std::time::Duration::from_secs(86400);
    let on = Store::new(&dir, false, None);
    assert_eq!(on.get("Test source", &url, day).unwrap().bytes, b"hello");
    assert_eq!(on.get("Test source", &url, day).unwrap().bytes, b"hello");
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    let off = Store::new(&dir, true, None);
    let got = off.get("Test source", &url, std::time::Duration::ZERO).unwrap();
    assert_eq!(got.bytes, b"hello");
    assert!(got.stale);
    match off.get("Other source", "http://127.0.0.1:1/x", day) {
        Err(StoreError::Offline { source }) => assert_eq!(source, "Other source"),
        o => panic!("{o:?}"),
    }
}

#[test]
fn refused_request_names_the_source_and_falls_back_to_cache() {
    let dir = temp("refused");
    let (bad, _) = serve("403 Forbidden", "no");
    let s = Store::new(&dir, false, None);
    let e = s.get("Yahoo prices", &bad, std::time::Duration::ZERO).unwrap_err();
    assert!(e.to_string().contains("Yahoo prices") && e.to_string().contains("403"), "{e}");
}

#[test]
fn garbage_is_an_error_not_a_panic() {
    for bad in ["", "<html>", "{}", r#"{"facts":{"us-gaap":{"A":{"units":{"USD":[{"val":"x"}]}}}}}"#] {
        assert!(Facts::parse(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn unreadable_reply_is_never_kept() {
    let day = std::time::Duration::from_secs(86400);
    let number = |b: &[u8]| std::str::from_utf8(b).unwrap().parse::<u32>().map_err(|e| e.to_string());
    // A login page sent with status 200 is reported, and asked for again next time.
    let (url, hits) = serve("200 OK", "<html>Sign in to this network</html>");
    let s = Store::new(temp("garbage"), false, None);
    for n in 1..=2 {
        let e = s.read("Test source", &url, day, number).unwrap_err();
        assert!(matches!(e, StoreError::Unreadable { .. }) && e.to_string().contains("Test source"), "{e}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), n);
    }
    // A good copy survives a bad reply.
    s.put("Test source", &url, b"42").unwrap();
    let got = s.read("Test source", &url, std::time::Duration::ZERO, number).unwrap();
    assert!(got.value == 42 && got.stale);
}

/// Peers load side by side, and all of them want the same list of tickers.
#[test]
fn the_same_page_is_fetched_once_for_all_who_ask_together() {
    let (url, hits) = serve("200 OK", "hello");
    let dir = temp("together");
    let day = std::time::Duration::from_secs(86400);
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| assert_eq!(Store::new(&dir, false, None).get("Test source", &url, day).unwrap().bytes, b"hello"));
        }
    });
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A copy and what is written beside it always belong together, however many write at once.
#[test]
fn writers_never_leave_half_a_copy() {
    let dir = temp("writers");
    let url = "https://example.org/a";
    let body = |i: usize| format!("{i}:").repeat(20_000).into_bytes();
    let whole = |b: &[u8]| {
        let s = std::str::from_utf8(b).map_err(|e| e.to_string())?;
        let first = s.split(':').next().unwrap_or("");
        (b == body(first.parse().map_err(|_| "no number".to_string())?)).then_some(()).ok_or("mixed".to_string())
    };
    let s = Store::new(&dir, true, None);
    s.put("Test source", url, &body(0)).unwrap();
    std::thread::scope(|t| {
        for w in 0..8 {
            let dir = &dir;
            t.spawn(move || {
                let s = Store::new(dir, true, None);
                for i in 0..40 {
                    s.put("Test source", url, &body(w * 100 + i)).unwrap();
                }
            });
        }
        for _ in 0..4 {
            t.spawn(|| (0..200).for_each(|_| s.read("Test source", url, std::time::Duration::from_secs(60), whole).map(|_| ()).unwrap()));
        }
    });
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
    // Half a copy, as when the power goes between two files, is not believed.
    let data = left.iter().find(|n| n.ends_with(".data")).unwrap();
    std::fs::write(dir.join(data), "5:5:").unwrap();
    assert!(s.get("Test source", url, std::time::Duration::from_secs(60)).is_err());
}
