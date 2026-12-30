use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Video metadata from yt-dlp. Also the shape of videos in the pre-0.4
/// state.json, which the library migration reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub channel: Option<String>,
    pub upload_date: Option<String>,
    /// When the video was recorded: its livestream's start, else when it
    /// was published (see `library::recorded::from_youtube`).
    #[serde(default)]
    pub recorded_at: Option<String>,
    pub file_path: Option<String>,
    pub audio_path: Option<String>,
    pub thumbnail_path: Option<String>,
    pub transcription: Option<TranscriptionResult>,
    pub status: VideoStatus,
    pub download_progress: f32,
    pub created_at: String,
    // Processing results
    #[serde(default)]
    pub trimmed_path: Option<String>,
    #[serde(default)]
    pub thumbnail_options: Option<Vec<String>>,
    #[serde(default)]
    pub processing_stage: Option<ProcessingStage>,
    #[serde(default)]
    pub processing_progress: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum VideoStatus {
    Pending,
    Downloading,
    Downloaded,
    ExtractingAudio,
    AudioReady,
    Transcribing,
    Transcribed,
    Processing,
    Ready,
    ReadyForReview,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStage {
    ExtractingAudio,
    Transcribing,
    Trimming,
    GeneratingThumbnails,
    Complete,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptionResult {
    pub segments: Vec<TranscriptSegment>,
    pub full_text: String,
    pub sermon_start: Option<f64>,
    pub sermon_end: Option<f64>,
    pub suggested_title: Option<String>,
    pub suggested_description: Option<String>,
    pub suggested_chapters: Option<Vec<Chapter>>,
    /// The speaker's name, as the AI read it (from the service plan when
    /// there was one). Older servers don't send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_preacher: Option<String>,
    /// Why the AI couldn't find the sermon (the transcript is fine); the
    /// whole video is used, and the review screen asks for the start and end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_error: Option<String>,
    /// The AI ran but found no sermon, and says why (`sermon_analysis.reason`;
    /// older servers don't send it). The review screen shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_sermon_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub time: f64,
    pub title: String,
}

// The settings hold the sign-in and the Modal key, so these Debugs are
// written by hand and hide them (docs/INVARIANTS.md).
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct YouTubeAuth {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    pub channel_name: Option<String>,
    pub channel_id: Option<String>,
}

impl std::fmt::Debug for YouTubeAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::logging::hidden;
        f.debug_struct("YouTubeAuth")
            .field("access_token", &hidden(&self.access_token))
            .field("refresh_token", &hidden(&self.refresh_token))
            .field("expires_at", &self.expires_at)
            .field("channel_name", &self.channel_name)
            .field("channel_id", &self.channel_id)
            .finish()
    }
}

/// The Planning Center sign-in. Like the YouTube one, only the refresh
/// token is saved; the access token lasts two hours and is renewed on
/// start. PCO rotates refresh tokens, so every renewal saves the new one.
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct PlanningCenterAuth {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    /// The account: the church's organization, and who signed in.
    pub organization_id: Option<String>,
    pub organization_name: Option<String>,
    pub user_name: Option<String>,
    /// Planning Center refused the refresh token (it expired after 90 days
    /// unused, or was revoked): signed in no more, but the names stay so
    /// Settings can say whose sign-in expired.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
}

impl PlanningCenterAuth {
    pub fn signed_in(&self) -> bool {
        !self.expired && (self.access_token.is_some() || self.refresh_token.is_some())
    }
}

impl std::fmt::Debug for PlanningCenterAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::logging::hidden;
        f.debug_struct("PlanningCenterAuth")
            .field("access_token", &hidden(&self.access_token))
            .field("refresh_token", &hidden(&self.refresh_token))
            .field("expires_at", &self.expires_at)
            .field("organization_id", &self.organization_id)
            .field("organization_name", &self.organization_name)
            .field("user_name", &self.user_name)
            .field("expired", &self.expired)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub download_quality: String,
    /// The library folder. Saved as "output_folder" (its name before the
    /// library existed), so v0.4.0 and the webview read it as before.
    #[serde(rename = "output_folder")]
    pub library_folder: String,
    pub modal_api_url: String,
    pub modal_api_key: Option<String>,
    #[serde(default)]
    pub logo_path: Option<String>,
    #[serde(default)]
    pub youtube_auth: Option<YouTubeAuth>,
    #[serde(default)]
    pub youtube_playlist_id: Option<String>,
    /// Privacy of the last upload, offered again next time. Server-owned:
    /// only an upload changes it.
    #[serde(default = "default_upload_privacy")]
    pub upload_privacy: String,
    /// The speakers the review offers, most recently used first: each saved
    /// review's speaker goes to the front, and the list can be edited (or
    /// pasted) in Settings.
    #[serde(default)]
    pub recent_preachers: Vec<String>,
    /// Process new videos as soon as they appear in the library folder.
    #[serde(default)]
    pub auto_process: bool,
    /// When auto-process was turned on (ms since the epoch); only videos
    /// first seen after it are processed. Server-owned: set by turning
    /// auto_process on, cleared by turning it off.
    #[serde(default)]
    pub auto_process_since: Option<i64>,
    /// Upload a newly processed recording by itself when everything it
    /// needs is there (see `library::runtime::auto_upload_blocker`).
    #[serde(default = "default_true")]
    pub auto_upload: bool,
    /// Only a recording made at most this many days ago uploads by itself
    /// (one recorded while the app was closed still does, an old one found
    /// in the folder doesn't).
    #[serde(default = "default_auto_upload_max_age_days")]
    pub auto_upload_max_age_days: u32,
    /// How long the countdown before an automatic upload runs.
    #[serde(default = "default_auto_upload_delay_minutes")]
    pub auto_upload_delay_minutes: u32,
    #[serde(default)]
    pub planning_center_auth: Option<PlanningCenterAuth>,
    /// The Planning Center service type recordings are matched against, by
    /// id. One, so two services at the same time can't be confused; none
    /// chosen means no matching.
    #[serde(default)]
    pub planning_center_service_type: Option<String>,
}

