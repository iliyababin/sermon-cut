import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, ...rest: unknown[]) => invoke(cmd, ...rest),
  convertFileSrc: (p: string) => `asset://${p}`,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("@/lib/thumbnailRenderer", () => ({
  renderThumbnailBatch: vi.fn(() => Promise.resolve([{ imageData: new Uint8Array([9]) }])),
}));

import { AutoUploadContext, useAutoUploadRunner, type AutoUploads } from "./useAutoUpload";
import { AutoUploadNotice } from "@/components/AutoUploadNotice";

afterEach(cleanup);

describe("the countdown notice", () => {
  it("shows the time left, and Review first stops it before opening", () => {
    const cancel = vi.fn();
    const open = vi.fn();
    const auto: AutoUploads = { state: () => ({ kind: "counting", seconds: 95 }), pending: () => true, cancel };
    render(
      <AutoUploadContext.Provider value={auto}>
        <AutoUploadNotice videoId="vid1" onReviewFirst={open} />
      </AutoUploadContext.Provider>
    );
    expect(screen.getByText("1:35")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Review first" }));
    expect(cancel).toHaveBeenCalledWith("vid1");
    expect(open).toHaveBeenCalled();
  });

  it("says why a recording waits", () => {
    const auto: AutoUploads = {
      state: () => ({ kind: "waiting", reason: "Not uploaded automatically: no Planning Center match." }),
      pending: () => false,
      cancel: vi.fn(),
    };
    render(
      <AutoUploadContext.Provider value={auto}>
        <AutoUploadNotice videoId="vid1" />
      </AutoUploadContext.Provider>
    );
    expect(screen.getByText("Not uploaded automatically: no Planning Center match.")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("the runner", () => {
  let startsAt: number | null = 0;
  beforeEach(() => {
    invoke.mockReset();
    startsAt = Date.now() + 1500;
    invoke.mockImplementation((cmd: string) => {
      switch (cmd) {
        case "get_library":
          return Promise.resolve({
            videos: [{ id: "vid1", status: "ready_for_review", auto_upload: startsAt == null ? null : { starts_at: startsAt, blocked: null } }],
          });
        case "start_auto_upload":
          // Claimed: the library has no offer any more.
          startsAt = null;
          return Promise.resolve();
        case "get_video":
          return Promise.resolve({
            id: "vid1",
            title: "x",
            status: "ready_for_review",
            duration: 600,
            transcription: {
              sermon_start: 10,
              sermon_end: 500,
              suggested_title: "Hope",
              suggested_description: "d",
              suggested_chapters: null,
              suggested_preacher: "Peter Sample",
            },
            trim_start: 10,
            trim_end: 500,
            thumbnail_options: [{ id: "t1.jpg", path: "/t1.jpg", render_from: "/t1_raw.jpg", version: "1" }],
            renders: [],
            review: { title: null, description: null, preacher: null },
          });
        case "get_settings":
          return Promise.resolve({ upload_privacy: "public", youtube_playlist_id: null, logo_path: null, recent_preachers: [] });
        case "youtube_upload_video":
          return Promise.resolve({ url: "https://youtu.be/x", video_id: "x", warnings: [] });
        default:
          return Promise.resolve(null);
      }
    });
  });

  it("starts the upload once when the countdown ends, not before", async () => {
    const { result } = renderHook(() => useAutoUploadRunner());
    await waitFor(() => expect(result.current.state("vid1").kind).toBe("counting"));
    expect(invoke.mock.calls.some(([c]) => c === "start_auto_upload")).toBe(false);
    await waitFor(() => expect(invoke.mock.calls.filter(([c]) => c === "youtube_upload_video")).toHaveLength(1), { timeout: 4000 });
    const [, args] = invoke.mock.calls.find(([c]) => c === "youtube_upload_video")!;
    expect(args).toMatchObject({ videoId: "vid1", title: "Hope", thumbnailSource: "t1.jpg", privacy: "public", playlistId: "" });
    expect(invoke.mock.calls.filter(([c]) => c === "start_auto_upload")).toHaveLength(1);
    expect(invoke.mock.calls.some(([c]) => c === "save_rendered_thumbnail")).toBe(true);
  });

  it("never starts one twice, even if the library still lists it", async () => {
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation((cmd: string, args?: unknown) => (cmd === "start_auto_upload" ? Promise.resolve() : base(cmd, args)));
    renderHook(() => useAutoUploadRunner());
    await waitFor(() => expect(invoke.mock.calls.filter(([c]) => c === "youtube_upload_video")).toHaveLength(1), { timeout: 4000 });
    await new Promise((r) => setTimeout(r, 1500));
    expect(invoke.mock.calls.filter(([c]) => c === "start_auto_upload")).toHaveLength(1);
  });

  it("a cancel stops it", async () => {
    const { result } = renderHook(() => useAutoUploadRunner());
    await waitFor(() => expect(result.current.pending("vid1")).toBe(true));
    invoke.mockImplementation((cmd: string) =>
      cmd === "get_library" ? Promise.resolve({ videos: [{ id: "vid1", status: "ready_for_review", auto_upload: null }] }) : Promise.resolve(null)
    );
    act(() => result.current.cancel("vid1"));
    expect(result.current.state("vid1").kind).toBe("none");
    await new Promise((r) => setTimeout(r, 2000));
    expect(invoke.mock.calls.some(([c]) => c === "cancel_auto_upload")).toBe(true);
    expect(invoke.mock.calls.some(([c]) => c === "start_auto_upload")).toBe(false);
  });
});
