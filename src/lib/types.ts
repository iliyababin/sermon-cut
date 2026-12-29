export interface VideoInfo {
  id: string;
  title: string;
  url: string;
  thumbnail: string | null;
  duration: number | null;
  channel: string | null;
  upload_date: string | null;
  file_path: string | null;
  audio_path: string | null;
  thumbnail_path: string | null;
  transcription: TranscriptionResult | null;
  status: VideoStatus;
  download_progress: number;
  created_at: string;
  // Processing results
  trimmed_path: string | null;
  thumbnail_options: string[] | null;
  processing_stage: ProcessingStage | null;
  processing_progress: number | null;
}

export type VideoStatus =
  | "pending"
  | "downloading"
  | "downloaded"
  | "extracting_audio"
  | "audio_ready"
  | "transcribing"
  | "transcribed"
  | "processing"
  | "ready"
  | "ready_for_review"
  | "error";

export type LibraryStatus =
  | "copying"
  | "unreadable"
  | "new"
  | "too_long"
  | "queued"
  | "processing"
  | "uploading"
  | "ready_for_review"
  | "done"
  | "error"
  | "missing";

export interface UploadRecord {
  url: string;
  uploaded_at: string;
  file_hash: string;
  privacy?: UploadPrivacy | null;
  playlist_id?: string | null;
  /** YouTube's id for the video (uploads since 0.5). */
  video_id?: string | null;
  /** What didn't work after the upload. */
  warnings?: UploadWarning[];
  /** What YouTube has, as Sermon Cut last set it; missing (or a missing
   * part) is unknown, e.g. an upload from an older version. */
  on_youtube?: OnYouTube;
}

export interface OnYouTube {
  title?: string | null;
  description?: string | null;
  thumbnail?: SentThumbnail | null;
}

/** A thumbnail option sent to YouTube, by its id (source file name), and
 * the key of the render sent (null: the plain image). */
export interface SentThumbnail {
  source: string;
  render_key?: string | null;
}

/** What "Update on YouTube" did. `error`: the part that failed when the
 * other part worked. */
export interface YouTubeUpdate {
  thumbnail_updated: boolean;
  metadata_updated: boolean;
  error: string | null;
  upload: UploadRecord | null;
}

export interface UploadWarning {
  kind: "thumbnail" | "captions" | "playlist";
  message: string;
}

/** A stored upload session that turned out finished when the next upload
 * began: that video is what YouTube has, and the new upload didn't happen. */
export interface EarlierUpload {
  /** It was another file (the cut before a re-trim). */
  new_cut: boolean;
  /** Same file; the title, description or privacy changed since. */
  metadata_changed: boolean;
}

/** What youtube_upload_video resolves with. */
export interface UploadOutcome {
  url: string;
  video_id: string;
  warnings: UploadWarning[];
  earlier?: EarlierUpload | null;
  /** It finished before a cancel could stop it. */
  before_cancel?: boolean;
}

/** A video in the library folder. */
export interface LibraryVideo {
  id: string;
  file_name: string;
  file_path: string;
  title: string;
  status: LibraryStatus;
  error: string | null;
  duration: number | null;
  size: number;
  channel: string | null;
  source_url: string | null;
  hidden: boolean;
  uploads: UploadRecord[];
  added_at: string;
  thumbnail: string | null;
  processing_stage: ProcessingStage | null;
  processing_progress: number | null;
  processing_message: string | null;
  /** Percent of a YouTube upload in progress. */
  upload_progress: number | null;
  busy: boolean;
  /** For a queued video, its place in line, counting the one being
   * processed as the first ("2 of 3"). */
  queue_position: number | null;
  queue_length: number | null;
  /** A new recording's automatic upload: counting down, or why it waits
   * (this session only). */
  auto_upload?: AutoUpload | null;
}

export interface AutoUpload {
  /** When the upload starts (ms since the epoch), unless cancelled. */
  starts_at: number | null;
  /** Why it won't start by itself. */
  blocked: string | null;
}

/** The Planning Center plan a recording was matched to. */
export interface PlanMatch {
  plan_id: string;
  service_type_id: string;
  service_type: string;
  plan_title: string | null;
  /** When the service starts (RFC 3339). */
  starts_at: string;
  plan_url: string;
  /** What the AI was told about the service. */
  context: string;
  /** Who the plan's team has down for the main sermon ("Main Sermon",
   * "Preacher"...): the speaker, ahead of the AI's guess. */
  main_speaker?: string | null;
}

export interface ServiceType {
  id: string;
  name: string;
}

export interface DownloadItem {
  job_id: string;
  youtube_id: string;
  title: string;
}

export interface LibraryView {
  folder: string;
  available: boolean;
  writable: boolean;
  message: string | null;
  locked_by: string | null;
  tool_problem: string | null;
  videos: LibraryVideo[];
  downloads: DownloadItem[];
  notices: string[];
  max_transcribe_secs: number;
}