fn default_true() -> bool {
    true
}

/// The ranges Settings allows for `auto_upload_max_age_days` and
/// `auto_upload_delay_minutes`; a value outside is moved into them.
pub const AUTO_UPLOAD_MAX_AGE_DAYS: std::ops::RangeInclusive<u32> = 1..=30;
pub const AUTO_UPLOAD_DELAY_MINUTES: std::ops::RangeInclusive<u32> = 0..=60;

fn default_auto_upload_max_age_days() -> u32 {
    2
}

fn default_auto_upload_delay_minutes() -> u32 {
    2
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("download_quality", &self.download_quality)
            .field("library_folder", &self.library_folder)
            .field("modal_api_url", &self.modal_api_url)
            .field("modal_api_key", &crate::logging::hidden(&self.modal_api_key))
            .field("logo_path", &self.logo_path)
            .field("youtube_auth", &self.youtube_auth)
            .field("youtube_playlist_id", &self.youtube_playlist_id)
            .field("upload_privacy", &self.upload_privacy)
            .field("recent_preachers", &self.recent_preachers)
            .field("auto_process", &self.auto_process)
            .field("auto_process_since", &self.auto_process_since)
            .field("auto_upload", &self.auto_upload)
            .field("auto_upload_max_age_days", &self.auto_upload_max_age_days)
            .field("auto_upload_delay_minutes", &self.auto_upload_delay_minutes)
            .field("planning_center_auth", &self.planning_center_auth)
            .field("planning_center_service_type", &self.planning_center_service_type)
            .finish()
    }
}

/// Settings whose values may go in the log (as saved in state.json).
const LOGGED_SETTINGS: [&str; 10] = [
    "download_quality",
    "auto_process",
    "auto_upload",
    "auto_upload_max_age_days",
    "auto_upload_delay_minutes",
    "upload_privacy",
    "output_folder",
    "logo_path",
    "youtube_playlist_id",
    "planning_center_service_type",
];

/// How many speakers `recent_preachers` keeps: room for a church's whole
/// list, pasted in Settings.
pub const MAX_RECENT_PREACHERS: usize = 100;
/// A longer line in a pasted list isn't a name.
const MAX_PREACHER_NAME: usize = 100;

/// A speakers list as edited in Settings: names trimmed, blank lines and
/// repeats (ignoring case) dropped, in the order given.
pub fn clean_preachers(names: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names
        .iter()
        .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| !n.is_empty() && n.chars().count() <= MAX_PREACHER_NAME && seen.insert(n.to_lowercase()))
        .take(MAX_RECENT_PREACHERS)
        .collect()
}

/// Put `name` first in `list` (unique ignoring case, at most
/// MAX_RECENT_PREACHERS). `replacing` is a name this same video added
/// earlier and is now changing, e.g. while the speaker's name is still
/// being typed; it's dropped so half-typed names don't pile up. Returns
/// whether the list changed.
pub fn remember_preacher(list: &mut Vec<String>, name: &str, replacing: Option<&str>) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let before = list.clone();
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    if let Some(old) = replacing.filter(|old| !same(old, name)) {
        list.retain(|p| !same(p, old));
    }
    list.retain(|p| !same(p, name));
    list.insert(0, name.to_string());
    list.truncate(MAX_RECENT_PREACHERS);
    *list != before
}

fn default_upload_privacy() -> String {
    "public".to_string()
}

/// YouTube's privacy statuses, as the API spells them.
pub const UPLOAD_PRIVACIES: [&str; 3] = ["public", "unlisted", "private"];

/// What the webview sees: no tokens, just whether (and as whom) YouTube is
/// signed in.
#[derive(Clone, Serialize)]
pub struct SettingsView {
    pub download_quality: String,
    #[serde(rename = "output_folder")]
    pub library_folder: String,
    pub modal_api_url: String,
    pub modal_api_key: Option<String>,
    pub logo_path: Option<String>,
    pub youtube_playlist_id: Option<String>,
    pub upload_privacy: String,
    pub youtube_signed_in: bool,
    pub youtube_channel_name: Option<String>,
    pub recent_preachers: Vec<String>,
    pub auto_process: bool,
    pub auto_upload: bool,
    pub auto_upload_max_age_days: u32,
    pub auto_upload_delay_minutes: u32,
    /// "signed_out", "signed_in" or "expired" (see `PlanningCenterAuth::expired`).
    pub planning_center_status: &'static str,
    pub planning_center_organization: Option<String>,
    pub planning_center_user: Option<String>,
    pub planning_center_service_type: Option<String>,
}

impl std::fmt::Debug for SettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsView")
            .field("download_quality", &self.download_quality)
            .field("library_folder", &self.library_folder)
            .field("modal_api_url", &self.modal_api_url)
            .field("modal_api_key", &crate::logging::hidden(&self.modal_api_key))
            .field("logo_path", &self.logo_path)
            .field("youtube_playlist_id", &self.youtube_playlist_id)
            .field("upload_privacy", &self.upload_privacy)
            .field("youtube_signed_in", &self.youtube_signed_in)
            .field("youtube_channel_name", &self.youtube_channel_name)
            .field("recent_preachers", &self.recent_preachers)
            .field("auto_process", &self.auto_process)
            .field("auto_upload", &self.auto_upload)
            .field("planning_center_status", &self.planning_center_status)
            .field("planning_center_organization", &self.planning_center_organization)
            .field("planning_center_user", &self.planning_center_user)
            .field("planning_center_service_type", &self.planning_center_service_type)
            .finish()
    }
}

