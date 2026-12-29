use mt_net::{
    activity::{Phase, Sink},
    Action,
};
use mt_service::activity::{History, Record, Status};
use std::sync::{Arc, Mutex};

// Process-local pseudonyms avoid retaining user-defined profile labels or IDs.
pub fn label(kind: &str, id: &str) -> Arc<str> {
    use std::{
        hash::{BuildHasher, RandomState},
        sync::OnceLock,
    };
    static HASH: OnceLock<RandomState> = OnceLock::new();
    format!(
        "{kind} {:08x}",
        HASH.get_or_init(RandomState::new).hash_one(id) as u32
    )
    .into()
}
pub fn sink(
    history: Arc<Mutex<History>>,
    session: u64,
    profile: Arc<str>,
    adapters: Vec<Option<Arc<str>>>,
) -> Sink {
    #[cfg(windows)]
    let requests = windows::worker(history.clone());
    Arc::new(move |e| {
        let status = match e.phase {
            Phase::Connecting => Status::Connecting,
            Phase::Open => Status::Open,
            Phase::Blocked => Status::Blocked,
            Phase::Failed => Status::Failed,
            Phase::Interrupted => Status::Interrupted,
            Phase::Closed => Status::Closed,
        };
        let route = match e.route {
            Action::Proxy => "Tunnel",
            Action::Direct => "Direct",
            Action::Reject => "Blocked",
        };
        let row = Record {
            profile: (e.route == Action::Proxy).then(|| profile.clone()),
            adapter: e.link.and_then(|i| adapters.get(i).cloned().flatten()),
            session,
            id: e.id,
            started: e
                .started
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            sequence: 0,
            elapsed_ms: e.elapsed_ms,
            app: None,
            attribution: mt_service::activity::Attribution::Unknown,
            host: e.host,
            port: e.port,
            protocol: e.protocol,
            route,
            status,
            up: e.up,
            down: e.down,
        };
        if let Ok(mut h) = history.lock() {
            h.update(row);
        }
        #[cfg(windows)]
        if let Some((peer, local, live)) = e.sockets {
            if peer.ip().is_loopback() && local.ip().is_loopback() {
                let _ = requests.try_send((e.id, peer, local, live, e.started));
            }
        }
    })
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        net::{IpAddr, SocketAddr},
        sync::{mpsc, Weak},
        time::SystemTime,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        NetworkManagement::IpHelper::*,
        Networking::WinSock::{AF_INET, AF_INET6},
        System::Threading::*,
    };
    type Request = (u64, SocketAddr, SocketAddr, Weak<()>, SystemTime);
    pub(super) fn worker(history: Arc<Mutex<History>>) -> mpsc::SyncSender<Request> {
        let (tx, rx) = mpsc::sync_channel::<Request>(128);
        let _ = std::thread::Builder::new()
            .name("activity-owner".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let batch: Vec<_> = std::iter::once(first)
                        .chain(rx.try_iter().take(127))
                        .filter(|r| r.3.strong_count() != 0)
                        .collect();
                    for v6 in [false, true] {
                        if !batch.iter().any(|r| r.1.is_ipv6() == v6) {
                            continue;
                        }
                        let Some(table) = table(v6) else { continue };
                        for (id, client, listener, live, start) in
                            batch.iter().filter(|r| r.1.is_ipv6() == v6)
                        {
                            if live.strong_count() == 0 {
                                continue;
                            }
                            if let Some(pid) = owner(&table, *client, *listener) {
                                if let Some(app) = image(pid, *start) {
                                    if live.strong_count() != 0 {
                                        if let Ok(mut h) = history.lock() {
                                            h.attribute(*id, app);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            });
        tx
    }
    fn table(v6: bool) -> Option<Vec<u32>> {
        let af = if v6 { AF_INET6 } else { AF_INET } as u32;
        let mut n = 0;
        // SAFETY: query size first. Supply a DWORD-aligned buffer and reject
        // growth races, malformed counts and tables larger than 4 MiB.
        unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut n,
                0,
                af,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            );
            if !(4..=4194304).contains(&n) {
                return None;
            }
            let mut data = vec![0u32; (n as usize).div_ceil(4)];
            (GetExtendedTcpTable(
                data.as_mut_ptr().cast(),
                &mut n,
                0,
                af,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            ) == 0)
                .then_some(data)
        }
    }
    fn owner(data: &[u32], client: SocketAddr, listener: SocketAddr) -> Option<u32> {
        let (&count, body) = data.split_first()?;
        let port = |p: u32| u16::from_be(p as u16);
        // MIB_TCPROW_OWNER_PID and MIB_TCP6ROW_OWNER_PID contain only
        // DWORDs and 16-byte addresses. Ports are in network order.
        let words = if client.is_ipv6() { 14 } else { 6 };
        let ipv6 = |a: &[u32]| {
            let mut ip = [0; 16];
            for i in 0..4 {
                let dst = &mut ip[i * 4..i * 4 + 4];
                let w = a[i];
                dst.copy_from_slice(&w.to_ne_bytes());
            }
            IpAddr::from(ip)
        };
        for r in body
            .get(..(count as usize).checked_mul(words)?)?
            .chunks_exact(words)
        {
            let (src, dst, state, pid) = if words == 6 {
                (
                    SocketAddr::new(r[1].to_ne_bytes().into(), port(r[2])),
                    SocketAddr::new(r[3].to_ne_bytes().into(), port(r[4])),
                    r[0],
                    r[5],
                )
            } else {
                if r[4] != 0 || r[10] != 0 {
                    continue;
                }
                (
                    SocketAddr::new(ipv6(r), port(r[5])),
                    SocketAddr::new(ipv6(&r[6..]), port(r[11])),
                    r[12],
                    r[13],
                )
            };
            if state == 5 && src == client && dst == listener && pid != std::process::id() {
                return Some(pid);
            }
        }
        None
    }
    fn image(pid: u32, start: SystemTime) -> Option<(String, u32, u64)> {
        let mut name = [0u16; 1024];
        let mut n = name.len() as u32;
        let mut created = FILETIME::default();
        // SAFETY: query-only handle, writable stack buffers, closed before returning.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let ok = GetProcessTimes(
                h,
                &mut created,
                &mut FILETIME::default(),
                &mut FILETIME::default(),
                &mut FILETIME::default(),
            ) != 0
                && QueryFullProcessImageNameW(h, 0, name.as_mut_ptr(), &mut n) != 0;
            CloseHandle(h);
            if !ok {
                return None;
            }
        }
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        let accepted = start
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_nanos()
            / 100
            + 116444736000000000;
        if u128::from(ticks) > accepted {
            return None;
        }
        let path = String::from_utf16(&name[..n as usize]).ok()?;
        let base = std::path::Path::new(&path).file_name()?.to_str()?;
        if base.len() > 128 || base.chars().any(char::is_control) {
            return None;
        }
        Some((base.into(), pid, ticks))
    }
    #[test]
    fn client_tuple_only() {
        let a = "127.0.0.1:1122".parse::<SocketAddr>().unwrap();
        let b = "127.0.0.1:3344".parse::<SocketAddr>().unwrap();
        let ip = u32::from_ne_bytes([127, 0, 0, 1]);
        let row = [
            1,
            5,
            ip,
            a.port().to_be() as u32,
            ip,
            b.port().to_be() as u32,
            12345,
        ];
        assert_eq!(owner(&row, a, b), Some(12345));
        assert_eq!(owner(&row, b, a), None);
        assert_eq!(owner(&row[..6], a, b), None);
        let v6 = "[::1]:1122".parse::<SocketAddr>().unwrap();
        let dst = "[::1]:3344".parse::<SocketAddr>().unwrap();
        let word = u32::from_ne_bytes([0, 0, 0, 1]);
        let mut v = [
            1, 0, 0, 0, word, 0, row[3], 0, 0, 0, word, 0, row[5], 5, 12345,
        ];
        assert_eq!(owner(&v, v6, dst), Some(12345));
        v[13] = 11;
        assert_eq!(owner(&v, v6, dst), None);
    }

    /// E86 live ground truth: a separate process connects to a loopback
    /// listener; the production owner() matcher must return that child's
    /// PID for the exact client->listener tuple and image() must resolve its
    /// executable. Non-loopback tuples must never match.
    #[test]
    fn live_child_owner_is_observed_for_loopback_tuple() {
        use std::net::TcpListener;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let listener_addr = listener.local_addr().unwrap();
        let script = format!(
            "$c=New-Object Net.Sockets.TcpClient; $c.Connect('127.0.0.1', {}); Start-Sleep -Seconds 15; $c.Close()",
            listener_addr.port()
        );
        let mut child = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn powershell child");
        let start = SystemTime::now();
        let (_stream, client_addr) = listener.accept().expect("accept child connection");
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut found = None;
        while Instant::now() < deadline {
            if let Some(t) = table(false) {
                if let Some(pid) = owner(&t, client_addr, listener_addr) {
                    if pid == child.id() {
                        found = Some((pid, t));
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let result = found.map(|(pid, t)| {
            let app = image(pid, start);
            let non_loop = "192.0.2.1:4567".parse::<SocketAddr>().unwrap();
            let wrong = owner(&t, non_loop, listener_addr);
            (app, wrong)
        });
        let _ = child.kill();
        let _ = child.wait();
        let (app, wrong) = result.expect("child PID never appeared in owner table");
        let (name, pid, ticks) = app.expect("child image resolution failed");
        assert_eq!(pid, child.id());
        assert!(ticks > 0);
        assert!(
            name.eq_ignore_ascii_case("powershell.exe") || name.eq_ignore_ascii_case("pwsh.exe"),
            "unexpected child image: {name}"
        );
        assert_eq!(wrong, None);
    }
}
