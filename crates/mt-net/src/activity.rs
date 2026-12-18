//! Separate from diagnostics. One guard per logical connection, outside the carriers.
use crate::{Action, Host, TargetAddr};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Weak,
    },
    time::{Instant, SystemTime},
};

pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;
static NEXT: AtomicU64 = AtomicU64::new(1);
pub struct Update {
    pub link: Option<usize>,
    pub id: u64,
    pub protocol: &'static str,
    pub host: String,
    pub port: u16,
    pub route: Action,
    pub started: SystemTime,
    pub elapsed_ms: u64,
    pub phase: Phase,
    pub up: u64,
    pub down: u64,
    pub sockets: Option<(SocketAddr, SocketAddr, Weak<()>)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Open,
    Blocked,
    Failed,
    Closed,
    Interrupted,
}

pub(crate) struct Attempt<'a> {
    sink: Option<&'a Sink>,
    data: Update,
    start: Instant,
    live: Arc<()>,
    counters: Option<(Arc<AtomicU64>, Arc<AtomicU64>)>,
}
impl<'a> Attempt<'a> {
    pub fn begin(
        sink: Option<&'a Sink>,
        protocol: &'static str,
        target: &TargetAddr,
        route: Action,
        peer: SocketAddr,
        local: Option<SocketAddr>,
    ) -> Self {
        let live = Arc::new(());
        let host = match &target.host {
            Host::Ip(ip) => ip.to_string(),
            Host::Domain(d)
                if d.len() <= 253
                    && d.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) =>
            {
                d.to_ascii_lowercase()
            }
            _ => "Unavailable".into(),
        };
        let data = Update {
            link: None,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            protocol,
            host,
            port: target.port,
            route,
            started: SystemTime::now(),
            elapsed_ms: 0,
            phase: Phase::Connecting,
            up: 0,
            down: 0,
            sockets: local.map(|l| (peer, l, Arc::downgrade(&live))),
        };
        let mut a = Self {
            sink,
            data,
            start: Instant::now(),
            live,
            counters: None,
        };
        a.emit();
        a.data.phase = if route == Action::Reject {
            Phase::Blocked
        } else {
            Phase::Failed
        };
        a
    }
    fn emit(&mut self) {
        if let Some(send) = self.sink {
            let d = &mut self.data;
            send(Update {
                link: d.link,
                id: d.id,
                protocol: d.protocol,
                host: d.host.clone(),
                port: d.port,
                route: d.route,
                started: d.started,
                elapsed_ms: self.start.elapsed().as_millis() as u64,
                phase: d.phase,
                up: d.up,
                down: d.down,
                sockets: d.sockets.take(),
            });
        }
    }
    pub fn opened(&mut self, up: Arc<AtomicU64>, down: Arc<AtomicU64>, link: Option<usize>) {
        self.data.link = link;
        self.counters = Some((up, down));
        self.data.phase = Phase::Open;
        self.emit();
        self.data.phase = Phase::Interrupted;
    }
    pub fn end(&mut self, up: u64, down: u64, ok: bool) {
        self.data.up = up;
        self.data.down = down;
        if ok {
            self.data.phase = Phase::Closed;
        }
    }
}
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Some((up, down)) = &self.counters {
            self.data.up = up.load(Ordering::Relaxed);
            self.data.down = down.load(Ordering::Relaxed);
        }
        Arc::make_mut(&mut self.live);
        self.emit();
    }
}
