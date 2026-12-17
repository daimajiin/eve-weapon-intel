//! Find the newest Gamelog for a character using modification times and its
//! localized Listener header, not guesses about the filename.

use crate::neutralizer::timestamp_millis;
use crate::profiles::same_character;
use eve_log_parser::{encoding::LogEncoding, locale, strip_markup};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

const HEADER_BYTES: u64 = 8192;
pub const SEARCH_INTERVAL: Duration = Duration::from_secs(15);

pub struct LogHeader {
    pub encoding: LogEncoding,
    pub listener: Option<String>,
    pub started_ms: Option<i64>,
}

pub fn read_header(file: &mut File) -> io::Result<LogHeader> {
    let mut prefix = Vec::new();
    file.take(HEADER_BYTES).read_to_end(&mut prefix)?;
    let encoding = LogEncoding::detect(&prefix);
    let complete = encoding.complete_line_end(&prefix).unwrap_or(0);
    let text = encoding.decode(&prefix[..complete]);
    let mut header = LogHeader { encoding, listener: None, started_ms: None };
    for line in text.lines().take_while(|line| !line.trim_start().starts_with('[')) {
        let plain = strip_markup(line);
        if let Some(listener) = locale::listener_header(&plain) {
            header.listener = Some(listener.to_owned());
        }
        if let Some(started) = locale::session_started_header(&plain) {
            header.started_ms = timestamp_millis(started);
        }
    }
    Ok(header)
}

fn is_log(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
        ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("log"))
}

#[derive(Clone)]
struct CachedListener {
    modified: SystemTime,
    length: u64,
    listener: Option<String>,
}

type HeaderCache = HashMap<PathBuf, CachedListener>;

fn modification_rank(path: &Path) -> Option<(SystemTime, PathBuf)> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some((modified, path.to_path_buf()))
}