/// What the webview may change: only the user-editable fields, each one
/// optional so a save touches just what was edited. Sign-in, privacy and
/// anything else the app manages itself can't be sent at all. For the
/// optional settings, an empty string clears them.
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    #[serde(default)]
    pub download_quality: Option<String>,
    #[serde(default, rename = "output_folder")]
    pub library_folder: Option<String>,
    #[serde(default)]
    pub modal_api_url: Option<String>,
    #[serde(default)]
    pub modal_api_key: Option<String>,
    #[serde(default)]
    pub logo_path: Option<String>,
    #[serde(default)]
    pub youtube_playlist_id: Option<String>,
    #[serde(default)]
    pub auto_process: Option<bool>,
    #[serde(default)]
    pub auto_upload: Option<bool>,
    #[serde(default)]
    pub auto_upload_max_age_days: Option<u32>,
    #[serde(default)]
    pub auto_upload_delay_minutes: Option<u32>,
    #[serde(default)]
    pub planning_center_service_type: Option<String>,
    /// The speakers offered in the review, as edited in Settings.
    #[serde(default)]
    pub recent_preachers: Option<Vec<String>>,
}

impl std::fmt::Debug for SettingsPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsPatch")
            .field("download_quality", &self.download_quality)
            .field("library_folder", &self.library_folder)
            .field("modal_api_url", &self.modal_api_url)
            .field("modal_api_key", &crate::logging::hidden(&self.modal_api_key))
            .field("logo_path", &self.logo_path)
            .field("youtube_playlist_id", &self.youtube_playlist_id)
            .field("auto_process", &self.auto_process)
            .field("auto_upload", &self.auto_upload)
            .field("planning_center_service_type", &self.planning_center_service_type)
            .field("recent_preachers", &self.recent_preachers.as_ref().map(Vec::len))
            .finish()
    }
}

impl SettingsPatch {
    /// Drop each field a save numbered `seq` or later has already set, and
    /// note `seq` for the others. Returns whether anything is left.
    pub fn drop_stale(&mut self, applied: &mut SettingsSeq, epoch: &str, seq: u64) -> bool {
        if applied.epoch != epoch {
            // A new webview session numbers its saves from the start again.
            applied.epoch = epoch.to_string();
            applied.fields.clear();
        }
        // Lists every field: this stops compiling when one is added and not
        // listed in `fields!` too.
        let SettingsPatch {
            download_quality: _,
            library_folder: _,
            modal_api_url: _,
            modal_api_key: _,
            logo_path: _,
            youtube_playlist_id: _,
            auto_process: _,
            auto_upload: _,
            auto_upload_max_age_days: _,
            auto_upload_delay_minutes: _,
            planning_center_service_type: _,
            recent_preachers: _,
        } = self;
        let mut left = false;
        macro_rules! fields {
            ($($f:ident),*) => {$(
                if self.$f.is_some() {
                    let last = applied.fields.entry(stringify!($f)).or_insert(0);
                    if seq <= *last {
                        self.$f = None;
                    } else {
                        *last = seq;
                        left = true;
                    }
                }
            )*};
        }
        fields!(
            download_quality,
            library_folder,
            modal_api_url,
            modal_api_key,
            logo_path,
            youtube_playlist_id,
            auto_process,
            auto_upload,
            auto_upload_max_age_days,
            auto_upload_delay_minutes,
            planning_center_service_type,
            recent_preachers
        );
        left
    }
}

/// Which settings save was applied last, per field, for one webview session
/// (`epoch`).
#[derive(Debug, Default)]
pub struct SettingsSeq {
    pub epoch: String,
    pub fields: std::collections::HashMap<&'static str, u64>,
}

/// The transcription server (backend/app.py, deployed on Modal).
pub const DEFAULT_MODAL_API_URL: &str = "https://iliyababin--youtube-clipper-transcribe-audio.us-east.modal.run";

/// The original server, which no longer works (its AI model was retired).
/// Installs that saved it are moved to the default.
const RETIRED_MODAL_API_URL: &str = "https://sccyouthcenter--youtube-clipper-transcribe-audio.modal.run";

/// ~/Movies/sermon-cut on macOS, ~/Videos/sermon-cut elsewhere.
pub fn default_library_dir() -> String {
    dirs::video_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Videos")))
        .map(|p| p.join("sermon-cut").to_string_lossy().to_string())
        .unwrap_or_default()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_quality: "best".to_string(),
            library_folder: default_library_dir(),
            modal_api_url: DEFAULT_MODAL_API_URL.to_string(),
            modal_api_key: None,
            logo_path: None,
            youtube_auth: None,
            youtube_playlist_id: None,
            upload_privacy: default_upload_privacy(),
            recent_preachers: Vec::new(),
            auto_process: false,
            auto_process_since: None,
            auto_upload: true,
            auto_upload_max_age_days: default_auto_upload_max_age_days(),
            auto_upload_delay_minutes: default_auto_upload_delay_minutes(),
            planning_center_auth: None,
            planning_center_service_type: None,
        }
    }
}

