import { useEffect, useRef, useState } from "react";
import type { Settings as SettingsType } from "@/lib/types";
import { FieldError, type EditSetting, type Field } from "./fields";

interface SettingsSpeakersProps {
  settings: SettingsType;
  edit: EditSetting;
  flushField: (field: Field) => void;
  fieldErrors: Partial<Record<Field, string>>;
}

/** The names in the box, one a line; blank lines left out. (The backend
 * also drops repeats and trims; see state.rs `clean_preachers`.) */
export function speakerLines(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line !== "");
}

export function SettingsSpeakers({ settings, edit, flushField, fieldErrors }: SettingsSpeakersProps) {
  const saved = settings.recent_preachers.join("\n");
  // The box keeps what's typed (blank lines too) while it has focus; the
  // saved list replaces it otherwise, e.g. after a review adds a name.
  const [text, setText] = useState(saved);
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setText(saved);
  }, [saved]);

  return (
    <div className="bg-card border border-border rounded-lg p-6">
      <h3 className="text-lg font-semibold mb-4">Speakers</h3>
      <label htmlFor="settings-speakers" className="block text-sm font-medium mb-2">
        Speaker names
      </label>
      <p className="text-sm text-muted-foreground mb-2">
        Offered in the review's speaker box. One name a line; paste a whole list if you have one. Each speaker you
        save in a review moves to the top.
      </p>
      <textarea
        id="settings-speakers"
        rows={6}
        value={text}
        placeholder={"Stan Piddubnyy\nAndy Ivantsov"}
        onFocus={() => (focused.current = true)}
        onChange={(e) => {
          setText(e.target.value);
          edit("recent_preachers", speakerLines(e.target.value));
        }}
        onBlur={() => {
          focused.current = false;
          flushField("recent_preachers");
          setText(saved);
        }}
        className="w-full px-4 py-2 border border-input rounded-lg focus:outline-hidden focus:ring-2 focus:ring-ring bg-background font-mono text-sm"
      />
      <p className="text-xs text-muted-foreground mt-1">
        {settings.recent_preachers.length === 1 ? "1 name" : `${settings.recent_preachers.length} names`}
      </p>
      <FieldError message={fieldErrors.recent_preachers} />
    </div>
  );
}
