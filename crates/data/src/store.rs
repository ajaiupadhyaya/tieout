use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const AGENT: &str = concat!("tieout/", env!("CARGO_PKG_VERSION"));

/// The User-Agent for a request. SEC asks automated clients to say who runs them;
/// the contact goes to sec.gov over HTTPS and to nobody else.
pub fn contact_header(url: &str, contact: Option<&str>) -> String {
    match contact {
        Some(c) if takes_contact(url) => format!("{AGENT} {c}"),
        _ => AGENT.to_string(),
    }
}

fn takes_contact(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
    host == "sec.gov" || host.ends_with(".sec.gov")
}

#[derive(Debug)]
pub enum StoreError {
    /// It answered, but not with the data asked for.
    Unreadable { source: String, why: String },
    Offline { source: String },
    Refused { source: String, status: u16 },
    Unreachable { source: String, why: String },
    Disk { path: PathBuf, why: String },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            StoreError::Unreadable { source, why } => write!(f, "{source}: the reply could not be read ({why})"),
            StoreError::Offline { source } => write!(f, "{source}: not in the local cache, and the app is offline"),
            StoreError::Refused { source, status } => write!(f, "{source} refused the request (HTTP {status})"),
            StoreError::Unreachable { source, why } => write!(f, "{source} could not be reached: {why}"),
            StoreError::Disk { path, why } => write!(f, "could not write {}: {why}", path.display()),
        }
    }
}
impl std::error::Error for StoreError {}

#[derive(Debug, Clone)]
pub struct Fetched {
    pub bytes: Vec<u8>,
    pub fetched: DateTime<Utc>,
    /// Older than asked for: served from cache because the source was unavailable.
    pub stale: bool,
}

/// A download that has been understood.
#[derive(Debug, Clone)]
pub struct Read<T> {
    pub value: T,
    pub fetched: DateTime<Utc>,
    pub stale: bool,
}

#[derive(Serialize, Deserialize)]
struct Sidecar {
    source: String,
    url: String,
    fetched: DateTime<Utc>,
}

/// Every download goes through here and is kept on disk with its source and time.
pub struct Store {
    dir: PathBuf,
    offline: bool,
    contact: Option<String>,
    agent: ureq::Agent,
}

impl Store {
    pub fn new(dir: impl AsRef<Path>, offline: bool, contact: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        Store { dir: dir.as_ref().into(), offline, contact, agent }
    }

    pub fn is_offline(&self) -> bool {
        self.offline
    }

    pub fn get(&self, source: &str, url: &str, max_age: Duration) -> Result<Fetched, StoreError> {
        let r = self.read(source, url, max_age, |b| Ok(b.to_vec()))?;
        Ok(Fetched { bytes: r.value, fetched: r.fetched, stale: r.stale })
    }

    /// Fetches and parses. Only a reply that parses is kept, so that a login page or a cut
    /// connection can neither fill the cache nor replace a good copy.
    pub fn read<T>(
        &self,
        source: &str,
        url: &str,
        max_age: Duration,
        parse: impl Fn(&[u8]) -> Result<T, String>,
    ) -> Result<Read<T>, StoreError> {
        let have = self.cached(url);
        let age = |t: DateTime<Utc>| (Utc::now() - t).to_std().unwrap_or(Duration::ZERO);
        if let Some((bytes, fetched)) = &have
            && age(*fetched) <= max_age
            && let Ok(value) = parse(bytes)
        {
            return Ok(Read { value, fetched: *fetched, stale: false });
        }
        let fresh = if self.offline {
            Err(StoreError::Offline { source: source.into() })
        } else {
            self.download(source, url).and_then(|bytes| {
                let value = parse(&bytes).map_err(|why| StoreError::Unreadable { source: source.into(), why })?;
                self.put(source, url, &bytes)?;
                Ok(Read { value, fetched: Utc::now(), stale: false })
            })
        };
        fresh.or_else(|e| match have.and_then(|(b, fetched)| Some((parse(&b).ok()?, fetched))) {
            Some((value, fetched)) => Ok(Read { value, fetched, stale: true }),
            None => Err(e),
        })
    }

    fn cached(&self, url: &str) -> Option<(Vec<u8>, DateTime<Utc>)> {
        let path = self.dir.join(file_name(url));
        let side: Sidecar = serde_json::from_slice(&std::fs::read(path.with_extension("json")).ok()?).ok()?;
        (side.url == url).then_some((std::fs::read(&path).ok()?, side.fetched))
    }

    /// Keeps a copy as if it had just been downloaded.
    pub fn put(&self, source: &str, url: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let path = self.dir.join(file_name(url));
        let side = Sidecar { source: source.into(), url: url.into(), fetched: Utc::now() };
        let disk = |e: std::io::Error| StoreError::Disk { path: path.clone(), why: e.to_string() };
        std::fs::create_dir_all(&self.dir).map_err(disk)?;
        // Write beside, then rename, so that an interrupted write is never read.
        for (to, data) in [(&path, bytes), (&path.with_extension("json"), &serde_json::to_vec_pretty(&side).unwrap()[..])] {
            let tmp = to.with_extension(format!("tmp{}", std::process::id()));
            std::fs::write(&tmp, data).map_err(disk)?;
            std::fs::rename(&tmp, to).map_err(disk)?;
        }
        Ok(())
    }

    fn download(&self, source: &str, url: &str) -> Result<Vec<u8>, StoreError> {
        let lost = |e: ureq::Error| StoreError::Unreachable { source: source.into(), why: e.to_string() };
        let mut r = self
            .agent
            .get(url)
            .config()
            // A redirect would carry the contact along to wherever it leads.
            .max_redirects(if takes_contact(url) { 0 } else { 5 })
            .build()
            .header("User-Agent", contact_header(url, self.contact.as_deref()))
            .call()
            .map_err(lost)?;
        let status = r.status().as_u16();
        if status != 200 {
            return Err(StoreError::Refused { source: source.into(), status });
        }
        r.body_mut().with_config().limit(200 << 20).read_to_vec().map_err(lost)
    }
}

/// A readable name plus a hash, so that different URLs never share a file.
fn file_name(url: &str) -> String {
    let hash = url.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let clean: String =
        url.split("://").last().unwrap_or(url).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let tail = &clean[clean.len().saturating_sub(60)..];
    format!("{tail}-{hash:016x}.data")
}