impl Settings {
    pub fn view(&self) -> SettingsView {
        let auth = self.youtube_auth.as_ref();
        SettingsView {
            download_quality: self.download_quality.clone(),
            library_folder: self.library_folder.clone(),
            modal_api_url: self.modal_api_url.clone(),
            modal_api_key: self.modal_api_key.clone(),
            logo_path: self.logo_path.clone(),
            youtube_playlist_id: self.youtube_playlist_id.clone(),
            upload_privacy: self.upload_privacy.clone(),
            youtube_signed_in: auth.is_some_and(|a| a.access_token.is_some() || a.refresh_token.is_some()),
            youtube_channel_name: auth.and_then(|a| a.channel_name.clone()),
            recent_preachers: self.recent_preachers.clone(),
            auto_process: self.auto_process,
            auto_upload: self.auto_upload,
            auto_upload_max_age_days: self.auto_upload_max_age_days,
            auto_upload_delay_minutes: self.auto_upload_delay_minutes,
            planning_center_status: match &self.planning_center_auth {
                Some(a) if a.signed_in() => "signed_in",
                Some(a) if a.expired => "expired",
                _ => "signed_out",
            },
            planning_center_organization: self.planning_center_auth.as_ref().and_then(|a| a.organization_name.clone()),
            planning_center_user: self.planning_center_auth.as_ref().and_then(|a| a.user_name.clone()),
            planning_center_service_type: self.planning_center_service_type.clone(),
        }
    }

    /// Apply the fields present in `patch`, leaving everything else alone.
    /// The folder is applied separately (it needs the library switched).
    pub fn apply(&mut self, patch: &SettingsPatch) {
        fn optional(v: &str) -> Option<String> {
            let v = v.trim();
            (!v.is_empty()).then(|| v.to_string())
        }
        if let Some(v) = &patch.download_quality {
            self.download_quality = v.clone();
        }
        if let Some(v) = &patch.modal_api_url {
            self.modal_api_url = v.trim().to_string();
        }
        if let Some(v) = &patch.modal_api_key {
            self.modal_api_key = optional(v);
        }
        if let Some(v) = &patch.logo_path {
            self.logo_path = optional(v);
        }
        if let Some(v) = &patch.youtube_playlist_id {
            self.youtube_playlist_id = optional(v);
        }
        if let Some(on) = patch.auto_process {
            // Turning it on starts the clock: videos already there are left
            // alone. Turning it off forgets it.
            if on && !self.auto_process {
                self.auto_process_since = Some(chrono::Utc::now().timestamp_millis());
            } else if !on {
                self.auto_process_since = None;
            }
            self.auto_process = on;
        }
        if let Some(on) = patch.auto_upload {
            self.auto_upload = on;
        }
        if let Some(days) = patch.auto_upload_max_age_days {
            self.auto_upload_max_age_days = days.clamp(*AUTO_UPLOAD_MAX_AGE_DAYS.start(), *AUTO_UPLOAD_MAX_AGE_DAYS.end());
        }
        if let Some(minutes) = patch.auto_upload_delay_minutes {
            self.auto_upload_delay_minutes = minutes.clamp(*AUTO_UPLOAD_DELAY_MINUTES.start(), *AUTO_UPLOAD_DELAY_MINUTES.end());
        }
        if let Some(names) = &patch.recent_preachers {
            self.recent_preachers = clean_preachers(names);
        }
        if let Some(id) = &patch.planning_center_service_type {
            // Ids are PCO's numbers; anything else (or "") clears it.
            self.planning_center_service_type =
                optional(id).filter(|id| id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()));
        }
    }

    /// What changed from `old`, for the log. Only the fields in
    /// LOGGED_SETTINGS show their value; any other field (the Modal key,
    /// the sign-in, ...) is only named.
    pub fn changes_from(&self, old: &Settings) -> Vec<String> {
        let (Ok(serde_json::Value::Object(new)), Ok(serde_json::Value::Object(old))) =
            (serde_json::to_value(self), serde_json::to_value(old))
        else {
            return Vec::new();
        };
        new.iter()
            .filter(|(k, v)| old.get(*k) != Some(*v))
            .map(|(k, v)| {
                if LOGGED_SETTINGS.contains(&k.as_str()) {
                    format!("{} = {}", k, v)
                } else {
                    format!("{} changed", k)
                }
            })
            .collect()
    }

    /// The library folder, or the default one when none is set.
    pub fn library_folder_or_default(&self) -> String {
        if self.library_folder.trim().is_empty() {
            default_library_dir()
        } else {
            self.library_folder.clone()
        }
    }
}

#[derive(Debug, Default)]
pub struct AppState {
    pub settings: Settings,
    /// Videos from the pre-0.4 state.json, kept verbatim (and written back
    /// on every save) until the library migration has fully succeeded.
    pub legacy_videos: serde_json::Map<String, serde_json::Value>,
    /// One-time messages for the library screen.
    pub notices: Vec<String>,
    /// The newest settings save applied to each field; an older value for
    /// the same field is ignored, so saves that arrive out of order can't
    /// undo a later edit.
    pub settings_seq: SettingsSeq,
    /// The video whose review last added a new name to
    /// `recent_preachers`, and that name (see `remember_preacher`).
    pub preacher_draft: Option<(String, String)>,
    /// Where this state is saved: the file it was loaded from. None means
    /// the app's own state.json (which tests may not use; they give each
    /// state its own file, see `for_test`).
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    settings: Option<Settings>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    videos: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notices: Vec<String>,
}

/// Where state.json lives (named before the app had a bundle identifier).
pub fn state_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("sermon-cut")
}

#[cfg(not(test))]
fn get_state_file_path() -> PathBuf {
    state_dir().join("state.json")
}

/// Tests must never touch the real state.json.
fn backup_path(path: &Path) -> PathBuf {
    path.with_file_name("state.json.bak")
}

#[cfg(test)]
fn get_state_file_path() -> PathBuf {
    panic!("a test saved an AppState with no file of its own; build it with AppState::for_test()")
}

