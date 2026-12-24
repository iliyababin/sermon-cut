import { describe, expect, it } from "vitest";
import { settingsPatch } from "./settingsPatch";
import type { Settings } from "./types";

const saved: Settings = {
  download_quality: "best",
  output_folder: "/lib",
  modal_api_url: "https://x",
  modal_api_key: "k",
  logo_path: null,
  youtube_playlist_id: "PL1",
  upload_privacy: "public",
  youtube_signed_in: true,
  youtube_channel_name: "Youth",  recent_preachers: [],
  auto_process: false,
  auto_upload: true,
  planning_center_status: "signed_out",
  planning_center_organization: null,
  planning_center_user: null,
  planning_center_service_types: [],
};

describe("settingsPatch", () => {
  it("is empty when nothing changed", () => {
    expect(settingsPatch(saved, { ...saved })).toEqual({});
  });

  it("sends only edited fields, with cleared ones as empty strings", () => {
    const edited = { ...saved, download_quality: "720p", modal_api_key: null, logo_path: "/l.png" };
    expect(settingsPatch(saved, edited)).toEqual({
      download_quality: "720p",
      modal_api_key: "",
      logo_path: "/l.png",
    });
  });

  it("sends the auto-process switch as a boolean", () => {
    expect(settingsPatch(saved, { ...saved, auto_process: true })).toEqual({ auto_process: true });
    expect(settingsPatch({ ...saved, auto_process: true }, saved)).toEqual({ auto_process: false });
  });

  it("sends the chosen service types when the list changed", () => {
    expect(settingsPatch(saved, { ...saved, planning_center_service_types: ["11"] })).toEqual({
      planning_center_service_types: ["11"],
    });
    const chosen = { ...saved, planning_center_service_types: ["11", "12"] };
    expect(settingsPatch(chosen, { ...chosen, planning_center_service_types: ["11", "12"] })).toEqual({});
    expect(settingsPatch(chosen, { ...chosen, auto_upload: false })).toEqual({ auto_upload: false });
  });

  it("never sends app-owned fields", () => {
    const edited: Settings = {
      ...saved,
      upload_privacy: "private",
      youtube_signed_in: false,
      youtube_channel_name: null,
      planning_center_status: "expired",
      planning_center_organization: "Church",
    };
    expect(settingsPatch(saved, edited)).toEqual({});
  });
});
