import { createContext, useContext, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  autoUploadFailed,
  cancelAutoUpload,
  errorMessage,
  getLibrary,
  getSettings,
  getVideo,
  saveRenderedThumbnail,
  saveReview,
  startAutoUpload,
  UPLOAD_CANCELLED,
  UPLOAD_CANCELLED_MAYBE_FINISHED,
  youtubeUploadVideo,
} from "@/lib/tauri";
import {
  AutoUploadRefused,
  autoUploadState,
  dueUploads,
  runAutoUpload,
  type AutoUploadDeps,
  type AutoUploadState,
} from "@/lib/autoUpload";
import { runBeforeLeave } from "@/lib/beforeLeave";
import { renderThumbnailBatch } from "@/lib/thumbnailRenderer";
import { getDefaultTemplate, TEMPLATE_VERSION } from "@/templates";
import type { AutoUpload, LibraryVideo } from "@/lib/types";

export interface AutoUploads {
  /** What a video's automatic upload is doing now. */
  state: (videoId: string) => AutoUploadState;
  /** It's counting down (so an edit or "Review first" should stop it). */
  pending: (videoId: string) => boolean;
  cancel: (videoId: string) => void;
}

const none: AutoUploads = { state: () => ({ kind: "none" }), pending: () => false, cancel: () => {} };

export const AutoUploadContext = createContext<AutoUploads>(none);

/** The automatic uploads, for a card or the review screen. */
export function useAutoUploads(): AutoUploads {
  return useContext(AutoUploadContext);
}

const deps: AutoUploadDeps = {
  flush: runBeforeLeave,
  start: startAutoUpload,
  getVideo,
  getSettings,
  saveReview,
  render: async (option, titleLines, preacher, logo) => {
    const [result] = await renderThumbnailBatch(getDefaultTemplate(), [option.render_from], titleLines, preacher, { logoPath: logo });
    return result.imageData;
  },
  saveRender: (videoId, source, key, bytes) => saveRenderedThumbnail(videoId, source, key, TEMPLATE_VERSION, bytes),
  upload: (plan, videoId) =>
    youtubeUploadVideo(
      videoId,
      plan.title,
      plan.youtubeDescription,
      plan.option?.id,
      plan.renderKey,
      plan.privacy,
      plan.startTime,
      plan.endTime,
      plan.playlistId
    ),
};

/** Follows the library's automatic uploads, ticks their countdowns and
 * starts each one when its countdown ends. Mounted once, in App. */
export function useAutoUploadRunner(): AutoUploads {
  const [videos, setVideos] = useState<Pick<LibraryVideo, "id" | "status" | "auto_upload">[]>([]);
  const [now, setNow] = useState(() => Date.now());
  const [starting, setStarting] = useState<ReadonlySet<string>>(new Set());
  const startingRef = useRef(new Set<string>());
  // Started once this session: never again by itself (the backend refuses a
  // second claim too).
  const tried = useRef(new Set<string>());

  const refresh = () =>
    getLibrary()
      .then((view) => setVideos(view?.videos ?? []))
      .catch(() => {});

  useEffect(() => {
    void refresh();
    const unlisten = listen("library-changed", () => void refresh());
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const counting = videos.some((v) => v.auto_upload?.starts_at != null);
  useEffect(() => {
    if (!counting) return;
    setNow(Date.now());
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(tick);
  }, [counting]);

  const setStartingIds = (update: (s: Set<string>) => void) => {
    update(startingRef.current);
    setStarting(new Set(startingRef.current));
  };

  useEffect(() => {
    for (const id of dueUploads(videos, now, startingRef.current)) {
      if (tried.current.has(id)) continue;
      tried.current.add(id);
      setStartingIds((s) => s.add(id));
      runAutoUpload(id, deps)
        .catch((err) => {
          const message = errorMessage(err);
          // A refused start already says why on the card, and a cancel
          // clicked during the upload isn't a failure.
          if (err instanceof AutoUploadRefused || message === UPLOAD_CANCELLED || message === UPLOAD_CANCELLED_MAYBE_FINISHED) {
            return;
          }
          console.error("The automatic upload failed:", err);
          return autoUploadFailed(id, message).catch(() => {});
        })
        .finally(() => {
          setStartingIds((s) => s.delete(id));
          void refresh();
        });
    }
  }, [videos, now]);

  const offer = (id: string): AutoUpload | null | undefined => videos.find((v) => v.id === id)?.auto_upload;
  return {
    state: (id) => autoUploadState(offer(id), now, starting.has(id)),
    pending: (id) => autoUploadState(offer(id), now, starting.has(id)).kind === "counting",
    cancel: (id) => {
      setVideos((list) => list.map((v) => (v.id === id ? { ...v, auto_upload: null } : v)));
      cancelAutoUpload(id)
        .catch((err) => console.error("Couldn't cancel the automatic upload:", err))
        .finally(() => void refresh());
    },
  };
}
