//! Windows TCP port-exclusion inspection.

use mt_service::TcpPortRange;

/// What a `netsh int ipv4 show excludedportrange` dump contained.
///
/// The distinction matters: an unrecognized dump (empty output, a localized
/// or future netsh format, nothing but invalid rows) must NEVER be read as
/// "no ports are excluded".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExclusionParse {
    /// The output was recognized as a netsh excluded-port-range table. The
    /// vector is sorted and de-duplicated; it is empty when Windows currently
    /// excludes no TCP ports.
    Ranges(Vec<TcpPortRange>),
    /// The output could not be recognized as a netsh excluded-port-range
    /// table. Treat exclusion information as UNAVAILABLE, not as empty.
    Unrecognized,
}

/// Parse the range rows out of `netsh` excluded-port-range output.
///
/// netsh shapes this output independently of locale: a `Start/End` column
/// header, a dashed separator line, then zero or more rows of exactly two
/// numbers (an optional trailing `*` marks a range another process pinned).
/// The parser is therefore structural, not textual:
///
/// - header/explanatory text (lines containing non-numeric words) is never a
///   port range;
/// - the dashed separator line is the REQUIRED table anchor: rows are only
///   accepted BELOW it. Numeric lines above it are not netsh structure
///   (real headers are text), so a bare numeric pair never becomes a range
///   on its own — `"5357 5357"` without a table is unrecognized output, and
///   a numeric pair sitting above the separator does not vouch for an
///   otherwise-rowless dump either;
/// - a separator with no valid rows below it means a successful scan that
///   found no exclusions;
/// - numeric-only lines below the separator that are not a valid
///   `start end` pair (a single number, three or more, values beyond u16,
///   or start > end) are corrupt rows: they never become ranges, and if NO
///   valid row exists they make the whole dump unrecognized;
/// - rows are sorted, exact duplicates are dropped, and overlapping rows are
///   both kept (containment checks remain correct for overlaps);
/// - empty output is unrecognized, not an empty scan.
pub fn parse_excluded_tcp_port_ranges(output: &str) -> ExclusionParse {
    let mut rows: Vec<TcpPortRange> = Vec::new();
    let mut saw_separator = false;
    let mut saw_corrupt_row = false;

    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.chars().all(|c| c == '-' || c.is_ascii_whitespace()) {
            saw_separator = true;
            continue;
        }
        let mut digits: Vec<&str> = Vec::new();
        let mut has_text = false;
        for token in line.split_whitespace() {
            if token == "*" {
                continue;
            }
            if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
                digits.push(token);
            } else {
                has_text = true;
            }
        }
        if has_text {
            continue;
        }
        // Rows are only meaningful BELOW the dashed separator that anchors
        // the table. A numeric-only line above it is not netsh structure —
        // netsh headers are text — so it never becomes a range, and (like a
        // corrupt row) it must not vouch for an otherwise-rowless dump.
        if !saw_separator {
            saw_corrupt_row = true;
            continue;
        }
        let parsed: Option<(u16, u16)> = if digits.len() == 2 {
            match (digits[0].parse::<u16>(), digits[1].parse::<u16>()) {
                (Ok(start), Ok(end)) if start <= end => Some((start, end)),
                _ => None,
            }
        } else {
            None
        };
        match parsed {
            Some((start, end)) => rows.push(TcpPortRange { start, end }),
            None => saw_corrupt_row = true,
        }
    }

    if !rows.is_empty() {
        rows.sort_by_key(|range| (range.start, range.end));
        rows.dedup();
        ExclusionParse::Ranges(rows)
    } else if saw_separator && !saw_corrupt_row {
        ExclusionParse::Ranges(Vec::new())
    } else {
        ExclusionParse::Unrecognized
    }
}

