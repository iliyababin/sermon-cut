import { describe, expect, it, vi } from "vitest";
import {
  AutoUploadRefused,
  autoUploadState,
  dueUploads,
  formatCountdown,
  metadataBlocker,
  runAutoUpload,
  secondsLeft,
  uploadPlan,
  type AutoUploadDeps,
} from "./autoUpload";
import { renderKey } from "@/components/review/renderKey";
import type { LibraryVideo, Settings, VideoDetail } from "./types";

describe("the countdown", () => {
  it("counts whole seconds down to zero", () => {
    expect(secondsLeft(120_000, 0)).toBe(120);
    expect(secondsLeft(120_000, 119_001)).toBe(1);
    expect(secondsLeft(120_000, 120_000)).toBe(0);
    expect(secondsLeft(120_000, 500_000)).toBe(0);
    expect(formatCountdown(120)).toBe("2:00");
    expect(formatCountdown(65)).toBe("1:05");
    expect(formatCountdown(0)).toBe("0:00");
  });

  it("counts, comes due, or says why it waits", () => {
    expect(autoUploadState(null, 0, false)).toEqual({ kind: "none" });
    expect(autoUploadState({ starts_at: 10_000, blocked: null }, 0, false)).toEqual({ kind: "counting", seconds: 10 });
    expect(autoUploadState({ starts_at: 10_000, blocked: null }, 10_000, false)).toEqual({ kind: "due" });
    expect(autoUploadState({ starts_at: 10_000, blocked: null }, 10_000, true)).toEqual({ kind: "starting" });
    expect(autoUploadState({ starts_at: null, blocked: "Not uploaded automatically: no Planning Center match." }, 0, false)).toEqual({
      kind: "waiting",
      reason: "Not uploaded automatically: no Planning Center match.",
    });
    expect(autoUploadState({ starts_at: null, blocked: null }, 0, false)).toEqual({ kind: "none" });
  });

  it("starts only due videos waiting for review, once", () => {
    const v = (id: string, status: LibraryVideo["status"], starts_at: number | null) => ({
      id,
      status,
      auto_upload: { starts_at, blocked: starts_at == null ? "why" : null },
    });
    const videos = [v("due", "ready_for_review", 5), v("later", "ready_for_review", 50_000), v("blocked", "ready_for_review", null), v("uploading", "uploading", 5)];
    expect(dueUploads(videos, 10_000, new Set())).toEqual(["due"]);
    expect(dueUploads(videos, 10_000, new Set(["due"]))).toEqual([]);
    expect(dueUploads([{ id: "x", status: "ready_for_review", auto_upload: null }], 10_000, new Set())).toEqual([]);
  });

  it("needs a title and a speaker", () => {
    expect(metadataBlocker({ title: "Hope", preacher: "P" })).toBeNull();
    expect(metadataBlocker({ title: " <> ", preacher: "P" })).toBe("no title");
    expect(metadataBlocker({ title: "Hope", preacher: "  " })).toBe("no speaker name");
  });
});

const options = [
  { id: "thumbnail_option_1.jpg", path: "/v/1.jpg", render_from: "/v/1_raw.jpg", version: "1" },
  { id: "thumbnail_option_2.jpg", path: "/v/2.jpg", render_from: "/v/2_raw.jpg", version: "1" },
];

function detail(overrides: Partial<VideoDetail> = {}): VideoDetail {
  return {
    id: "vid1",
    file_name: "2026-12-22 19-28-00.mkv",
    file_path: "/lib/x.mkv",
    title: "2026-12-22 19-28-00",
    status: "ready_for_review",
    error: null,
    duration: 5400,
    size: 1,
    channel: null,
    source_url: null,
    hidden: false,
    uploads: [],
    added_at: "",
    thumbnail: null,
    processing_stage: null,
    processing_progress: null,
    processing_message: null,
    upload_progress: null,
    busy: false,
    queue_position: null,
    queue_length: null,
    transcription: {
      segments: [],
      full_text: "",
      sermon_start: 1800,
      sermon_end: 4200,
      suggested_title: "The Light That Came",
      suggested_description: "About light.",
      suggested_chapters: null,
      suggested_preacher: "Peter Sample",
    },
    trimmed_path: "/v/trimmed.mkv",
    trim_start: 1799.5,
    trim_end: 4200,
    thumbnail_options: options,
    renders: [],
    selected_source: options[1].id,
    selected_thumbnail: null,
    review: { title: null, description: null, preacher: null },
    duplicate_upload: null,
    ...overrides,
  };
}

