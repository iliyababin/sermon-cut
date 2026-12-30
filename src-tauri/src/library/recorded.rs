//! When a recording was made, for matching it to a service in Planning
//! Center. From the best source there is:
//!
//! 1. the file name: OBS names recordings `YYYY-MM-DD HH-MM-SS` in the
//!    computer's local time;
//! 2. the container's `creation_time` tag (UTC), as ffprobe reads it;
//! 3. the file's modification time (when the recording ended, at worst).
//!
//! A video downloaded from YouTube gets YouTube's time instead (see
//! `from_youtube`): its file was made by the download.

use chrono::{DateTime, FixedOffset, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;

/// Where `Entry::recorded_at` came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordedFrom {
    FileName,
    Metadata,
    Modified,
    /// A downloaded video's: when its YouTube livestream started (or the
    /// video was published), as yt-dlp reports it.
    #[serde(rename = "youtube")]
    YouTube,
}

/// When a downloaded video was recorded, from yt-dlp's details: the
/// livestream's start (`release_timestamp`), else when it was published
/// (`timestamp`), in this computer's time zone.
pub fn from_youtube(release_timestamp: Option<i64>, timestamp: Option<i64>) -> Option<DateTime<FixedOffset>> {
    let secs = release_timestamp.or(timestamp).filter(|s| *s > 0)?;
    Some(DateTime::from_timestamp(secs, 0)?.with_timezone(&Local).fixed_offset())
}

/// A date and time in a file name: `2026-12-22 19-31-05` (OBS's default),
/// also with `_`, `T` or `.` between the parts. Not part of a longer number.
static NAMED_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^0-9])(\d{4})-(\d{2})-(\d{2})[ _T.](\d{2})[-.](\d{2})[-.](\d{2})(?:[^0-9]|$)").expect("valid pattern")
});

/// The local date and time a file name gives, if it gives one that exists.
pub fn time_in_name(name: &str) -> Option<NaiveDateTime> {
    let c = NAMED_TIME.captures(name)?;
    let n = |i: usize| c[i].parse::<u32>().ok();
    let date = NaiveDate::from_ymd_opt(c[1].parse().ok()?, n(2)?, n(3)?)?;
    date.and_hms_opt(n(4)?, n(5)?, n(6)?)
}

/// A local time on `tz`'s clock as an instant. A time that happens twice
/// (the hour the clocks go back) is the first; one that never happens (the
/// hour they go forward) is read an hour later, as a clock that wasn't
/// changed yet would show it.
pub fn local_to_instant<Tz: TimeZone>(naive: NaiveDateTime, tz: &Tz) -> Option<DateTime<FixedOffset>> {
    let at = |n: NaiveDateTime| match tz.from_local_datetime(&n) {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => Some(t.fixed_offset()),
        LocalResult::None => None,
    };
    at(naive).or_else(|| at(naive + chrono::Duration::hours(1)))
}

/// The `creation_time` tag ffprobe printed, if it's a real time (cameras
/// that were never set write 1904 or 1970).
pub fn parse_creation_time(text: &str) -> Option<DateTime<Utc>> {
    let t = DateTime::parse_from_rfc3339(text.trim()).ok()?.with_timezone(&Utc);
    (t.timestamp() > 946_684_800).then_some(t)
}

/// When the recording `name` was made, from its name alone (local time).
pub fn from_name(name: &str) -> Option<DateTime<FixedOffset>> {
    local_to_instant(time_in_name(name)?, &Local)
}

/// When the recording at `path` was made, and where that came from. The
/// file name first; then the container's tag (an ffprobe run) when
/// `probe`; then `mtime_ms`. Blocking.
pub fn find(path: &Path, mtime_ms: i64, probe: bool) -> Option<(DateTime<FixedOffset>, RecordedFrom)> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if let Some(t) = from_name(&name) {
        return Some((t, RecordedFrom::FileName));
    }
    if probe {
        if let Some(t) = probe_creation_time(path) {
            return Some((t.with_timezone(&Local).fixed_offset(), RecordedFrom::Metadata));
        }
    }
    let t = Local.timestamp_millis_opt(mtime_ms).single()?;
    (mtime_ms > 0).then(|| (t.fixed_offset(), RecordedFrom::Modified))
}

