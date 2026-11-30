//! Windows TCP port-exclusion inspection.

use mt_service::TcpPortRange;

/// Parse the numeric start/end columns from `netsh` output.
///
/// Header text and optional `*` markers are ignored; malformed or reversed
/// ranges are discarded rather than treated as valid exclusions.
pub fn parse_excluded_tcp_port_ranges(output: &str) -> Vec<TcpPortRange> {
    let mut ranges: Vec<_> = output
        .lines()
        .filter_map(|line| {
            let mut ports = line
                .split_whitespace()
                .filter_map(|word| word.parse::<u16>().ok());
            let start = ports.next()?;
            let end = ports.next()?;
            (start <= end).then_some(TcpPortRange { start, end })
        })
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.dedup();
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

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
            vec![
                TcpPortRange {
                    start: 5357,
                    end: 5357
                },
                TcpPortRange {
                    start: 50000,
                    end: 50010
                }
            ]
        );
    }

    #[test]
    fn ignores_malformed_and_reversed_ranges() {
        let output = "Start Port End Port\nabc 10\n10 9\n70000 70001\n";
        assert!(parse_excluded_tcp_port_ranges(output).is_empty());
    }
}