/// One executed `netsh int ipv4 show excludedportrange protocol=tcp`
/// attempt — the execution result is INJECTED, so the whole Windows
/// pipeline (run failure / non-zero exit / output parsing) is testable
/// without Windows or a real netsh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetshScan {
    /// netsh ran to completion: exit success flag, the rendered exit
    /// status (for the error message), stdout and stderr.
    Ran {
        success: bool,
        status: String,
        stdout: String,
        stderr: String,
    },
    /// netsh never produced output at all (spawn failure, timeout) — the
    /// message says which.
    Failed(String),
}

/// Map one executed netsh attempt to exclusion ranges.
///
/// Distinct, user-facing verdicts:
/// - `Ok(ranges)` — netsh exited 0 AND the output was recognized as an
///   exclusion table (possibly an EMPTY one: no exclusions right now);
/// - `Err` — the exclusion state is UNKNOWN: the run failed, netsh exited
///   non-zero, or the output was not a recognized table. A failed scan is
///   never surfaced as "no ports are excluded".
pub fn exclusion_ranges_from_netsh(scan: NetshScan) -> Result<Vec<TcpPortRange>, String> {
    match scan {
        NetshScan::Failed(why) => Err(why),
        NetshScan::Ran {
            success: false,
            status,
            stderr,
            ..
        } => {
            let detail = stderr.trim();
            Err(if detail.is_empty() {
                format!("netsh TCP port-exclusion check failed with {status}")
            } else {
                format!("netsh TCP port-exclusion check failed: {detail}")
            })
        }
        NetshScan::Ran {
            success: true,
            stdout,
            ..
        } => match parse_excluded_tcp_port_ranges(&stdout) {
            ExclusionParse::Ranges(ranges) => Ok(ranges),
            ExclusionParse::Unrecognized => Err(
                "netsh output was not recognized as a TCP port-exclusion table — exclusion state is UNKNOWN"
                    .to_string(),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start: u16, end: u16) -> TcpPortRange {
        TcpPortRange { start, end }
    }

    #[test]
    fn parses_and_normalizes_netsh_port_ranges() {
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
----------    --------
      5357        5357
     50000       50010     *
     50000       50010
";

        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(vec![range(5357, 5357), range(50000, 50010)])
        );
    }

    #[test]
    fn no_excluded_ranges_is_a_successful_empty_scan() {
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
----------    --------
";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(Vec::new())
        );
    }

    #[test]
    fn malformed_lines_are_skipped_but_valid_rows_survive() {
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
----------    --------
abc 10
      5357        5357
10 9
70000 70001
   2869  2869   *
";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(vec![range(2869, 2869), range(5357, 5357)])
        );
    }

    #[test]
    fn invalid_rows_without_valid_ones_are_unrecognized() {
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
----------    --------
10 9
70000 70001
";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Unrecognized
        );
    }

    #[test]
    fn empty_output_is_unrecognized() {
        assert_eq!(
            parse_excluded_tcp_port_ranges(""),
            ExclusionParse::Unrecognized
        );
        assert_eq!(
            parse_excluded_tcp_port_ranges("   \n\t\n"),
            ExclusionParse::Unrecognized
        );
    }

    #[test]
    fn unexpected_output_format_is_unrecognized() {
        assert_eq!(
            parse_excluded_tcp_port_ranges("The command completed successfully.\n"),
            ExclusionParse::Unrecognized
        );
        assert_eq!(
            parse_excluded_tcp_port_ranges("Start Port    End Port\n"),
            ExclusionParse::Unrecognized
        );
    }

    #[test]
    fn duplicates_are_removed_and_overlaps_are_both_kept() {
        let output = "\
----------
     50000       50010
     50000       50010
     50000       50059
     40000       40100
     40000       40100
";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(vec![
                range(40000, 40100),
                range(50000, 50010),
                range(50000, 50059),
            ])
        );
    }

    #[test]
    fn whitespace_and_marker_variations_parse() {
        let output = "\r\n\tStart\tPort\tEnd\tPort\r\n----------    --------\r\n\t5357\t5357\t*\r\n  2869   2869\r\n";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(vec![range(2869, 2869), range(5357, 5357)])
        );
    }

    #[test]
    fn range_boundaries_are_inclusive() {
        let scan = ExclusionParse::Ranges(vec![range(50000, 50010)]);
        let ExclusionParse::Ranges(ranges) = scan else {
            panic!("expected ranges");
        };
        assert!(ranges[0].contains(50000));
        assert!(ranges[0].contains(50010));
        assert!(!ranges[0].contains(49999));
        assert!(!ranges[0].contains(50011));
    }

    #[test]
    fn a_single_number_is_never_a_range() {
        assert_eq!(
            parse_excluded_tcp_port_ranges("----------\n5357\n"),
            ExclusionParse::Unrecognized
        );
    }

    /// The defect this pins: a bare numeric pair is NOT a range when the
    /// table separator never appeared. `5357 5357` must not be read as an
    /// exclusion (and therefore as a "successful" scan) on its own.
    #[test]
    fn numeric_pairs_without_a_separator_are_not_ranges() {
        assert_eq!(
            parse_excluded_tcp_port_ranges("5357 5357\n"),
            ExclusionParse::Unrecognized
        );
        assert_eq!(
            parse_excluded_tcp_port_ranges("5357 5357\n     50000       50010\n"),
            ExclusionParse::Unrecognized
        );
        assert_eq!(
            parse_excluded_tcp_port_ranges("5357 5357  *\n"),
            ExclusionParse::Unrecognized
        );
    }

    /// A numeric pair ABOVE the separator is not a table row either: only
    /// rows below the anchor count, and a stray pair must not vouch for an
    /// otherwise-rowless dump as a "successful empty scan".
    #[test]
    fn numeric_pairs_above_the_separator_are_not_ranges() {
        // Real header text, a stray numeric pair, then a real table row:
        // only the row below the separator is accepted.
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
      5357        5357
----------    --------
     50000       50010     *
";
        assert_eq!(
            parse_excluded_tcp_port_ranges(output),
            ExclusionParse::Ranges(vec![range(50000, 50010)])
        );

        // A stray pair above the separator with NO valid row below it is
        // unrecognized — never a successful empty scan.
        assert_eq!(
            parse_excluded_tcp_port_ranges("      5357        5357\n----------\n"),
            ExclusionParse::Unrecognized
        );
    }

    /// Real `netsh` output on an actual Windows machine: the parse must be
    /// recognized either way and must never depend on WHICH ranges this
    /// machine currently excludes. `show` needs no elevation.
    #[cfg(windows)]
    #[test]
    fn real_netsh_output_parses_or_is_honestly_unrecognized() {
        let output = std::process::Command::new("netsh")
            .args(["int", "ipv4", "show", "excludedportrange", "protocol=tcp"])
            .output()
            .expect("netsh exists on Windows");
        assert!(output.status.success(), "netsh exited: {}", output.status);
        match parse_excluded_tcp_port_ranges(&String::from_utf8_lossy(&output.stdout)) {
            ExclusionParse::Ranges(_) => {}
            ExclusionParse::Unrecognized => {
                panic!("live netsh output was not recognized — parser shape drifted")
            }
        }
    }

    // ------------------------------------------------------------------
    // netsh pipeline (injected attempts — run on every platform, no
    // Windows or real netsh required)
    // ------------------------------------------------------------------

    fn ran(stdout: &str) -> NetshScan {
        NetshScan::Ran {
            success: true,
            status: "exit code: 0".to_string(),
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    /// A successful exit with a real, pinned (`*`) multi-range table maps
    /// to the sorted ranges — one entry per range, `*` markers ignored.
    #[test]
    fn netsh_pipeline_maps_pinned_and_multiple_ranges() {
        let output = "\
Protocol tcp Port Exclusion Ranges
Start Port    End Port
----------    --------
      5357        5357     *
     50000       50010
     49152       49400     *
";
        assert_eq!(
            exclusion_ranges_from_netsh(ran(output)),
            Ok(vec![
                range(5357, 5357),
                range(49152, 49400),
                range(50000, 50010)
            ])
        );
    }

    /// Unexpected but legitimate formatting (tabs, CRLF, extra spacing)
    /// still parses through the pipeline.
    #[test]
    fn netsh_pipeline_accepts_formatting_variations() {
        let output = "\r\nProtocol tcp Port Exclusion Ranges\r\nStart Port    End Port\r\n----------    --------\r\n\t2869\t\t2869\t*\r\n   50000   50010\r\n";
        assert_eq!(
            exclusion_ranges_from_netsh(ran(output)),
            Ok(vec![range(2869, 2869), range(50000, 50010)])
        );
    }

    /// A successful exit over an EMPTY table is a scan that found no
    /// exclusions — Ok(vec![]) — distinct from every failure below.
    #[test]
    fn netsh_pipeline_distinguishes_no_exclusions_from_failures() {
        assert_eq!(
            exclusion_ranges_from_netsh(ran(
                "Protocol tcp Port Exclusion Ranges\nStart Port    End Port\n----------    --------\n"
            )),
            Ok(Vec::new())
        );
    }

    /// Empty command output on a successful exit is an UNKNOWN state —
    /// never "no exclusions".
    #[test]
    fn netsh_pipeline_empty_output_is_unknown_not_empty() {
        assert!(exclusion_ranges_from_netsh(ran(""))
            .unwrap_err()
            .contains("not recognized"));
        assert!(exclusion_ranges_from_netsh(ran("   \n\r\n"))
            .unwrap_err()
            .contains("not recognized"));
    }

    /// A never-completed run (timeout / spawn failure) is a plain error
    /// carrying the injected reason.
    #[test]
    fn netsh_pipeline_timeout_and_spawn_failure_are_errors() {
        assert_eq!(
            exclusion_ranges_from_netsh(NetshScan::Failed(
                "netsh TCP port-exclusion check timed out".to_string()
            )),
            Err("netsh TCP port-exclusion check timed out".to_string())
        );
        let spawn = exclusion_ranges_from_netsh(NetshScan::Failed(
            "could not run netsh TCP port-exclusion check: program not found".to_string(),
        ));
        assert!(spawn.unwrap_err().contains("program not found"));
    }

    /// A non-zero exit status is a failed scan whether or not netsh
    /// printed a reason — the exclusion state cannot be trusted.
    #[test]
    fn netsh_pipeline_nonzero_exit_is_an_error() {
        let no_detail = exclusion_ranges_from_netsh(NetshScan::Ran {
            success: false,
            status: "exit code: 1".to_string(),
            stdout: String::new(),
            stderr: String::new(),
        });
        assert!(no_detail.unwrap_err().contains("failed with exit code: 1"));

        let with_detail = exclusion_ranges_from_netsh(NetshScan::Ran {
            success: false,
            status: "exit code: 1".to_string(),
            stdout: String::new(),
            stderr: "The parameter is incorrect.\n".to_string(),
        });
        assert!(with_detail
            .unwrap_err()
            .contains("The parameter is incorrect."));
    }

    /// Unrecognized successful output (a future or localized shape) and
    /// malformed output (corrupt rows only) are both UNKNOWN states.
    #[test]
    fn netsh_pipeline_unrecognized_and_malformed_output_are_errors() {
        assert!(
            exclusion_ranges_from_netsh(ran("The command completed successfully.\n"))
                .unwrap_err()
                .contains("not recognized")
        );
        assert!(exclusion_ranges_from_netsh(ran(
            "Start Port    End Port\n----------    --------\n10 9\n70000 70001\n"
        ))
        .unwrap_err()
        .contains("not recognized"));
    }

    /// A bare numeric pair on a successful exit never reaches the UI as
    /// a "successful scan that excludes 5357" — end to end.
    #[test]
    fn netsh_pipeline_rejects_ranges_without_a_table() {
        assert!(exclusion_ranges_from_netsh(ran("5357 5357\n"))
            .unwrap_err()
            .contains("not recognized"));
    }
}
