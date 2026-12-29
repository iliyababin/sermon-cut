import { describe, expect, it } from "vitest";
import { initialMetadata, initialPreacher } from "./prefill";
import type { PlanMatch, TranscriptionResult } from "@/lib/types";

const transcription = (suggested_preacher: string | null): TranscriptionResult => ({
  segments: [],
  full_text: "",
  sermon_start: 60,
  sermon_end: 1800,
  suggested_title: "The Light That Came",
  suggested_description: "About light.",
  suggested_chapters: null,
  suggested_preacher,
});

const plan = { plan_id: "9001", service_type: "Youth Service" } as PlanMatch;

describe("the review's speaker", () => {
  it("is the saved one first, even when empty", () => {
    const video = { title: "a", review: { title: null, description: null, preacher: "Saved Name" }, transcription: transcription("AI Name") };
    expect(initialPreacher(video, ["Recent"])).toEqual({ preacher: "Saved Name", source: "saved" });
    // Cleared on purpose and saved: stays cleared.
    expect(initialPreacher({ ...video, review: { ...video.review, preacher: "" } }, ["Recent"])).toEqual({ preacher: "", source: "saved" });
  });

  it("is the AI's next, said to come from the plan when one matched", () => {
    const video = { title: "a", review: { title: null, description: null, preacher: null }, transcription: transcription(" Peter Sample ") };
    expect(initialPreacher(video, ["Recent"])).toEqual({ preacher: "Peter Sample", source: "ai" });
    expect(initialPreacher({ ...video, plan }, ["Recent"])).toEqual({ preacher: "Peter Sample", source: "plan" });
  });

  it("is the one the plan's team has down for the main sermon, ahead of the AI's", () => {
    const video = { title: "a", review: { title: null, description: null, preacher: null }, transcription: transcription("Andy") };
    const scheduled = { ...plan, main_speaker: " Andy Ivantsov " };
    expect(initialPreacher({ ...video, plan: scheduled }, ["Recent"])).toEqual({ preacher: "Andy Ivantsov", source: "team" });
    // A saved one still wins; an empty team slot falls back to the AI.
    const saved = { ...video, plan: scheduled, review: { ...video.review, preacher: "Saved" } };
    expect(initialPreacher(saved, [])).toEqual({ preacher: "Saved", source: "saved" });
    expect(initialPreacher({ ...video, plan: { ...plan, main_speaker: null } }, [])).toEqual({ preacher: "Andy", source: "plan" });
  });

  it("is the most recent one last, and nothing without one", () => {
    const video = { title: "a", review: { title: null, description: null, preacher: null }, transcription: transcription("  ") };
    expect(initialPreacher(video, ["Recent", "Older"])).toEqual({ preacher: "Recent", source: "recent" });
    expect(initialPreacher({ ...video, transcription: null }, [])).toEqual({ preacher: "", source: "none" });
  });

  it("comes with the saved or suggested title and description", () => {
    const video = { title: "file name", review: { title: null, description: null, preacher: null }, transcription: transcription("P") };
    expect(initialMetadata(video, [])).toEqual({
      title: "The Light That Came",
      description: "About light.",
      preacher: "P",
      preacherSource: "ai",
    });
    expect(initialMetadata({ ...video, transcription: null }, []).title).toBe("file name");
  });
});
