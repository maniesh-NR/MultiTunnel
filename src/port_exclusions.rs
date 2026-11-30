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
/// - a dashed separator line anchors the table shape — a separator with no
///   valid rows means a successful scan that found no exclusions;
/// - numeric-only lines that are not a valid `start end` pair (a single
///   number, three or more, values beyond u16, or start > end) are corrupt
///   rows: they never become ranges, and if NO valid row exists they make
///   the whole dump unrecognized;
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
}
