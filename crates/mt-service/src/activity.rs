//! Ephemeral activity only. No serialization or diagnostic formatting of endpoints.
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
pub const LIMIT: usize = 2048;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Connecting,
    Open,
    Blocked,
    Failed,
    Closed,
    Interrupted,
}
impl Status {
    pub fn active(self) -> bool {
        self <= Self::Open
    }
    pub fn failed(self) -> bool {
        !self.active() && self != Self::Closed
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Open => "Active",
            Self::Closed => "Completed",
            Self::Blocked => "Blocked",
            Self::Failed => "Setup failed",
            Self::Interrupted => "Interrupted",
        }
    }
}
/// How the application name (when present) was obtained. `Observed` means
/// the Windows owner-PID table matched the complete client->listener
/// tuple for this exact connection. `Unknown` means no attribution could
/// be established. The model never infers an application from a domain,
/// so there is deliberately no inferred variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Attribution {
    Observed,
    #[default]
    Unknown,
}
impl Attribution {
    pub fn label(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Unknown => "unknown application",
        }
    }
}
#[derive(Clone)]
pub struct Record {
    pub adapter: Option<Arc<str>>,
    pub profile: Option<Arc<str>>,
    pub session: u64,
    pub id: u64,
    pub sequence: u64,
    pub started: u64,
    pub elapsed_ms: u64,
    pub app: Option<(String, u32, u64)>,
    pub attribution: Attribution,
    pub host: String,
    pub port: u16,
    pub protocol: &'static str,
    pub route: &'static str,
    pub status: Status,
    pub up: u64,
    pub down: u64,
}
#[derive(Default, Clone)]
pub struct Snapshot {
    pub current: Option<u64>,
    pub rows: Vec<Arc<Record>>,
    pub dropped: u64,
    pub version: u64,
}
#[derive(Default)]
pub struct History {
    current: Option<u64>,
    rows: BTreeMap<u64, Arc<Record>>,
    finished: VecDeque<u64>,
    version: u64,
    dropped: u64,
    cleared: u64,
    highest: u64,
}
impl History {
    pub fn set_current(&mut self, current: Option<u64>) {
        if self.current != current {
            self.current = current;
            self.version += 1;
        }
    }
    pub fn update(&mut self, mut row: Record) {
        if row.id <= self.cleared {
            return;
        }
        if let Some(old) = self.rows.get(&row.id) {
            if !old.status.active() || old.status >= row.status || old.session != row.session {
                return;
            }
            row.app.clone_from(&old.app);
            row.attribution = old.attribution;
        } else {
            if row.status != Status::Connecting {
                return;
            }
            self.highest = self.highest.max(row.id);
            if self.rows.len() == LIMIT {
                if let Some(id) = self.finished.pop_front() {
                    self.rows.remove(&id);
                } else {
                    self.dropped += 1;
                    self.version += 1;
                    return;
                }
            }
        }
        self.version += 1;
        row.sequence = self.version;
        if !row.status.active() {
            self.finished.push_back(row.id);
        }
        self.rows.insert(row.id, Arc::new(row));
    }
    pub fn attribute(&mut self, id: u64, app: (String, u32, u64)) {
        if let Some(row) = self.rows.get_mut(&id) {
            self.version += 1;
            let row = Arc::make_mut(row);
            row.app = Some(app);
            row.attribution = Attribution::Observed;
            row.sequence = self.version;
        }
    }
    pub fn snapshot(&self, version: u64) -> Option<Snapshot> {
        (version != self.version).then(|| Snapshot {
            current: self.current,
            rows: self.rows.values().rev().cloned().collect(),
            version: self.version,
            dropped: self.dropped,
        })
    }
    pub fn clear(&mut self) {
        self.rows.clear();
        self.finished.clear();
        self.cleared = self.highest;
        self.version += 1;
        self.dropped = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(id: u64, status: Status) -> Record {
        Record {
            adapter: None,
            profile: None,
            id,
            session: 1,
            sequence: 0,
            started: 0,
            elapsed_ms: 0,
            app: None,
            attribution: Attribution::Unknown,
            host: "test.invalid".into(),
            port: 443,
            protocol: "CONNECT",
            route: "Tunnel",
            status,
            up: 10,
            down: 20,
        }
    }
    #[test]
    fn terminal_and_clear_are_final() {
        let mut h = History::default();
        for s in [
            Status::Connecting,
            Status::Closed,
            Status::Open,
            Status::Failed,
        ] {
            h.update(record(1, s))
        }
        assert_eq!(h.rows[&1].status, Status::Closed);
        assert_eq!(h.version, 2);
        h.clear();
        h.update(record(1, Status::Connecting));
        assert!(h.rows.is_empty());
    }
    #[test]
    fn attribution_is_observed_only_after_owner_match() {
        let mut h = History::default();
        h.update(record(1, Status::Connecting));
        assert_eq!(h.rows[&1].attribution, Attribution::Unknown);
        h.attribute(1, ("example.exe".into(), 4242, 7));
        h.update(record(1, Status::Open));
        let row = &h.rows[&1];
        assert_eq!(row.attribution, Attribution::Observed);
        assert_eq!(row.app.as_ref().map(|a| a.0.as_str()), Some("example.exe"));
        // Unknown rows never gain a guessed application.
        h.update(record(2, Status::Connecting));
        assert!(h.rows[&2].app.is_none());
        assert_eq!(h.rows[&2].attribution.label(), "unknown application");
    }

    #[test]
    fn churn_preserves_active() {
        let mut h = History::default();
        h.update(record(1, Status::Connecting));
        let start = std::time::Instant::now();
        for i in 2..=50000 {
            h.update(record(i, Status::Connecting));
            h.update(record(i, Status::Closed));
            if [100, 1000, 10000, 50000].contains(&i) {
                eprintln!(
                    "{i}: {:?}, retained {}, inline bytes/row {}",
                    start.elapsed(),
                    h.rows.len(),
                    std::mem::size_of::<Record>()
                );
            }
        }
        assert_eq!(h.rows.len(), LIMIT);
        assert!(h.rows.contains_key(&1));
    }

    #[test]
    fn rollover_evicts_oldest_finished_then_counts_drops_when_all_active() {
        let mut h = History::default();
        h.update(record(1, Status::Connecting));
        h.update(record(2, Status::Connecting));
        h.update(record(2, Status::Closed));
        for i in 3..=(LIMIT as u64) {
            h.update(record(i, Status::Connecting));
        }
        assert_eq!(h.rows.len(), LIMIT);
        // Full map: the oldest finished row is evicted to admit the new one.
        h.update(record(LIMIT as u64 + 1, Status::Connecting));
        assert_eq!(h.rows.len(), LIMIT);
        assert_eq!(h.dropped, 0);
        assert!(!h.rows.contains_key(&2));
        assert!(h.rows.contains_key(&1));
        assert!(h.rows.contains_key(&(LIMIT as u64 + 1)));
        // A full map of active rows cannot evict anything and must count the
        // drop rather than corrupt or silently overwrite an active row.
        h.clear();
        for i in 1..=(LIMIT as u64) {
            h.update(record(200_000 + i, Status::Connecting));
        }
        assert_eq!(h.rows.len(), LIMIT);
        let before = h.version;
        h.update(record(300_000, Status::Connecting));
        assert_eq!(h.rows.len(), LIMIT);
        assert_eq!(h.dropped, 1);
        assert!(!h.rows.contains_key(&300_000));
        assert_eq!(h.version, before + 1);
    }
}
