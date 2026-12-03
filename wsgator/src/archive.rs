//! Read-only index of local wsGator JSON reports.

use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

pub const MAX_ARCHIVE_FILES: usize = 100;
const MAX_DIRECTORY_ENTRIES: usize = 20_000;
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveStatus {
    Completed,
    Incomplete,
    Failed,
    Interrupted,
}

impl ArchiveStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Completed => "OK",
            Self::Incomplete => "INCOMPLETE",
            Self::Failed => "FAILED",
            Self::Interrupted => "INTERRUPTED",
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct ArchiveEntry {
    /// Escaped basename for display. It may differ from the actual path component.
    pub file_name: String,
    pub(crate) source_path: PathBuf,
    pub status: ArchiveStatus,
    pub connected: u64,
    pub requested_connections: u32,
    pub error_count: u128,
    pub heartbeat_p95_ms: Option<f64>,
}

#[derive(Deserialize)]
struct ReportFields {
    schema_version: u32,
    interrupted: bool,
    connected: u64,
    requested_connections: u32,
    errors: BTreeMap<String, u64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    ping_rtt: Option<PingRtt>,
}

#[derive(Deserialize)]
struct PingRtt {
    samples: u64,
    p95_ms: f64,
}

/// Lists schema-v1 reports in ascending basename order, with no recursion.
/// The first `min(max_files, MAX_ARCHIVE_FILES)` regular JSON candidates count
/// toward the limit, including oversized and unreadable reports. Filtering for
/// failed or interrupted runs is applied within that selection.
///
/// Use a local directory whose path and ancestors remain stable during the scan.
/// Directory errors are returned by kind, without paths. Unsupported entries
/// and individual file errors are skipped.
pub fn list_archive(
    directory: &Path,
    max_files: usize,
    problems_only: bool,
) -> io::Result<Vec<ArchiveEntry>> {
    let max_files = max_files.min(MAX_ARCHIVE_FILES);
    let directory: PathBuf = directory.components().collect();
    let kind_only = |err: io::Error| io::Error::from(err.kind());
    if !fs::symlink_metadata(&directory)
        .map_err(kind_only)?
        .is_dir()
    {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mut names = BTreeSet::new();
    if max_files == 0 {
        return Ok(Vec::new());
    }
    for (index, entry) in fs::read_dir(&directory).map_err(kind_only)?.enumerate() {
        if index == MAX_DIRECTORY_ENTRIES {
            return Err(io::Error::other("more than 20,000 directory entries"));
        }
        let entry = entry.map_err(kind_only)?;
        let name = entry.file_name();
        if Path::new(&name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && let Ok(name) = name.into_string()
        {
            names.insert(name);
            if names.len() > max_files {
                names.pop_last();
            }
        }
    }

    Ok(names
        .into_iter()
        .filter_map(|name| read_entry(&directory.join(&name), &name))
        .filter(|entry| !problems_only || entry.status != ArchiveStatus::Completed)
        .collect())
}

fn read_entry(path: &Path, name: &str) -> Option<ArchiveEntry> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_REPORT_BYTES as u64 {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    // On the common Linux and macOS targets, also guard against replacement
    // with a symlink or FIFO between the metadata check and open.
    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000 | 0o4000); // O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o100000 | 0o4000); // O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x100 | 0x4); // O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }

    let mut bytes = Vec::new();
    file.take(MAX_REPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_REPORT_BYTES {
        return None;
    }
    let report: ReportFields = serde_json::from_slice(&bytes).ok()?;
    let heartbeat_p95_ms = report
        .ping_rtt
        .filter(|rtt| rtt.samples > 0)
        .map(|rtt| rtt.p95_ms);
    if report.schema_version != 1
        || report.requested_connections == 0
        || report.connected > u64::from(report.requested_connections)
        || heartbeat_p95_ms.is_some_and(|ms| !ms.is_finite() || ms < 0.0)
    {
        return None;
    }

    let status = if report.interrupted {
        ArchiveStatus::Interrupted
    } else if report.errors.values().any(|&count| count > 0) {
        ArchiveStatus::Failed
    } else if report.connected < u64::from(report.requested_connections) {
        ArchiveStatus::Incomplete
    } else {
        ArchiveStatus::Completed
    };
    let file_name = name.chars().flat_map(char::escape_default).collect();
    Some(ArchiveEntry {
        file_name,
        source_path: path.to_owned(),
        status,
        connected: report.connected,
        requested_connections: report.requested_connections,
        error_count: report.errors.values().map(|&count| u128::from(count)).sum(),
        heartbeat_p95_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{
        env,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let path = env::temp_dir().join(format!(
                    "wsgator-archive-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(err) => panic!("could not create temp directory: {err}"),
                }
            }
        }

        fn write(&self, name: &str, value: &Value) {
            fs::write(self.0.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn report() -> Value {
        json!({
            "schema_version": 1,
            "interrupted": false,
            "connected": 4,
            "requested_connections": 4,
            "errors": {},
            "ping_rtt": null
        })
    }

    #[test]
    fn stable_order_and_problems_filter() {
        let dir = TempDir::new();
        let mut interrupted = report();
        interrupted["interrupted"] = json!(true);
        dir.write("z.json", &interrupted);
        dir.write("a.json", &report());
        let mut failed = report();
        failed["errors"] = json!({"handshake": 2, "pong_timeout": 1});
        failed["ping_rtt"] = json!({"samples": 2, "p95_ms": 8.5});
        dir.write("m.json", &failed);

        let entries = list_archive(&dir.0, MAX_ARCHIVE_FILES, false).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].file_name, "a.json");
        assert_eq!(entries[0].status, ArchiveStatus::Completed);
        assert_eq!(entries[0].heartbeat_p95_ms, None);
        assert_eq!(entries[1].file_name, "m.json");
        assert_eq!(entries[1].status, ArchiveStatus::Failed);
        assert_eq!(entries[1].error_count, 3);
        assert_eq!(entries[1].heartbeat_p95_ms, Some(8.5));
        assert_eq!(entries[2].file_name, "z.json");
        assert_eq!(entries[2].status, ArchiveStatus::Interrupted);
        assert_eq!(list_archive(&dir.0, 3, true).unwrap(), entries[1..]);
    }

    #[test]
    fn skips_malformed_future_and_nested_reports() {
        let dir = TempDir::new();
        fs::write(dir.0.join("bad.json"), b"{invalid").unwrap();
        let mut future = report();
        future["schema_version"] = json!(2);
        dir.write("future.json", &future);
        let mut invalid = report();
        invalid["ping_rtt"] = json!({"p95_ms": "invalid"});
        dir.write("invalid.json", &invalid);
        fs::create_dir(dir.0.join("nested.json")).unwrap();
        dir.write("nested.json/report.json", &report());
        dir.write("notes.txt", &report());
        dir.write("report.JSON", &report());
        let entries = list_archive(&dir.0, MAX_ARCHIVE_FILES, false).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name, "report.JSON");
    }

    #[test]
    fn summaries_omit_sensitive_values_and_escape_names() {
        let dir = TempDir::new();
        let mut value = report();
        value["target"] = json!("private-address");
        value["headers"] = json!({"Authorization": "private-header"});
        value["query"] = json!("private-query");
        value["subprotocol"] = json!("private-subprotocol");
        value["errors"] = json!({"private-error-category": u64::MAX, "other": 1});
        dir.write("rep\u{2066}ort.json", &value);

        let entries = list_archive(&dir.0, 1, false).unwrap();
        let entry = &entries[0];
        assert_eq!(entry.file_name, r"rep\u{2066}ort.json");
        assert_eq!((entry.connected, entry.requested_connections), (4, 4));
        assert_eq!(entry.error_count, u128::from(u64::MAX) + 1);
        assert!(!format!("{entries:?}").contains("private-"));
    }

    #[test]
    fn limits_candidates_and_bytes() {
        let dir = TempDir::new();
        let mut bytes = serde_json::to_vec(&report()).unwrap();
        bytes.resize(MAX_REPORT_BYTES, b' ');
        fs::write(dir.0.join("b.json"), &bytes).unwrap();
        bytes.push(b' ');
        fs::write(dir.0.join("a.json"), &bytes).unwrap();
        for i in 0..MAX_ARCHIVE_FILES {
            dir.write(&format!("c{i:03}.json"), &report());
        }

        assert!(list_archive(&dir.0, 0, false).unwrap().is_empty());
        assert!(list_archive(&dir.0, 1, false).unwrap().is_empty());
        let entries = list_archive(&dir.0, 2, false).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name, "b.json");
        let entries = list_archive(&dir.0, usize::MAX, false).unwrap();
        assert_eq!(entries.len(), MAX_ARCHIVE_FILES - 1);
        assert_eq!(entries.last().unwrap().file_name, "c097.json");
    }

    #[cfg(unix)]
    #[test]
    fn skips_links_and_escapes_terminal_controls() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new();
        let target = TempDir::new();
        target.write("target.json", &report());
        symlink(target.0.join("target.json"), dir.0.join("a.json")).unwrap();
        symlink(&target.0, dir.0.join("directory.json")).unwrap();
        dir.write("b\x1b[2J\n\\.json", &report());

        let entries = list_archive(&dir.0, 1, false).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name, r"b\u{1b}[2J\n\\.json");
        let root_link = dir.0.join("directory.json").join("");
        assert_eq!(
            list_archive(&root_link, 1, false).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
    }
}
