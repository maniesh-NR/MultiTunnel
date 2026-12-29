use crate::app::Message;
use mt_service::{
    activity::{Record, Snapshot},
    MtService,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const GROUPS: [&str; 14] = [
    "None",
    "Application",
    "Destination",
    "IP",
    "Port",
    "Protocol",
    "Route",
    "Status",
    "Error",
    "UTC hour",
    "Adapter",
    "Profile",
    "Process",
    "Root domain",
];
/// Status filter applied before grouping. Grouping by `Status` still shows
/// every retained status; the filter narrows the rows that enter the view.
pub const FILTERS: [&str; 4] = ["All statuses", "Active", "Completed", "Failed"];
pub const SORTS: [&str; 10] = [
    "Last", "First", "Name", "Traffic", "Download", "Upload", "Count", "Active", "Failures",
    "Duration",
];
pub const TIMES: [&str; 5] = [
    "All retained",
    "5 minutes",
    "15 minutes",
    "1 hour",
    "Current session",
];
#[derive(Clone, Debug)]
pub enum Control {
    Show(bool),
    Search(String),
    Group(&'static str),
    Then(&'static str),
    Sort(&'static str),
    Time(&'static str),
    Filter(&'static str),
    Reverse,
    Pause,
    Clear,
    Reset,
    Page(usize),
    Expand(String),
    All(bool),
    Copy(u64),
    Export,
}
#[derive(Default)]
pub struct Explorer {
    pub visible: bool,
    pub paused: bool,
    pub snapshot: Snapshot,
    pub query: String,
    pub page: usize,
    pub group: usize,
    pub then: usize,
    pub sort: usize,
    pub time: usize,
    pub filter: usize,
    pub ascending: bool,
    pub expanded: BTreeSet<String>,
    pub all: bool,
}
pub fn app(r: &Record) -> &str {
    // Only an observed owner-PID match may name an application; anything
    // else stays honestly unknown (never inferred from the destination).
    if r.attribution == mt_service::activity::Attribution::Observed {
        if let Some(a) = r.app.as_ref() {
            return a.0.as_str();
        }
    }
    "Unknown application"
}
fn process(r: &Record) -> String {
    if r.attribution == mt_service::activity::Attribution::Observed {
        if let Some((name, pid, _)) = r.app.as_ref() {
            return format!("{name} ({pid})");
        }
    }
    "Unknown process".into()
}
/// Heuristic registrable/root domain for display grouping only: last two
/// labels, with a small list of common two-label public suffixes. Never used
/// for routing, attribution or DNS resolution.
pub fn root_domain(host: &str) -> String {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return "IP target".into();
    }
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = h.split('.').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        return h;
    }
    const TWO_LABEL: [&str; 10] = [
        "co.uk", "org.uk", "gov.uk", "ac.uk", "com.au", "net.au", "co.jp", "com.br", "co.in",
        "com.cn",
    ];
    let last2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if TWO_LABEL.contains(&last2.as_str()) && parts.len() >= 3 {
        format!("{}.{}", parts[parts.len() - 3], last2)
    } else {
        last2
    }
}
fn key(r: &Record, by: usize) -> String {
    match by {
        1 => app(r).into(),
        2 => r.host.clone(),
        3 => r
            .host
            .parse::<std::net::IpAddr>()
            .map_or_else(|_| "IP unavailable".into(), |ip| ip.to_string()),
        4 => r.port.to_string(),
        5 => r.protocol.into(),
        6 => r.route.into(),
        7 => r.status.label().into(),
        8 => if r.status.failed() {
            r.status.label()
        } else {
            "No error"
        }
        .into(),
        9 => crate::settings_io::format_timestamp_ms(r.started / 3600 * 3600000),
        10 => r.adapter.as_deref().unwrap_or("Adapter unavailable").into(),
        11 => r.profile.as_deref().unwrap_or("No profile").into(),
        12 => process(r),
        13 => root_domain(&r.host),
        _ => format!("#{}", r.id),
    }
}
pub fn summary(r: &Record) -> String {
    // Even a hostname can contain a secret: exclude arbitrary strings from clipboard output.
    format!(
        "{} {} {} port {} down {} B up {} B {} ms",
        r.protocol,
        r.route,
        r.status.label(),
        r.port,
        r.down,
        r.up,
        r.elapsed_ms
    )
}
#[derive(Default)]
pub struct Group {
    pub name: String,
    pub rows: Vec<Arc<Record>>,
    pub up: u64,
    pub down: u64,
    pub active: usize,
    pub failed: usize,
    pub first: u64,
    pub last: u64,
    pub duration: u64,
}
impl Explorer {
    pub fn refresh(&mut self, service: &dyn MtService) {
        if !self.paused {
            if let Some(s) = service.activity(self.snapshot.version) {
                self.snapshot = s;
            }
        }
    }
    pub fn update(&mut self, c: Control, service: &dyn MtService) -> iced::Task<Message> {
        use Control::*;
        match c {
            Show(b) => {
                self.visible = b;
                if b {
                    self.refresh(service)
                } else {
                    self.hide();
                }
            }
            Pause => {
                self.paused = !self.paused;
                self.refresh(service)
            }
            Clear => {
                service.clear_activity();
                self.query.clear();
                self.paused = false;
                self.snapshot = Snapshot::default();
                self.expanded.clear();
                self.all = false;
                self.page = 0;
            }
            Page(p) => {
                self.page = p;
                self.paused = p > 0
            }
            Expand(k) => {
                if !self.expanded.remove(&k) {
                    if self.expanded.len() >= 128 {
                        self.expanded.clear()
                    }
                    self.expanded.insert(k);
                }
                self.paused = true;
            }
            All(v) => {
                self.expanded.clear();
                self.all = v;
            }
            Copy(id) => {
                if let Some(row) = self.snapshot.rows.iter().find(|r| r.id == id) {
                    return iced::clipboard::write(summary(row));
                }
            }
            Export => {
                return iced::clipboard::write(
                    self.groups()
                        .iter()
                        .flat_map(|g| g.rows.iter().map(|r| summary(r)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            }
            change => {
                self.page = 0;
                self.expanded.clear();
                match change {
                    Search(q) => self.query = q.chars().take(200).collect(),
                    Group(g) => self.group = GROUPS.iter().position(|s| *s == g).unwrap_or(0),
                    Then(g) => self.then = GROUPS.iter().position(|s| *s == g).unwrap_or(0),
                    Sort(g) => self.sort = SORTS.iter().position(|s| *s == g).unwrap_or(0),
                    Time(g) => self.time = TIMES.iter().position(|s| *s == g).unwrap_or(0),
                    Filter(f) => self.filter = FILTERS.iter().position(|s| *s == f).unwrap_or(0),
                    Reverse => self.ascending = !self.ascending,
                    Reset => {
                        self.query.clear();
                        self.time = 0;
                        self.group = 0;
                        self.then = 0;
                        self.sort = 0;
                        self.filter = 0;
                        self.ascending = false;
                        self.all = false
                    }
                    _ => unreachable!(),
                }
                if self.then == self.group || self.group == 0 {
                    self.then = 0
                }
            }
        }
        iced::Task::none()
    }
    pub fn hide(&mut self) {
        self.snapshot = Snapshot::default();
        self.paused = false;
        self.expanded.clear();
        self.page = 0;
    }
    pub fn groups(&self) -> Vec<Group> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut map = BTreeMap::<String, Group>::new();
        let q = self.query.to_lowercase();
        for r in &self.snapshot.rows {
            if (self.time == 4 && Some(r.session) != self.snapshot.current)
                || now.saturating_sub(r.started) > [u64::MAX, 300, 900, 3600, u64::MAX][self.time]
            {
                continue;
            }
            let status_ok = match self.filter {
                1 => r.status.active(),
                2 => !r.status.active() && !r.status.failed(),
                3 => r.status.failed(),
                _ => true,
            };
            if !status_ok {
                continue;
            }
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {} {} {} {} {}",
                    app(r),
                    r.host,
                    r.port,
                    r.protocol,
                    r.route,
                    r.status.label(),
                    key(r, 10),
                    key(r, 11)
                )
                .to_lowercase();
                if !q.split_whitespace().all(|t| {
                    t.strip_prefix("port:")
                        .map_or_else(|| hay.contains(t), |p| p.parse() == Ok(r.port))
                }) {
                    continue;
                }
            }
            let mut name = key(r, self.group);
            if self.then != 0 {
                name.push_str(" / ");
                name.push_str(&key(r, self.then))
            }
            let g = map.entry(name.clone()).or_insert_with(|| Group {
                name,
                first: r.started,
                ..Default::default()
            });
            g.up = g.up.saturating_add(r.up);
            g.down = g.down.saturating_add(r.down);
            g.active += usize::from(r.status.active());
            g.failed += usize::from(r.status.failed());
            g.first = g.first.min(r.started);
            g.last = g.last.max(r.started + r.elapsed_ms / 1000);
            g.duration = g.duration.max(r.elapsed_ms);
            g.rows.push(r.clone());
        }
        let mut groups: Vec<_> = map.into_values().collect();
        groups.sort_by_key(|g| match self.sort {
            1 => g.first,
            2 => 0,
            3 => g.down.saturating_add(g.up),
            4 => g.down,
            5 => g.up,
            6 => g.rows.len() as u64,
            7 => g.active as u64,
            8 => g.failed as u64,
            9 => g.duration,
            _ => g.last,
        });
        if self.group == 0 && self.sort == 2 {
            groups.sort_by(|a, b| a.rows[0].host.cmp(&b.rows[0].host));
        } else if self.group == 0 && self.sort == 0 {
            groups.sort_by_key(|g| (g.last, g.rows[0].sequence));
        }
        if !self.ascending {
            groups.reverse()
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_connections_and_safe_exports() {
        let mut e = Explorer {
            group: 2,
            then: 4,
            query: "EXAMPLE port:443".into(),
            ..Default::default()
        };
        for id in 1..=3 {
            e.snapshot.rows.push(Arc::new(Record {
                adapter: None,
                profile: None,
                session: 1,
                id,
                sequence: id,
                started: 1,
                elapsed_ms: 5,
                app: Some(("Sensitive.exe".into(), 100, 1)),
                attribution: mt_service::activity::Attribution::Observed,
                host: "example.invalid".into(),
                port: if id == 3 { 80 } else { 443 },
                protocol: "CONNECT",
                route: "Tunnel",
                status: mt_service::activity::Status::Closed,
                up: 15,
                down: 30,
            }));
        }
        let groups = e.groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].down, 60);
        let text = summary(&groups[0].rows[0]);
        assert!(!text.contains("Sensitive") && !text.contains("example"));
        e.time = 4;
        e.snapshot.current = Some(2);
        assert!(e.groups().is_empty());
    }
    #[test]
    fn status_filter_root_domain_and_process() {
        // Root-domain grouping collapses subdomains; IPs never masquerade as names.
        assert_eq!(root_domain("api.example.com"), "example.com");
        assert_eq!(root_domain("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(root_domain("localhost"), "localhost");
        assert_eq!(root_domain("203.0.113.9"), "IP target");
        assert_eq!(root_domain("2001:db8::1"), "IP target");

        let mut e = Explorer::default();
        let mut mk = |id: u64, status: mt_service::activity::Status, host: &str| {
            e.snapshot.rows.push(Arc::new(Record {
                adapter: None,
                profile: None,
                session: 1,
                id,
                sequence: id,
                started: 10,
                elapsed_ms: 5,
                app: Some(("Client.exe".into(), 77, 1)),
                attribution: mt_service::activity::Attribution::Observed,
                host: host.into(),
                port: 443,
                protocol: "CONNECT",
                route: "Tunnel",
                status,
                up: 1,
                down: 2,
            }));
        };
        use mt_service::activity::Status;
        mk(1, Status::Open, "a.example.com");
        mk(2, Status::Closed, "b.example.com");
        mk(3, Status::Failed, "c.example.net");
        mk(4, Status::Connecting, "203.0.113.9");
        e.filter = 1;
        let names = |g: &[Group]| g.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        e.filter = 0;
        e.group = 0;
        assert_eq!(e.groups().len(), 4);
        e.group = 13; // root domain
        let mut got = names(&e.groups());
        got.sort();
        assert_eq!(got, vec!["IP target", "example.com", "example.net"]);
        let ex = e
            .groups()
            .into_iter()
            .find(|g| g.name == "example.com")
            .unwrap();
        assert_eq!(ex.rows.len(), 2);
        e.filter = 1;
        e.group = 0;
        assert_eq!(e.groups().len(), 2);
        e.filter = 2;
        e.group = 12;
        let completed = names(&e.groups());
        assert_eq!(completed, vec!["Client.exe (77)"]);
        assert_eq!(e.groups()[0].rows.len(), 1);
        assert_eq!(e.groups()[0].rows[0].id, 2);
        e.filter = 3;
        let failed = names(&e.groups());
        assert_eq!(failed, vec!["Client.exe (77)"]);
        assert_eq!(e.groups()[0].rows[0].id, 3);
        e.filter = 0;
        e.group = 12; // process
        let proc = names(&e.groups());
        assert_eq!(proc, vec!["Client.exe (77)"]);
        assert_eq!(e.groups()[0].rows.len(), 4);
    }
}
