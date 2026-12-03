use std::fmt::{self, Write};

pub(crate) enum GateFailure {
    UncleanRun(usize),
    IncomparableRun(usize),
    Regression { index: usize, threshold: f64 },
}

impl fmt::Display for GateFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UncleanRun(index) => write!(f, "run {index} did not complete cleanly"),
            Self::IncomparableRun(index) => write!(f, "run {index} cannot be compared to baseline"),
            Self::Regression { index, threshold } => {
                write!(f, "run {index}: p95 increase exceeds {threshold}%")
            }
        }
    }
}

pub(crate) fn render(gate_requested: bool, failures: &[GateFailure]) -> String {
    let (mut health, mut comparability, mut threshold) =
        (String::new(), String::new(), String::new());
    for failure in failures {
        let details = match failure {
            GateFailure::UncleanRun(_) => &mut health,
            GateFailure::IncomparableRun(_) => &mut comparability,
            GateFailure::Regression { .. } => &mut threshold,
        };
        // Only the fixed phrases and numeric values in GateFailure can reach XML.
        writeln!(details, "{failure}").unwrap();
    }
    let cases = [
        ("run-health", health),
        ("baseline-comparability", comparability),
        ("p95-threshold", threshold),
    ];
    let failure_count = cases
        .iter()
        .filter(|(_, details)| !details.is_empty())
        .count();
    let skipped = if gate_requested { 0 } else { cases.len() };
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites>\n  \
         <testsuite name=\"wsgator.trend\" tests=\"{}\" failures=\"{failure_count}\" errors=\"0\" skipped=\"{skipped}\">\n",
        cases.len()
    );
    for (name, details) in cases {
        write!(
            xml,
            "    <testcase classname=\"wsgator.trend\" name=\"{name}\">"
        )
        .unwrap();
        if !gate_requested {
            xml.push_str("<skipped message=\"No trend threshold requested\"/>");
        } else if !details.is_empty() {
            write!(xml, "<failure>{}</failure>", details.trim_end()).unwrap();
        }
        xml.push_str("</testcase>\n");
    }
    xml.push_str("  </testsuite>\n</testsuites>\n");
    xml
}
