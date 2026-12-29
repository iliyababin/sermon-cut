import type { OnYouTube, SentThumbnail, YouTubeUpdate } from "@/lib/types";

/** What "Update on YouTube" would give the video: the title and
 * description as the upload sends them, and the thumbnail. */
export interface Wanted {
  title: string;
  description: string;
  thumbnail: SentThumbnail | null;
}

/**
 * The thumbnail an upload or update sends for the selected option, as the
 * backend resolves it: the option's render when it was made with the
 * current key, else the plain image (no key). Null without an option.
 */
export function sentThumbnail(
  source: string | null | undefined,
  keys: Record<string, string>,
  renders: Record<string, { key: string }>
): SentThumbnail | null {
  if (!source) return null;
  const key = keys[source];
  return { source, render_key: key !== undefined && renders[source]?.key === key ? key : null };
}

/** What differs from what YouTube has; unknown (an older upload, or a
 * step that didn't work) counts as different, so it can be sent. */
export function differsFromYoutube(on: OnYouTube | null | undefined, wanted: Wanted): { thumbnail: boolean; metadata: boolean } {
  const known = on ?? {};
  const thumbnail =
    wanted.thumbnail !== null &&
    (!known.thumbnail ||
      known.thumbnail.source !== wanted.thumbnail.source ||
      (known.thumbnail.render_key ?? null) !== (wanted.thumbnail.render_key ?? null));
  const metadata =
    known.title == null ||
    known.description == null ||
    known.title !== wanted.title ||
    known.description !== wanted.description;
  return { thumbnail, metadata };
}

export const UPDATED_WITH_THUMBNAIL = "Updated on YouTube — the new thumbnail can take a few minutes to show.";

/** What to say after an update; `ok` false when part of it failed. */
export function updateNotice(result: YouTubeUpdate): { ok: boolean; text: string } {
  const { thumbnail_updated: thumb, metadata_updated: meta, error } = result;
  if (error) {
    const done = thumb
      ? "The thumbnail is updated on YouTube (it can take a few minutes to show)."
      : "The title and description are updated on YouTube.";
    return { ok: false, text: `${done} ${error}` };
  }
  if (thumb) return { ok: true, text: UPDATED_WITH_THUMBNAIL };
  if (meta) return { ok: true, text: "Updated on YouTube." };
  return { ok: true, text: "YouTube already has this thumbnail, title and description." };
}