impl AppState {
    /// A review named `preacher` for `video_id`: keep the recent-speakers
    /// list up to date. Returns whether it changed (and needs saving).
    pub fn note_preacher(&mut self, video_id: &str, preacher: &str) -> bool {
        let preacher = preacher.trim();
        if preacher.is_empty() {
            return false;
        }
        let replacing = self
            .preacher_draft
            .as_ref()
            .filter(|(id, _)| id == video_id)
            .map(|(_, name)| name.clone());
        let is_new = !self
            .settings
            .recent_preachers
            .iter()
            .any(|p| p.to_lowercase() == preacher.to_lowercase());
        let changed = remember_preacher(&mut self.settings.recent_preachers, preacher, replacing.as_deref());
        if is_new {
            self.preacher_draft = Some((video_id.to_string(), preacher.to_string()));
        } else if replacing.is_some_and(|r| r.to_lowercase() != preacher.to_lowercase()) {
            // Settled on a name already known; the draft is gone.
            self.preacher_draft = None;
        }
        changed
    }

    pub fn load() -> Self {
        Self::load_from(&get_state_file_path())
    }

    /// The state in the file at `path`, saved back there.
    fn load_from(path: &Path) -> Self {
        let mut state = Self::read_from(path);
        state.file = Some(path.to_path_buf());
        state
    }

    /// A state of its own for a test, saved to a fresh temporary file.
    #[cfg(test)]
    pub fn for_test() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sermon-cut-test-{}-{}", std::process::id(), n));
        AppState { file: Some(dir.join("state.json")), ..AppState::default() }
    }

    fn file(&self) -> PathBuf {
        self.file.clone().unwrap_or_else(get_state_file_path)
    }

    /// Read state.json. An unreadable one is moved aside and the last good
    /// copy (state.json.bak) is used instead, with a notice either way.
    fn read_from(path: &Path) -> Self {
        let backup = backup_path(path);
        match std::fs::read(path) {
            Ok(contents) => match serde_json::from_slice::<PersistedState>(&contents) {
                Ok(persisted) => return Self::from_persisted(persisted),
                Err(e) => {
                    // Keep the unreadable file for recovery instead of
                    // overwriting it with defaults on the next save.
                    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
                    let aside = path.with_file_name(format!("state.json.corrupt-{}", stamp));
                    crate::logging::early(log::Level::Error, format!("Failed to parse state file ({}); moved to {}", e, aside.display()));
                    if std::fs::rename(path, &aside).is_ok() {
                        // It may hold the sign-in, and may have been written
                        // before state.json was made private.
                        make_private(&aside);
                    }
                    let restored = std::fs::read(&backup)
                        .ok()
                        .and_then(|b| serde_json::from_slice::<PersistedState>(&b).ok());
                    let (mut state, notice) = match restored {
                        Some(persisted) => (
                            Self::from_persisted(persisted),
                            format!(
                                "Sermon Cut's settings file was damaged, so the last good copy was used. The damaged file is kept at {}.",
                                aside.display()
                            ),
                        ),
                        None => (
                            AppState::default(),
                            format!(
                                "Sermon Cut's settings file was damaged and couldn't be read, so settings are back to their defaults (you may need to sign in to YouTube again). The damaged file is kept at {}.",
                                aside.display()
                            ),
                        ),
                    };
                    state.notices.push(notice);
                    return state;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => crate::logging::early(log::Level::Error, format!("Failed to read state file: {}", e)),
        }

        AppState::default()
    }

    fn from_persisted(persisted: PersistedState) -> Self {
        let mut settings = persisted.settings.unwrap_or_default();
        crate::logging::register_settings(&settings);
        if settings.modal_api_url.trim_end_matches('/') == RETIRED_MODAL_API_URL {
            settings.modal_api_url = DEFAULT_MODAL_API_URL.to_string();
        }
        AppState {
            settings,
            legacy_videos: persisted.videos,
            notices: persisted.notices,
            settings_seq: SettingsSeq::default(),
            preacher_draft: None,
            file: None,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&self.file())
    }

    /// Write state.json (owner-only: it holds the YouTube sign-in). The
    /// file being replaced becomes state.json.bak, but only if it's good,
    /// so a damaged file never overwrites the last good backup.
    fn save_to(&self, path: &Path) -> Result<(), String> {
        // Saved after every sign-in, token refresh and key change.
        crate::logging::register_settings(&self.settings);
        // Create parent directory if it doesn't exist
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create state directory: {}", e))?;
        }

        // Clone settings and strip access_token before saving to disk
        let mut settings_to_save = self.settings.clone();
        if let Some(ref mut auth) = settings_to_save.youtube_auth {
            auth.access_token = None;
        }
        if let Some(ref mut auth) = settings_to_save.planning_center_auth {
            auth.access_token = None;
        }

        let persisted = PersistedState {
            settings: Some(settings_to_save),
            videos: self.legacy_videos.clone(),
            notices: self.notices.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&persisted).map_err(|e| format!("Failed to serialize: {}", e))?;

        if let Ok(current) = std::fs::read(path) {
            if serde_json::from_slice::<PersistedState>(&current).is_ok() {
                if let Err(e) = crate::library::fsutil::write_atomic_private(&backup_path(path), &current) {
                    log::warn!("Failed to back up state.json: {}", e);
                }
            }
        }
        crate::library::fsutil::write_atomic_private(path, &bytes)
            .map_err(|e| format!("Failed to write {}: {}", path.display(), e))
    }

    /// Before dropping the old videos from state.json, keep a copy of the
    /// original file (once: a later run must not overwrite the real original).
    pub fn backup_pre_library_state(&self) -> Result<(), String> {
        backup_pre_library_state_at(&self.file())
    }
}

/// `backup_pre_library_state` for the state.json at `path`. The copy is
/// owner-only like state.json (a pre-0.4 one was readable by all), and so
/// is one an earlier run made.
fn backup_pre_library_state_at(path: &Path) -> Result<(), String> {
    let backup = path.with_file_name("state.v0.json");
    if backup.exists() {
        make_private(&backup);
        return Ok(());
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Failed to back up state.json: {}", e)),
    };
    crate::library::fsutil::write_atomic_private(&backup, &bytes).map_err(|e| format!("Failed to back up state.json: {}", e))
}

