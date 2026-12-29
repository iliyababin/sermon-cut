import type { Settings, SettingsPatch } from "./types";

/** The fields a user can edit in Settings; everything else is the app's. */
export const EDITABLE_SETTINGS = [
  "download_quality",
  "output_folder",
  "modal_api_url",
  "modal_api_key",
  "logo_path",
  "youtube_playlist_id",
  "auto_process",
  "auto_upload",
  "auto_upload_max_age_days",
  "auto_upload_delay_minutes",
  "planning_center_service_type",
  "recent_preachers",
] as const satisfies readonly (keyof Settings & keyof SettingsPatch)[];

/** What changed between the saved settings and the edited ones, as a patch.
 * Cleared optional fields are sent as ""; lists are compared by content. */
export function settingsPatch(saved: Settings, edited: Settings): SettingsPatch {
  const patch: SettingsPatch = {};
  const same = (a: unknown, b: unknown) => (Array.isArray(a) || Array.isArray(b) ? JSON.stringify(a) === JSON.stringify(b) : a === b);
  for (const key of EDITABLE_SETTINGS) {
    const value = edited[key] ?? "";
    if (!same(value, saved[key] ?? "")) (patch as Record<string, unknown>)[key] = value;
  }
  return patch;
}
