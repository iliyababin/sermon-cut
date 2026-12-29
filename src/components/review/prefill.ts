import type { VideoDetail } from "@/lib/types";

/** Where the review's speaker came from, for the note under the field. */
export type PreacherSource = "saved" | "team" | "plan" | "ai" | "recent" | "none";

type Prefillable = Pick<VideoDetail, "title" | "review" | "transcription"> & Partial<Pick<VideoDetail, "plan">>;

/** The speaker the review starts with: the one saved with the review, else
 * the one the Planning Center plan's team has down for the main sermon,
 * else the AI's (read from the plan's items when one matched), else the one
 * named most recently (`recent[0]`; leave `recent` empty to skip it). The
 * automatic upload counts a speaker in the same order (auto_upload.rs). */
export function initialPreacher(video: Prefillable, recent: string[]): { preacher: string; source: PreacherSource } {
  if (video.review.preacher != null) return { preacher: video.review.preacher, source: "saved" };
  const scheduled = video.plan?.main_speaker?.trim();
  if (scheduled) return { preacher: scheduled, source: "team" };
  const suggested = video.transcription?.suggested_preacher?.trim();
  if (suggested) return { preacher: suggested, source: video.plan ? "plan" : "ai" };
  if (recent[0]) return { preacher: recent[0], source: "recent" };
  return { preacher: "", source: "none" };
}

/** What the review starts with: saved edits first, then the AI's
 * suggestions (and for the speaker, see `initialPreacher`). */
export function initialMetadata(video: Prefillable, recent: string[]) {
  const { preacher, source } = initialPreacher(video, recent);
  return {
    title: video.review.title ?? video.transcription?.suggested_title ?? video.title,
    description: video.review.description ?? video.transcription?.suggested_description ?? "",
    preacher,
    preacherSource: source,
  };
}

/** The note under the speaker field for a name the user didn't type. */
export const PREACHER_NOTES: Partial<Record<PreacherSource, string>> = {
  team: "(scheduled for the main sermon in Planning Center)",
  plan: "(from the Planning Center plan — check it)",
  ai: "(suggested by the AI — check it)",
  recent: "(from last time — change if needed)",
};