/// Make a copy of state.json readable by its owner only (it may hold the
/// YouTube sign-in).
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            crate::logging::early(log::Level::Warn, format!("Failed to make {} private: {}", path.display(), e));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_harmless_settings_are_logged_with_their_values() {
        let old = Settings::default();
        let mut new = old.clone();
        new.download_quality = "720p".into();
        new.modal_api_key = Some("modal-hidden-key".into());
        new.youtube_auth = Some(YouTubeAuth { refresh_token: Some("1//hidden-refresh".into()), ..Default::default() });
        new.library_folder = "/Volumes/Media/Sermons".into();
        let changes = new.changes_from(&old).join(", ");
        assert!(changes.contains("download_quality = \"720p\""), "{}", changes);
        assert!(changes.contains("output_folder = \"/Volumes/Media/Sermons\""), "{}", changes);
        assert!(changes.contains("modal_api_key changed") && changes.contains("youtube_auth changed"), "{}", changes);
        assert!(!changes.contains("hidden"), "{}", changes);
        assert!(old.changes_from(&old).is_empty());
    }

    #[test]
    fn debug_output_hides_the_sign_in_and_the_key() {
        let mut state = AppState::default();
        state.settings.modal_api_key = Some("modal-hidden-key".into());
        state.settings.youtube_auth = Some(YouTubeAuth {
            access_token: Some("ya29.hidden-access".into()),
            refresh_token: Some("1//hidden-refresh".into()),
            channel_name: Some("Youth Channel".into()),
            ..Default::default()
        });
        let patch = SettingsPatch { modal_api_key: Some("modal-hidden-key".into()), ..Default::default() };
        for shown in [
            format!("{:?}", state),
            format!("{:?}", state.settings),
            format!("{:?}", state.settings.view()),
            format!("{:?}", patch),
            format!("{:?}", state.settings.youtube_auth),
        ] {
            for secret in ["modal-hidden-key", "ya29.hidden-access", "1//hidden-refresh"] {
                assert!(!shown.contains(secret), "{}", shown);
            }
        }
        assert!(format!("{:?}", state.settings).contains("Youth Channel"));
    }

    fn signed_in() -> Settings {
        Settings {
            youtube_auth: Some(YouTubeAuth {
                access_token: Some("ya29.secret".into()),
                refresh_token: Some("1//refresh".into()),
                expires_at: Some(1),
                channel_name: Some("Youth".into()),
                channel_id: Some("UC1".into()),
            }),
            upload_privacy: "unlisted".into(),
            ..Settings::default()
        }
    }

    #[test]
    fn patch_never_touches_server_owned_fields() {
        let mut s = signed_in();
        let patch: SettingsPatch = serde_json::from_value(serde_json::json!({
            "download_quality": "720p",
            "modal_api_key": "",
            "logo_path": "/x/logo.png",
        }))
        .unwrap();
        s.apply(&patch);
        assert_eq!(s.download_quality, "720p");
        assert_eq!(s.modal_api_key, None);
        assert_eq!(s.logo_path.as_deref(), Some("/x/logo.png"));
        let auth = s.youtube_auth.as_ref().unwrap();
        assert_eq!(auth.refresh_token.as_deref(), Some("1//refresh"));
        assert_eq!(s.upload_privacy, "unlisted");
    }

    #[test]
    fn turning_auto_process_on_starts_the_clock_and_off_clears_it() {
        let mut s = Settings::default();
        let on: SettingsPatch = serde_json::from_value(serde_json::json!({ "auto_process": true })).unwrap();
        let before = chrono::Utc::now().timestamp_millis();
        s.apply(&on);
        let since = s.auto_process_since.unwrap();
        assert!(s.auto_process && since >= before);
        // Saving it on again keeps the original time.
        s.auto_process_since = Some(5);
        s.apply(&on);
        assert_eq!(s.auto_process_since, Some(5));
        // Other edits leave it alone.
        s.apply(&serde_json::from_value(serde_json::json!({ "download_quality": "720p" })).unwrap());
        assert_eq!((s.auto_process, s.auto_process_since), (true, Some(5)));
        s.apply(&serde_json::from_value(serde_json::json!({ "auto_process": false })).unwrap());
        assert_eq!((s.auto_process, s.auto_process_since), (false, None));
        assert!(s.view().auto_process == false);
    }

    #[test]
    fn patch_rejects_server_owned_fields() {
        for field in ["youtube_auth", "upload_privacy", "auto_process_since", "planning_center_auth"] {
            let json = serde_json::json!({ field: null });
            assert!(serde_json::from_value::<SettingsPatch>(json).is_err(), "{field}");
        }
    }

    #[test]
    fn view_has_no_tokens() {
        let view = serde_json::to_string(&signed_in().view()).unwrap();
        assert!(!view.contains("token"), "{view}");
        assert!(!view.contains("secret") && !view.contains("refresh"), "{view}");
        assert!(view.contains("\"youtube_signed_in\":true"));
        assert!(view.contains("Youth"));
    }

    #[test]
    fn recent_preachers_are_unique_capped_and_newest_first() {
        let mut list = Vec::new();
        for i in 0..MAX_RECENT_PREACHERS + 2 {
            assert!(remember_preacher(&mut list, &format!("Pastor {i}"), None));
        }
        assert_eq!(list.len(), MAX_RECENT_PREACHERS);
        assert_eq!(list[0], format!("Pastor {}", MAX_RECENT_PREACHERS + 1));
        assert_eq!(list[MAX_RECENT_PREACHERS - 1], "Pastor 2");
        // Same name, other case: moved to the front, not added twice.
        assert!(remember_preacher(&mut list, "  pastor 5 ", None));
        assert_eq!(list[0], "pastor 5");
        assert_eq!(list.iter().filter(|p| p.to_lowercase() == "pastor 5").count(), 1);
        assert_eq!(list.len(), MAX_RECENT_PREACHERS);
        assert!(!remember_preacher(&mut list, "pastor 5", None));
        assert!(!remember_preacher(&mut list, "   ", None));
    }

    #[test]
    fn a_pasted_speakers_list_is_cleaned_and_kept_in_order() {
        let mut s = Settings::default();
        let pasted = ["  Stan   Piddubnyy ", "", "Andy Ivantsov", "stan piddubnyy", "Иван Петров", &"x".repeat(101)];
        s.apply(&serde_json::from_value(serde_json::json!({ "recent_preachers": pasted })).unwrap());
        assert_eq!(s.recent_preachers, vec!["Stan Piddubnyy", "Andy Ivantsov", "Иван Петров"]);
        assert_eq!(s.view().recent_preachers, s.recent_preachers);
        let many: Vec<String> = (0..150).map(|i| format!("Speaker {i}")).collect();
        assert_eq!(clean_preachers(&many).len(), MAX_RECENT_PREACHERS);
        // A review's speaker still goes to the front, the pasted ones kept.
        remember_preacher(&mut s.recent_preachers, "Guest", None);
        assert_eq!(s.recent_preachers, vec!["Guest", "Stan Piddubnyy", "Andy Ivantsov", "Иван Петров"]);
        s.apply(&serde_json::from_value(serde_json::json!({ "recent_preachers": [] })).unwrap());
        assert!(s.recent_preachers.is_empty());
    }

    #[test]
    fn typing_a_name_keeps_only_the_finished_one() {
        let mut state = AppState::default();
        state.settings.recent_preachers = vec!["Pastor Ann".into()];
        for typed in ["Pas", "Pastor B", "Pastor Bob"] {
            state.note_preacher("v1", typed);
        }
        assert_eq!(state.settings.recent_preachers, vec!["Pastor Bob", "Pastor Ann"]);
        // Picking a known name for the same video drops the typed one.
        state.note_preacher("v1", "pastor ann");
        assert_eq!(state.settings.recent_preachers, vec!["pastor ann"]);
        // Another video's names are kept.
        state.note_preacher("v2", "Guest");
        state.note_preacher("v3", "Pastor Ann");
        assert_eq!(state.settings.recent_preachers, vec!["Pastor Ann", "Guest"]);
    }

    #[test]
    fn state_file_is_private_and_backed_up_only_when_good() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        let mut state = signed_in();
        state.download_quality = "720p".into();
        let app = AppState { settings: state, ..AppState::default() };
        app.save_to(&path).unwrap();
        // Nothing to back up the first time.
        assert!(!backup_path(&path).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // The token that expires is never written.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("ya29.secret") && text.contains("1//refresh"));

        // The good file becomes the backup on the next save.
        let mut next = AppState::load_from(&path);
        assert_eq!(next.settings.download_quality, "720p");
        next.settings.download_quality = "480p".into();
        next.save_to(&path).unwrap();
        let bak: PersistedState = serde_json::from_slice(&std::fs::read(backup_path(&path)).unwrap()).unwrap();
        assert_eq!(bak.settings.unwrap().download_quality, "720p");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(backup_path(&path)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // A damaged file doesn't replace the backup...
        std::fs::write(&path, b"{ not json").unwrap();
        next.save_to(&path).unwrap();
        let bak: PersistedState = serde_json::from_slice(&std::fs::read(backup_path(&path)).unwrap()).unwrap();
        assert_eq!(bak.settings.unwrap().download_quality, "720p");
    }

    #[test]
    fn damaged_state_file_falls_back_to_the_backup_with_a_notice() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        let mut app = AppState { settings: signed_in(), ..AppState::default() };
        app.save_to(&path).unwrap();
        app.settings.download_quality = "720p".into();
        app.save_to(&path).unwrap(); // the first save is now the backup
        std::fs::write(&path, b"garbage").unwrap();

        let loaded = AppState::load_from(&path);
        assert_eq!(loaded.settings.download_quality, "best");
        assert!(loaded.settings.youtube_auth.is_some());
        assert_eq!(loaded.notices.len(), 1);
        assert!(loaded.notices[0].contains("last good copy"), "{}", loaded.notices[0]);
        assert!(!path.exists());
        assert!(std::fs::read_dir(tmp.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("state.json.corrupt-")));

        // No usable backup either: defaults, and the notice says so.
        std::fs::write(&path, b"garbage").unwrap();
        std::fs::write(backup_path(&path), b"also garbage").unwrap();
        let loaded = AppState::load_from(&path);
        assert!(loaded.settings.youtube_auth.is_none());
        assert!(loaded.notices[0].contains("defaults"), "{}", loaded.notices[0]);
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn copies_of_an_old_readable_state_file_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        let readable = |p: &Path| std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o644)).unwrap();
        // Written by v0.3, readable by all.
        std::fs::write(&path, br#"{"settings": null, "videos": {"a": {}}}"#).unwrap();
        readable(&path);
        backup_pre_library_state_at(&path).unwrap();
        let v0 = tmp.path().join("state.v0.json");
        assert_eq!(std::fs::read(&v0).unwrap(), std::fs::read(&path).unwrap());
        assert_eq!(mode(&v0), 0o600);
        // One an earlier run made readable is fixed too, not overwritten.
        readable(&v0);
        std::fs::write(&path, b"{}").unwrap();
        backup_pre_library_state_at(&path).unwrap();
        assert_eq!(mode(&v0), 0o600);
        assert_ne!(std::fs::read(&v0).unwrap(), b"{}");

        // A damaged one moved aside.
        std::fs::write(&path, b"garbage").unwrap();
        readable(&path);
        AppState::load_from(&path);
        let aside = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("state.json.corrupt-"))
            .unwrap();
        assert_eq!(mode(&aside.path()), 0o600);
    }

    #[test]
    fn a_state_saves_back_to_the_file_it_came_from() {
        let (mut a, mut b) = (AppState::for_test(), AppState::for_test());
        assert_ne!(a.file, b.file);
        a.settings.download_quality = "720p".into();
        b.settings.download_quality = "480p".into();
        a.save().unwrap();
        b.save().unwrap();
        let again = AppState::load_from(a.file.as_ref().unwrap());
        assert_eq!(again.settings.download_quality, "720p");
        assert_eq!(again.file, a.file);
        again.save().unwrap();
        assert_eq!(AppState::load_from(b.file.as_ref().unwrap()).settings.download_quality, "480p");
    }

    #[test]
    #[should_panic(expected = "AppState::for_test")]
    fn a_test_state_without_a_file_never_reaches_the_real_one() {
        let _ = AppState::default().save();
    }

    #[test]
    fn the_library_folder_keeps_its_old_name_on_disk_and_in_the_webview() {
        let mut settings = Settings::default();
        settings.library_folder = "/Volumes/Media/Sermons".into();
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["output_folder"], "/Volumes/Media/Sermons");
        assert!(json.get("library_folder").is_none());
        assert_eq!(serde_json::to_value(settings.view()).unwrap()["output_folder"], "/Volumes/Media/Sermons");
        // As v0.4.0 wrote it.
        let back: Settings = serde_json::from_value(json).unwrap();
        assert_eq!(back.library_folder, "/Volumes/Media/Sermons");
        let patch: SettingsPatch = serde_json::from_value(serde_json::json!({"output_folder": "/x"})).unwrap();
        assert_eq!(patch.library_folder.as_deref(), Some("/x"));
    }

    #[test]
    fn auto_upload_is_on_unless_turned_off() {
        assert!(Settings::default().auto_upload);
        let old: Settings = serde_json::from_value(serde_json::json!({
            "download_quality": "best", "output_folder": "", "modal_api_url": "x", "modal_api_key": null,
        }))
        .unwrap();
        assert!(old.auto_upload && old.planning_center_service_type.is_none() && old.planning_center_auth.is_none());
        let mut s = old;
        s.apply(&serde_json::from_value(serde_json::json!({ "auto_upload": false })).unwrap());
        assert!(!s.auto_upload && !s.view().auto_upload);
    }

    #[test]
    fn the_automatic_upload_waits_two_days_and_two_minutes_unless_changed() {
        let old: Settings = serde_json::from_value(serde_json::json!({
            "download_quality": "best", "output_folder": "", "modal_api_url": "x", "modal_api_key": null,
        }))
        .unwrap();
        assert_eq!((old.auto_upload_max_age_days, old.auto_upload_delay_minutes), (2, 2));
        let mut s = old;
        let set = |s: &mut Settings, days: u32, minutes: u32| {
            s.apply(&serde_json::from_value(serde_json::json!({ "auto_upload_max_age_days": days, "auto_upload_delay_minutes": minutes })).unwrap())
        };
        set(&mut s, 7, 0);
        assert_eq!((s.view().auto_upload_max_age_days, s.view().auto_upload_delay_minutes), (7, 0));
        set(&mut s, 0, 500);
        assert_eq!((s.auto_upload_max_age_days, s.auto_upload_delay_minutes), (1, 60));
        set(&mut s, 400, 5);
        assert_eq!((s.auto_upload_max_age_days, s.auto_upload_delay_minutes), (30, 5));
    }

    #[test]
    fn the_service_type_is_one_id_or_none() {
        let mut s = Settings::default();
        let set = |s: &mut Settings, v: &str| s.apply(&serde_json::from_value(serde_json::json!({ "planning_center_service_type": v })).unwrap());
        set(&mut s, " 12 ");
        assert_eq!(s.planning_center_service_type.as_deref(), Some("12"));
        assert_eq!(s.view().planning_center_service_type.as_deref(), Some("12"));
        for bad in ["", "../x", &"1".repeat(30)] {
            set(&mut s, "12");
            set(&mut s, bad);
            assert_eq!(s.planning_center_service_type, None, "{bad:?}");
        }
    }

    #[test]
    fn the_planning_center_sign_in_is_hidden_and_never_saved_with_its_access_token() {
        let mut state = AppState::for_test();
        state.settings.planning_center_auth = Some(PlanningCenterAuth {
            access_token: Some("pco-hidden-access".into()),
            refresh_token: Some("pco-hidden-refresh".into()),
            organization_name: Some("Test Church".into()),
            ..Default::default()
        });
        for shown in [format!("{:?}", state.settings), serde_json::to_string(&state.settings.view()).unwrap()] {
            assert!(!shown.contains("pco-hidden"), "{shown}");
            assert!(shown.contains("Test Church"), "{shown}");
        }
        let view = state.settings.view();
        assert_eq!(view.planning_center_status, "signed_in");
        state.save().unwrap();
        let text = std::fs::read_to_string(state.file.as_ref().unwrap()).unwrap();
        assert!(text.contains("pco-hidden-refresh") && !text.contains("pco-hidden-access"));
        assert_eq!(Settings::default().view().planning_center_status, "signed_out");
    }

    #[test]
    fn old_state_files_default_to_public() {
        let s: Settings = serde_json::from_value(serde_json::json!({
            "download_quality": "best",
            "output_folder": "",
            "modal_api_url": "x",
            "modal_api_key": null,
        }))
        .unwrap();
        assert_eq!(s.upload_privacy, "public");
    }
}