/** Disk space per video and on the library's drive (get_storage). */
export interface StorageView {
  videos: VideoStorage[];
  /** Sermon Cut's files that belong to no video. */
  other: number;
  /** The library's drive; null if it couldn't be read. */
  disk_free: number | null;
  disk_total: number | null;
}

export interface VideoStorage {
  id: string;
  /** The recording in the library folder. */
  original: number;
  /** Sermon Cut's files for it: the cut, audio, thumbnails. */
  files: number;
}

export interface Review {
  title: string | null;
  description: string | null;
  preacher: string | null;
  /** The thumbnail title on one line; missing when false. */
  single_line?: boolean;
}

/** Everything the review screen needs. */
export interface VideoDetail extends LibraryVideo {
  transcription: TranscriptionResult | null;
  trimmed_path: string | null;
  trim_start: number | null;
  trim_end: number | null;
  thumbnail_options: ThumbnailOption[];
  /** Stored template renders, at most one per source. */
  renders: ThumbnailRender[];
  /** The selected source's id. */
  selected_source: string | null;
  selected_thumbnail: string | null;
  review: Review;
  /** YouTube URL of another library entry with the same file that was
   * already uploaded. */
  duplicate_upload: string | null;
  /** The Planning Center plan it was matched to. */
  plan?: PlanMatch | null;
}

/** A thumbnail source: a generated crop or a custom one. */
export interface ThumbnailOption {
  /** Its file name; stable, so renders and the selection are keyed by it. */
  id: string;
  path: string;
  /** The image the template draws over. */
  render_from: string;
  /** Changes when the image is regenerated. */
  version: string;
}

export interface ThumbnailRender {
  source: string;
  path: string;
  render_key: string;
}

export type ProcessingStage =
  | "extracting_audio"
  | "transcribing"
  | "trimming"
  | "generating_thumbnails"
  | "complete"
  | "error";

export interface TranscriptSegment {
  start: number;
  end: number;
  text: string;
}

export interface Chapter {
  time: number;
  title: string;
}

export interface TranscriptionResult {
  segments: TranscriptSegment[];
  full_text: string;
  sermon_start: number | null;
  sermon_end: number | null;
  suggested_title: string | null;
  suggested_description: string | null;
  suggested_chapters: Chapter[] | null;
  /** The speaker, as the AI read it (from the service plan when there was one). */
  suggested_preacher?: string | null;
  /** Why the AI couldn't find the sermon; the whole video was kept. */
  analysis_error?: string | null;
  /** The AI ran but found no sermon, and says why (newer servers). */
  no_sermon_reason?: string | null;
}

export interface YouTubeAuthStatus {
  is_authenticated: boolean;
  channel_name: string | null;
  channel_id: string | null;
}

export type UploadPrivacy = "public" | "unlisted" | "private";

/** Settings as the app shows them. Sign-in tokens never leave the backend. */
export interface Settings {
  download_quality: string;
  output_folder: string;
  modal_api_url: string;
  modal_api_key: string | null;
  logo_path: string | null;
  youtube_playlist_id: string | null;
  upload_privacy: UploadPrivacy;
  youtube_signed_in: boolean;
  youtube_channel_name: string | null;
  /** Speakers named in reviews, most recent first (the app keeps it). */
  recent_preachers: string[];
  /** Process videos that appear in the library folder from now on. */
  auto_process: boolean;
  /** Upload a new recording by itself when everything it needs is there. */
  auto_upload: boolean;
  /** Only a recording made at most this many days ago uploads by itself (1–30). */
  auto_upload_max_age_days: number;
  /** How long the countdown before an automatic upload runs (0–60). */
  auto_upload_delay_minutes: number;
  planning_center_status: "signed_out" | "signed_in" | "expired";
  planning_center_organization: string | null;
  planning_center_user: string | null;
  /** The service type id recordings are matched against; null: none chosen, no matching. */
  planning_center_service_type: string | null;
}

/** The settings a save may change. Absent fields are left alone; for the
 * optional ones an empty string clears them. */
export interface SettingsPatch {
  download_quality?: string;
  output_folder?: string;
  modal_api_url?: string;
  modal_api_key?: string;
  logo_path?: string;
  youtube_playlist_id?: string;
  auto_process?: boolean;
  auto_upload?: boolean;
  auto_upload_max_age_days?: number;
  auto_upload_delay_minutes?: number;
  planning_center_service_type?: string;
  recent_preachers?: string[];
}

export interface PlaylistInfo {
  id: string;
  title: string;
}

export interface CropRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A "download-progress" event. */
export interface DownloadProgress {
  video_id: string;
  progress: number;
  speed: string | null;
  eta: string | null;
  status: string;
}