/// ffprobe's reading of the container's `creation_time` tag. Gives up
/// after 20 seconds, like the scan's own probe.
fn probe_creation_time(path: &Path) -> Option<DateTime<Utc>> {
    use std::process::Stdio;
    let mut child = crate::tools::std_command("ffprobe")
        .args(["-v", "error", "-show_entries", "format_tags=creation_time", "-of", "default=noprint_wrappers=1:nokey=1", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if std::time::Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
        }
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    out.lines().find_map(parse_creation_time)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// US Pacific time with the 2026 clock changes (8 March, 1 November),
    /// for DST tests that don't depend on the machine's zone.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Pacific2026;

    impl Pacific2026 {
        fn summer(utc: &NaiveDateTime) -> bool {
            let start = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap().and_hms_opt(10, 0, 0).unwrap();
            let end = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(9, 0, 0).unwrap();
            *utc >= start && *utc < end
        }
        fn offset(summer: bool) -> FixedOffset {
            FixedOffset::west_opt(if summer { 7 } else { 8 } * 3600).unwrap()
        }
    }

    impl TimeZone for Pacific2026 {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self {
            Pacific2026
        }
        fn offset_from_local_date(&self, _: &NaiveDate) -> LocalResult<FixedOffset> {
            unimplemented!()
        }
        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
            // Each offset that maps this wall time back to itself.
            let fits: Vec<FixedOffset> = [true, false]
                .into_iter()
                .map(Self::offset)
                .filter(|o| Self::offset(Self::summer(&(*local - *o))) == *o)
                .collect();
            match fits[..] {
                [o] => LocalResult::Single(o),
                [a, b] => LocalResult::Ambiguous(a, b),
                _ => LocalResult::None,
            }
        }
        fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset {
            unimplemented!()
        }
        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            Self::offset(Self::summer(utc))
        }
    }

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
    }

    #[test]
    fn obs_names_and_their_cousins_give_the_time() {
        assert_eq!(time_in_name("2026-12-22 19-31-05.mkv"), Some(at(2026, 12, 22, 19, 31, 5)));
        assert_eq!(time_in_name("Youth 2026-12-22_19-31-05 (2).mp4"), Some(at(2026, 12, 22, 19, 31, 5)));
        assert_eq!(time_in_name("2026-12-22T19.31.05.mov"), Some(at(2026, 12, 22, 19, 31, 5)));
        for none in [
            "Sunday Service.mp4",
            "2026-12-22.mp4",
            "2026-13-22 19-31-05.mp4",
            "2026-02-30 19-31-05.mp4",
            "2026-12-22 25-31-05.mp4",
            "12026-12-22 19-31-05.mp4",
            "2026-12-22 19-31-051.mp4",
        ] {
            assert_eq!(time_in_name(none), None, "{none}");
        }
    }

    #[test]
    fn local_names_become_instants_across_the_clock_changes() {
        let utc = |t: DateTime<FixedOffset>| t.with_timezone(&Utc).naive_utc();
        // Winter and summer.
        assert_eq!(utc(local_to_instant(at(2026, 12, 22, 19, 30, 0), &Pacific2026).unwrap()), at(2026, 12, 23, 3, 30, 0));
        assert_eq!(utc(local_to_instant(at(2026, 7, 5, 10, 0, 0), &Pacific2026).unwrap()), at(2026, 7, 5, 17, 0, 0));
        // 1:30 on 1 November happens twice: the first one (still summer time).
        assert_eq!(utc(local_to_instant(at(2026, 11, 1, 1, 30, 0), &Pacific2026).unwrap()), at(2026, 11, 1, 8, 30, 0));
        // 2:30 on 8 March never happens: read as 3:30 summer time.
        assert_eq!(utc(local_to_instant(at(2026, 3, 8, 2, 30, 0), &Pacific2026).unwrap()), at(2026, 3, 8, 10, 30, 0));
    }

    #[test]
    fn creation_times_that_were_never_set_are_ignored() {
        assert_eq!(parse_creation_time("2026-12-23T03:31:05.000000Z").unwrap().naive_utc(), at(2026, 12, 23, 3, 31, 5));
        assert!(parse_creation_time("1904-01-01T00:00:00.000000Z").is_none());
        assert!(parse_creation_time("1970-01-01T00:00:00Z").is_none());
        assert!(parse_creation_time("").is_none());
    }

    #[test]
    fn the_name_wins_then_the_modification_time() {
        let tmp = tempfile::tempdir().unwrap();
        let named = tmp.path().join("2026-12-22 19-31-05.mkv");
        let (t, from) = find(&named, 5, false).unwrap();
        assert_eq!((t.naive_local(), from), (at(2026, 12, 22, 19, 31, 5), RecordedFrom::FileName));
        let plain = tmp.path().join("Service.mp4");
        let mtime = 1_798_000_000_000;
        let (t, from) = find(&plain, mtime, false).unwrap();
        assert_eq!((t.timestamp_millis(), from), (mtime, RecordedFrom::Modified));
        assert!(find(&plain, 0, false).is_none());
    }

    #[test]
    fn ffprobe_reads_the_containers_creation_time() {
        if !crate::tools::ffmpeg_for_tests() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("Service.mp4");
        let status = crate::tools::std_command("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=black:s=64x64:d=1", "-metadata", "creation_time=2026-12-23T03:31:05Z", "-y"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let (t, from) = find(&path, 1, true).unwrap();
        assert_eq!(from, RecordedFrom::Metadata);
        assert_eq!(t.with_timezone(&Utc).naive_utc(), at(2026, 12, 23, 3, 31, 5));
    }

    #[test]
    fn a_download_is_recorded_when_its_livestream_started() {
        // Dec 23 03:31:05 UTC: the Tuesday 7:31 pm service in Tacoma.
        let t = from_youtube(Some(1_798_515_065), Some(1_798_530_000)).unwrap();
        assert_eq!(t.timestamp(), 1_798_515_065);
        assert_eq!(from_youtube(None, Some(1_798_530_000)).unwrap().timestamp(), 1_798_530_000);
        assert_eq!(from_youtube(None, None), None);
        assert_eq!(from_youtube(Some(0), None), None);
        assert_eq!(serde_json::to_string(&RecordedFrom::YouTube).unwrap(), "\"youtube\"");
    }
}