/// Recheck at switch time in case the current log was written while the
/// background search was reading another file.
pub fn is_newer_than(path: &Path, current: &Path) -> bool {
    match (modification_rank(path), modification_rank(current)) {
        (Some(candidate), Some(active)) => candidate > active,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Read file metadata first and only inspect headers of candidates newer than
/// the current file. Stop as soon as the newest matching listener is found.
/// On ties use the filename/path for deterministic ordering.
fn find_latest_cached(directory: &Path, character: &str, current: Option<&Path>, cache: &mut HeaderCache) -> io::Result<Option<PathBuf>> {
    let mut candidates: Vec<((SystemTime, PathBuf), u64)> = Vec::new();
    let mut existing = HashSet::new();
    let current_rank = current.and_then(modification_rank);

    for entry in fs::read_dir(directory)? {
        let Ok(entry) = entry else { continue; };
        let path = entry.path();
        if !is_log(&path) { continue; }
        let Ok(metadata) = entry.metadata() else { continue; };
        if !metadata.is_file() { continue; }
        existing.insert(path.clone());
        if current.is_some_and(|active| active == path.as_path()) { continue; }
        let Ok(modified) = metadata.modified() else { continue; };
        let rank = (modified, path);
        if current_rank.as_ref().is_some_and(|current| &rank <= current) { continue; }
        candidates.push((rank, metadata.len()));
    }
    cache.retain(|path, _| existing.contains(path));
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));

    for ((modified, path), length) in candidates {
        let cached = cache.get(&path).filter(|entry| entry.modified == modified && entry.length == length);
        let listener = if let Some(entry) = cached {
            entry.listener.clone()
        } else {
            let Ok(mut file) = File::open(&path) else { continue; };
            let Ok(header) = read_header(&mut file) else { continue; };
            cache.insert(path.clone(), CachedListener { modified, length, listener: header.listener.clone() });
            header.listener
        };
        if listener.as_deref().is_some_and(|listener| same_character(listener, character)) {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

#[cfg(test)]
fn find_latest(directory: &Path, character: &str, current: Option<&Path>) -> io::Result<Option<PathBuf>> {
    find_latest_cached(directory, character, current, &mut HeaderCache::new())
}

type ScanResult = io::Result<Option<PathBuf>>;
type ScanMessage = (ScanResult, HeaderCache);

#[derive(Default)]
pub struct LogDiscovery {
    last_search: Option<Instant>,
    pending: Option<Receiver<ScanMessage>>,
    cache: HeaderCache,
}

impl LogDiscovery {
    /// Discard results from the previous directory and allow an immediate
    /// search. The old worker owns no app state.
    pub fn reset(&mut self) {
        self.pending = None;
        self.last_search = None;
        self.cache.clear();
    }

    pub fn poll(&mut self, now: Instant, directory: &Path, character: &str, current: Option<&Path>) -> Option<ScanResult> {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok((result, cache)) => {
                    self.pending = None;
                    self.cache = cache;
                    return Some(result);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    return Some(Err(io::Error::other("Log search worker stopped")));
                }
            }
        }
        if self.last_search.is_some_and(|last| now.saturating_duration_since(last) < SEARCH_INTERVAL) {
            return None;
        }
        self.last_search = Some(now);
        let (sender, receiver) = mpsc::channel();
        let directory = directory.to_path_buf();
        let character = character.to_owned();
        let current = current.map(Path::to_path_buf);
        let mut cache = std::mem::take(&mut self.cache);
        match std::thread::Builder::new().name("eve-log-discovery".into()).spawn(move || {
            let result = find_latest_cached(&directory, &character, current.as_deref(), &mut cache);
            let _ = sender.send((result, cache));
        }) {
            Ok(_) => { self.pending = Some(receiver); None }
            Err(error) => Some(Err(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;

    fn make_log(dir: &Path, name: &str, listener: &str, age: u64, utf16: bool) -> PathBuf {
        let path = dir.join(name);
        let text = format!("Gamelog\nListener: {listener}\nSession Started: 2026.12.17 00:00:00\n[2026.12.17 00:00:01] (combat) 10 from Alpha - Hits\n");
        if utf16 {
            let mut data = vec![0xff, 0xfe];
            for unit in text.encode_utf16() { data.extend(unit.to_le_bytes()); }
            fs::write(&path, data).unwrap();
        } else {
            fs::write(&path, text).unwrap();
        }
        File::options().write(true).open(&path).unwrap().set_times(
            FileTimes::new().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(age))
        ).unwrap();
        path
    }

    #[test]
    fn newest_matching_header_and_modification_filter() {
        let dir = std::env::temp_dir().join(format!("eve-discovery-{}-{}", std::process::id(), SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let old = make_log(&dir, "z_old.txt", "Alpha Pilot", 100, false);
        let newest = make_log(&dir, "a_new.LOG", "ALPHA PILOT", 200, true);
        let other = make_log(&dir, "b_other.txt", "Beta Pilot", 300, false);
        assert_eq!(find_latest(&dir, "Alpha Pilot", None).unwrap(), Some(newest.clone()));
        assert_eq!(find_latest(&dir, "Alpha Pilot", Some(&old)).unwrap(), Some(newest.clone()));
        assert_eq!(find_latest(&dir, "Alpha Pilot", Some(&newest)).unwrap(), None);
        assert_eq!(find_latest(&dir, "Beta Pilot", None).unwrap(), Some(other));
        assert_eq!(find_latest(&dir, "Gamma", None).unwrap(), None);
        let later = make_log(&dir, "zzz_new.txt", "Alpha Pilot", 400, false);
        assert!(is_newer_than(&later, &newest));
        assert_eq!(find_latest(&dir, "Alpha Pilot", Some(&newest)).unwrap(), Some(later.clone()));
        let mut cache = HeaderCache::new();
        assert_eq!(find_latest_cached(&dir, "Gamma", None, &mut cache).unwrap(), None);
        assert_eq!(cache.len(), 4);
        let changed = make_log(&dir, "zzz_new.txt", "Gamma", 500, false);
        assert_eq!(find_latest_cached(&dir, "Gamma", None, &mut cache).unwrap(), Some(changed));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn search_scheduler_enforces_fifteen_second_interval() {
        let mut scanner = LogDiscovery::default();
        let start = Instant::now();
        scanner.last_search = Some(start);
        assert!(scanner.poll(start + Duration::from_secs(14), Path::new("."), "Alpha", None).is_none());
        assert!(scanner.pending.is_none());
        scanner.reset();
        assert!(scanner.last_search.is_none());
    }
}