const settings = {
  upload_privacy: "unlisted",
  youtube_playlist_id: "PL1",
  logo_path: "/logo.png",
  recent_preachers: ["Someone Else"],
} as Settings;

describe("the automatic upload", () => {
  it("sends what an untouched review would, with the top thumbnail", () => {
    const plan = uploadPlan(detail(), settings);
    expect(plan.title).toBe("The Light That Came");
    expect(plan.preacher).toBe("Peter Sample");
    expect(plan.option?.id).toBe("thumbnail_option_1.jpg");
    expect(plan.renderKey).toBe(renderKey(options[0], { title: plan.title, preacher: "Peter Sample", singleLine: false, logo: "/logo.png" }));
    expect([plan.startTime, plan.endTime, plan.privacy, plan.playlistId]).toEqual([1799.5, 4200, "unlisted", "PL1"]);
    expect(plan.youtubeDescription).toContain("About light.");
    expect(plan.youtubeDescription).toContain("Website:");
    // Never the last video's speaker.
    const noSpeaker = detail({ transcription: { ...detail().transcription!, suggested_preacher: null } });
    expect(() => uploadPlan(noSpeaker, settings)).toThrow("Not uploaded automatically: no speaker name.");
  });

  function fakes(overrides: Partial<AutoUploadDeps> = {}) {
    const order: string[] = [];
    const note = <T,>(name: string, value: T) => vi.fn(async () => {
      order.push(name);
      return value;
    });
    const deps: AutoUploadDeps = {
      flush: note("flush", undefined),
      start: note("start", undefined),
      getVideo: note("getVideo", detail()),
      getSettings: note("getSettings", settings),
      saveReview: note("saveReview", undefined),
      render: note("render", new Uint8Array([1, 2, 3])),
      saveRender: note("saveRender", "/v/r.jpg"),
      upload: note("upload", {}),
      ...overrides,
    };
    return { deps, order };
  }

  it("claims, saves the review, renders, then uploads", async () => {
    const { deps, order } = fakes();
    await runAutoUpload("vid1", deps);
    expect(order).toEqual(["flush", "start", "getVideo", "getSettings", "saveReview", "render", "saveRender", "upload"]);
    expect(deps.saveReview).toHaveBeenCalledWith(
      "vid1",
      { title: "The Light That Came", description: "About light.", preacher: "Peter Sample", singleLine: false },
      "thumbnail_option_1.jpg"
    );
    const plan = uploadPlan(detail(), settings);
    expect(deps.saveRender).toHaveBeenCalledWith("vid1", "thumbnail_option_1.jpg", plan.renderKey, new Uint8Array([1, 2, 3]));
    expect(deps.render).toHaveBeenCalledWith(options[0], plan.titleLines, "Peter Sample", "/logo.png");
  });

  it("reuses a current render and uploads the plain image when rendering fails", async () => {
    const key = uploadPlan(detail(), settings).renderKey!;
    const current = fakes({ getVideo: vi.fn(async () => detail({ renders: [{ source: options[0].id, path: "/v/r.jpg", render_key: key }] })) });
    await runAutoUpload("vid1", current.deps);
    expect(current.deps.render).not.toHaveBeenCalled();
    expect(current.deps.upload).toHaveBeenCalled();

    const failing = fakes({ render: vi.fn(async () => Promise.reject(new Error("canvas"))) });
    vi.spyOn(console, "error").mockImplementation(() => {});
    await runAutoUpload("vid1", failing.deps);
    expect(failing.deps.saveRender).not.toHaveBeenCalled();
    expect(failing.deps.upload).toHaveBeenCalled();
  });

  it("does nothing more once the start is refused", async () => {
    const { deps } = fakes({ start: vi.fn(async () => Promise.reject("Not uploaded automatically: not signed in to YouTube.")) });
    const err = await runAutoUpload("vid1", deps).catch((e) => e);
    expect(err).toBeInstanceOf(AutoUploadRefused);
    expect(err.message).toBe("Not uploaded automatically: not signed in to YouTube.");
    expect(deps.getVideo).not.toHaveBeenCalled();
    expect(deps.upload).not.toHaveBeenCalled();
  });
});
