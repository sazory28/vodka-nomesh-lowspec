//! The optional full preparation: every pipeline the title creates is made
//! once behind the menu and the loading screen, so that a place never visited
//! finds its compiled code on disk.
//!
//! With `VODKA_RX_PREPARE_ALL=1` a run whose record ([`FILE`]) is not done for
//! `VODKA_RX_PREPARE_KEY` runs without lazy creation: the workers make each
//! pipeline, keep its blob on disk and release it ([`Pending::make`]), so
//! memory holds only what a normal run holds. What an interrupted run left on
//! disk is passed over by the next. With the record done the run is a normal
//! one. The launcher makes the key of whatever changes the blobs (driver,
//! shader translator, replaced shaders) and reads the record.

use super::*;

const FILE: &str = "full-preparation.txt";

#[derive(Debug, PartialEq, Eq)]
struct Record {
    key: String,
    done: bool,
    made: u64,
    seconds: u64,
}

impl Record {
    fn parse(text: &str) -> Option<Self> {
        let of = |name: &str| text.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='));
        Some(Self {
            key: of("key")?.to_owned(),
            done: of("state")? == "done",
            made: of("made").and_then(|v| v.parse().ok()).unwrap_or(0),
            seconds: of("seconds").and_then(|v| v.parse().ok()).unwrap_or(0),
        })
    }

    fn text(&self) -> String {
        let state = if self.done { "done" } else { "partial" };
        format!("key={}\nstate={state}\nmade={}\nseconds={}\n", self.key, self.made, self.seconds)
    }
}

/// The key as one line; a launcher that names none shares one.
fn key() -> String {
    let key = std::env::var("VODKA_RX_PREPARE_KEY").unwrap_or_default();
    let key: String = key.trim().chars().filter(|c| !c.is_control()).take(256).collect();
    if key.is_empty() { "none".into() } else { key }
}

fn needed(asked: bool, key: &str, record: Option<&Record>) -> bool {
    asked && !record.is_some_and(|r| r.done && r.key == key)
}

struct Run {
    path: std::path::PathBuf,
    key: String,
    began: Instant,
    /// Seconds earlier, interrupted runs of the same key took.
    before: u64,
}

fn run() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        let asked = std::env::var("VODKA_RX_PREPARE_ALL").is_ok_and(|v| v.trim() == "1");
        let path = crate::pipeline::blobs::dir()?.join(FILE);
        let record = std::fs::read_to_string(&path).ok().and_then(|t| Record::parse(&t));
        let key = key();
        if !needed(asked, &key, record.as_ref()) {
            if asked {
                tracing::info!("full preparation: done in an earlier run, a normal start");
            }
            return None;
        }
        let before = record.filter(|r| r.key == key).map_or(0, |r| r.seconds);
        let run = Run { path, key, began: Instant::now(), before };
        run.write(false);
        tracing::info!(earlier_s = before, "full preparation: every pipeline is made and released in this load");
        Some(run)
    })
    .as_ref()
}

impl Run {
    fn write(&self, done: bool) {
        let record = Record {
            key: self.key.clone(),
            done,
            made: FINISHED.load(Ordering::Relaxed),
            seconds: self.before + self.began.elapsed().as_secs(),
        };
        // A torn file parses as no record or a partial one, never as done
        // for another key; the rename leaves the old one until then.
        let new = self.path.with_extension("new");
        if let Err(e) = std::fs::write(&new, record.text()).and_then(|()| std::fs::rename(&new, &self.path)) {
            tracing::warn!(error = %e, "full preparation: record not written");
        }
    }
}

/// Whether this run prepares everything.
pub(super) fn running() -> bool {
    run().is_some()
}

/// Called as the load goes on: an interrupted run leaves its time.
pub(super) fn tick() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Some(run) = run() else { return };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
        *last = Some(Instant::now());
        run.write(false);
    }
}

/// Called with the title's render phases built and no pipeline left to make.
/// Blobs that could not be kept are missing next time, so that is not done.
pub(super) fn finished_load() {
    let Some(run) = run() else { return };
    let lost = crate::pipeline::blobs::lost();
    run.write(lost == 0);
    tracing::info!(
        lost,
        made = FINISHED.load(Ordering::Relaxed),
        released = RELEASED.load(Ordering::Relaxed),
        s = run.began.elapsed().as_secs(),
        "full preparation: finished"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(key: &str, done: bool) -> Record {
        Record { key: key.into(), done, made: 7, seconds: 90 }
    }

    #[test]
    fn a_record_reads_back() {
        for done in [false, true] {
            let r = record("32.0.1;abc;p1", done);
            assert_eq!(Record::parse(&r.text()), Some(r));
        }
        assert_eq!(Record::parse(""), None);
        assert_eq!(Record::parse("key=a\n"), None);
        assert!(!Record::parse("key=a\nstate=don").unwrap().done);
    }

    #[test]
    fn only_asked_and_until_done_for_the_same_key() {
        assert!(!needed(false, "a", None));
        assert!(needed(true, "a", None));
        assert!(needed(true, "a", Some(&record("a", false))));
        assert!(needed(true, "a", Some(&record("b", true))));
        assert!(!needed(true, "a", Some(&record("a", true))));
    }
}
