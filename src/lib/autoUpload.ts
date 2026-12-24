import type { AutoUpload, LibraryVideo, Settings, ThumbnailOption, UploadPrivacy, VideoDetail } from "./types";
import { initialMetadata } from "@/components/review/prefill";
import { renderKey } from "@/components/review/renderKey";
import { buildYoutubeDescription, SOCIAL_LINKS, youtubeTitle } from "./youtube";
import { splitTitleIntoLines } from "./utils";

/**
 * A new recording's automatic upload. The backend decides whether one may
 * upload by itself and when (`library::runtime::auto_upload`); this window
 * shows the countdown and, when it ends, renders the thumbnail and uploads
 * just as the review screen would. Only while the app is open: a countdown
 * that was going at quit is gone on the next start.
 */

/** Whole seconds until `startsAt`, never below 0. */
export function secondsLeft(startsAt: number, now: number): number {
  return Math.max(0, Math.ceil((startsAt - now) / 1000));
}

/** "1:59", "0:05". */
export function formatCountdown(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export type AutoUploadState =
  | { kind: "none" }
  | { kind: "counting"; seconds: number }
  /** The countdown has ended; about to start. */
  | { kind: "due" }
  /** This window is preparing it (thumbnail, metadata). */
  | { kind: "starting" }
  | { kind: "waiting"; reason: string };

/** What a card or the review shows for a video's automatic upload. */
export function autoUploadState(offer: AutoUpload | null | undefined, now: number, starting: boolean): AutoUploadState {
  if (starting) return { kind: "starting" };
  if (!offer) return { kind: "none" };
  if (offer.starts_at == null) return offer.blocked ? { kind: "waiting", reason: offer.blocked } : { kind: "none" };
  const seconds = secondsLeft(offer.starts_at, now);
  return seconds > 0 ? { kind: "counting", seconds } : { kind: "due" };
}

/** The videos whose countdown has ended, waiting for review, that this
 * window isn't already starting. */
export function dueUploads(
  videos: Pick<LibraryVideo, "id" | "status" | "auto_upload">[],
  now: number,
  starting: ReadonlySet<string>
): string[] {
  return videos
    .filter((v) => v.status === "ready_for_review" && !starting.has(v.id))
    .filter((v) => autoUploadState(v.auto_upload, now, false).kind === "due")
    .map((v) => v.id);
}

/** Why the upload can't go with this title and speaker, or null. */
export function metadataBlocker(meta: { title: string; preacher: string }): string | null {
  if (youtubeTitle(meta.title) === "") return "no title";
  if (meta.preacher.trim() === "") return "no speaker name";
  return null;
}

export interface AutoUploadPlan {
  title: string;
  preacher: string;
  /** What the review saves (the typed description). */
  description: string;
  /** What YouTube gets: with chapters and the links. */
  youtubeDescription: string;
  singleLine: boolean;
  titleLines: string[];
  /** The top-ranked thumbnail source (the first). */
  option: ThumbnailOption | null;
  renderKey: string | undefined;
  startTime: number;
  endTime: number;
  privacy: UploadPrivacy;
  playlistId: string;
}

/** Everything the automatic upload sends, as the review screen would send
 * it untouched: the saved review or the AI's title, description and
 * speaker (never the last video's speaker: nobody checks this one), the
 * first thumbnail rendered with the template, the default privacy and
 * playlist. Throws (saying why) when the title or speaker is missing. */
export function uploadPlan(
  video: VideoDetail,
  settings: Pick<Settings, "upload_privacy" | "youtube_playlist_id" | "logo_path">
): AutoUploadPlan {
  const meta = initialMetadata(video, []);
  const blocker = metadataBlocker(meta);
  if (blocker) throw new Error(`Not uploaded automatically: ${blocker}.`);
  const singleLine = video.review.single_line ?? false;
  const option = video.thumbnail_options[0] ?? null;
  const startTime = video.trim_start ?? video.transcription?.sermon_start ?? 0;
  const endTime = video.trim_end ?? video.transcription?.sermon_end ?? video.duration ?? 0;
  const chapters = video.transcription?.suggested_chapters ?? [];
  return {
    title: meta.title,
    preacher: meta.preacher,
    description: meta.description,
    youtubeDescription: buildYoutubeDescription({ description: meta.description, chapters, startTime, endTime, footer: SOCIAL_LINKS }),
    singleLine,
    titleLines: (singleLine ? [meta.title.trim()] : splitTitleIntoLines(meta.title)).filter((l) => l),
    option,
    renderKey: option
      ? renderKey(option, { title: meta.title, preacher: meta.preacher, singleLine, logo: settings.logo_path })
      : undefined,
    startTime,
    endTime,
    privacy: settings.upload_privacy,
    playlistId: settings.youtube_playlist_id ?? "",
  };
}

/** What `runAutoUpload` calls (the Tauri commands in the app, fakes in tests). */
export interface AutoUploadDeps {
  /** Save whatever an open review has pending first. */
  flush: () => Promise<void>;
  start: (videoId: string) => Promise<void>;
  getVideo: (videoId: string) => Promise<VideoDetail>;
  getSettings: () => Promise<Settings>;
  saveReview: (
    videoId: string,
    review: { title: string; description: string; preacher: string; singleLine: boolean },
    selectedSource: string | null
  ) => Promise<void>;
  /** The template drawn over `option`, as JPEG bytes. */
  render: (option: ThumbnailOption, titleLines: string[], preacher: string, logo: string | null) => Promise<Uint8Array>;
  saveRender: (videoId: string, source: string, key: string, bytes: Uint8Array) => Promise<string>;
  upload: (plan: AutoUploadPlan, videoId: string) => Promise<unknown>;
}

/** The backend refused to start it (cancelled, turned off, signed out...);
 * the card already says why. */
export class AutoUploadRefused extends Error {}

/** The countdown ended: claim the upload, save the review it uploads with
 * (the backend checks the render against it), render the thumbnail if the
 * stored one isn't current (a failed render uploads the plain image, as
 * the review does), then upload. Rejects with what went wrong. */
export async function runAutoUpload(videoId: string, deps: AutoUploadDeps): Promise<void> {
  await deps.flush().catch(() => {});
  try {
    await deps.start(videoId);
  } catch (err) {
    throw new AutoUploadRefused(err instanceof Error ? err.message : String(err));
  }
  const [video, settings] = await Promise.all([deps.getVideo(videoId), deps.getSettings()]);
  const plan = uploadPlan(video, settings);
  await deps.saveReview(
    videoId,
    { title: plan.title, description: plan.description, preacher: plan.preacher, singleLine: plan.singleLine },
    plan.option?.id ?? null
  );
  const { option, renderKey: key } = plan;
  if (option && key && !video.renders.some((r) => r.source === option.id && r.render_key === key)) {
    try {
      const bytes = await deps.render(option, plan.titleLines, plan.preacher, settings.logo_path ?? null);
      await deps.saveRender(videoId, option.id, key, bytes);
    } catch (err) {
      console.error("The automatic upload's thumbnail couldn't be rendered; using the plain image:", err);
    }
  }
  await deps.upload(plan, videoId);
}
