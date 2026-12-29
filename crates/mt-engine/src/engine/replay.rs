//! The default trace is synthetic. An opt-in private replay reads the owner's
//! preserved file locally and reports only counts and elapsed times.
use super::*;
use std::collections::HashSet;

fn embedded_us(line: &str) -> u64 {
    let value = line.split_ascii_whitespace().nth(1).unwrap();
    let (hms, us) = value.split_once('.').unwrap();
    assert_eq!(us.len(), 6);
    let seconds = hms
        .split(':')
        .fold(0u64, |v, part| v * 60 + part.parse::<u64>().unwrap());
    seconds * 1_000_000 + us.parse::<u64>().unwrap()
}

#[test]
fn replay_production_detector_at_microsecond_resolution() {
    let times = [
        "18:12:14.856878",
        "18:12:14.995410",
        "18:13:25.692982",
        "18:13:27.704855",
        "18:13:36.472679",
    ];
    let private = std::env::var_os("MT_TEST_RECOVERY_REPLAY");
    let input = match &private {
        Some(path) => std::fs::read_to_string(path).expect("read local replay input"),
        None => times
            .iter()
            .enumerate()
            .map(|(n, time)| {
                let chatter = if n > 1 {
                    "local connection accepted\n"
                } else {
                    ""
                };
                format!("{chatter}2000/01/01 {time} [Info] [{n}] {BIND_FAIL_SIGNATURE}\n")
            })
            .collect(),
    };
    let state = Arc::new(Mutex::new(LiveState::default()));
    let base = Instant::now();
    let mut ids = HashSet::new();
    let mut failures = Vec::new();
    let mut streak = 0;
    let mut longest = 0;
    let mut trip = None;
    let mut clock = 0;
    let mut lines = 0;
    for line in input.lines() {
        lines += 1;
        if line.contains(BIND_FAIL_SIGNATURE) {
            let id = parse_conn_id(line).expect("missing numeric connection identifier");
            assert!(ids.insert(id), "repeated identifier on line {lines}");
            let ts = embedded_us(line);
            failures.push(ts);
            clock = ts - failures[0];
            streak += 1;
            longest = longest.max(streak);
        } else {
            streak = 0;
        }
        note_child_line_at(&state, line, base + Duration::from_micros(clock));
        if lock(&state).bind_broken && trip.is_none() {
            trip = Some((failures.len(), clock, clock - (failures[2] - failures[0])));
        }
    }
    for (ts, expected) in failures.iter().zip(times) {
        assert_eq!(*ts, embedded_us(&format!("date {expected}")));
    }
    assert_eq!(longest, 2);
    assert_eq!(ids.len(), if private.is_some() { 307 } else { 5 });
    assert_eq!(trip, Some((5, 81_615_801, 10_779_697)));
    println!("E91 replay lines={lines} matches={} distinct={} longest={longest} trip={trip:?} units=microseconds", failures.len(), ids.len());
}

#[test]
fn unknown_or_malformed_ids_never_manufacture_distinct_connections() {
    let mut st = LiveState::default();
    let now = Instant::now();
    for prefix in [
        "",
        "[Info]",
        "[Warning] []",
        "[Info] [2x] [3]",
        "[Info] [+5]",
        "[Info] [18446744073709551616]",
        "[Info] [１２]",
        "[Info] [7",
        "outbound retry [34]",
        "2026/12/01 12:01:22 proxy [34]",
        "2026/12/01 12:01:22.bad [Info] [34]",
    ] {
        assert!(failure_id(&format!("{prefix} {BIND_FAIL_SIGNATURE} [17]")).is_none());
    }
    for prefix in ["[Info] [01]", "[Warning] [1]", "[Error] [001]"] {
        let id = failure_id(&format!("{prefix} {BIND_FAIL_SIGNATURE}")).unwrap();
        assert!(!record_failure(&mut st, 0, id, now));
    }
    assert_eq!(st.bind_failures.len(), 1);
    // A retry fragment does not renew the original failure's lease.
    assert!(!record_failure(
        &mut st,
        0,
        "1".into(),
        now + Duration::from_secs(29)
    ));
    assert!(!record_failure(
        &mut st,
        0,
        "2".into(),
        now + Duration::from_secs(31)
    ));
    assert_eq!(st.bind_failures.len(), 1);
    assert_eq!(st.bind_failures[0].1, "2");
}

#[test]
fn inclusive_boundary_latches_once_and_ignores_previous_generation() {
    let mut eth = LiveState::default();
    let mut wifi = LiveState::default();
    let now = Instant::now();
    let threshold = now + Duration::from_secs(30);
    assert!(!record_failure(&mut wifi, 0, "1".into(), now));
    for id in 1..=2 {
        assert!(!record_failure(&mut eth, 0, id.to_string(), now));
    }
    assert!(record_failure(&mut eth, 0, "3".into(), threshold));
    for id in 4..1000 {
        assert!(!record_failure(&mut eth, 0, id.to_string(), threshold));
    }
    assert!(!wifi.bind_broken);
    assert_eq!(wifi.bind_failures.len(), 1);
    let replacement = eth.begin_generation();
    for id in 1..=10 {
        assert!(!record_failure(&mut eth, 0, id.to_string(), threshold));
    }
    assert!(eth.bind_failures.is_empty());
    assert!(!record_failure(&mut eth, replacement, "1".into(), now));
    assert!(!record_failure(&mut eth, replacement, "2".into(), now));
    assert!(!record_failure(
        &mut eth,
        replacement,
        "3".into(),
        threshold + Duration::from_micros(1)
    ));
    assert_eq!(eth.bind_failures.len(), 1);
}
