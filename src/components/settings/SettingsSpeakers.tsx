import { useEffect, useRef, useState } from "react";
import { CalendarCheck, Loader2 } from "lucide-react";
import { errorMessage, planningCenterSpeakers } from "@/lib/tauri";
import type { Settings as SettingsType } from "@/lib/types";
import { ErrorBanner } from "../ErrorBanner";
import { FieldError, type EditSetting, type Field } from "./fields";

interface SettingsSpeakersProps {
  settings: SettingsType;
  edit: EditSetting;
  flushField: (field: Field) => void;
  fieldErrors: Partial<Record<Field, string>>;
  /** Signed in to Planning Center with a service chosen. */
  planningCenterReady: boolean;
}

/** The names in the box, one a line; blank lines left out. (The backend
 * also drops repeats and trims; see state.rs `clean_preachers`.) */
export function speakerLines(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line !== "");
}

/** `current` with the names from `more` it doesn't have yet (ignoring
 * case) added at the end, and how many were added. */
export function mergeSpeakers(current: string[], more: string[]): { list: string[]; added: number } {
  const list = [...current];
  for (const name of more) {
    if (!list.some((n) => n.toLowerCase() === name.toLowerCase())) list.push(name);
  }
  return { list, added: list.length - current.length };
}

export function SettingsSpeakers({ settings, edit, flushField, fieldErrors, planningCenterReady }: SettingsSpeakersProps) {
  const [fetching, setFetching] = useState(false);
  const [fetchNote, setFetchNote] = useState<string | null>(null);
  const [fetchError, setFetchError] = useState<string | null>(null);
  const addFromPlanningCenter = async () => {
    setFetching(true);
    setFetchNote(null);
    setFetchError(null);
    try {
      const { list, added } = mergeSpeakers(settings.recent_preachers, await planningCenterSpeakers());
      if (added > 0) edit("recent_preachers", list, 0);
      setFetchNote(added === 0 ? "No new names in Planning Center." : `Added ${added === 1 ? "1 name" : `${added} names`} from Planning Center.`);
    } catch (err) {
      setFetchError(errorMessage(err, "Couldn't get the speakers from Planning Center"));
    } finally {
      setFetching(false);
    }
  };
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
      <div className="flex flex-wrap items-center justify-between gap-2 mt-2">
        <p className="text-xs text-muted-foreground">
          {settings.recent_preachers.length === 1 ? "1 name" : `${settings.recent_preachers.length} names`}
        </p>
        <button
          onClick={addFromPlanningCenter}
          disabled={!planningCenterReady || fetching}
          title={planningCenterReady ? undefined : "Sign in to Planning Center and choose your service first"}
          className="px-3 py-1.5 text-sm bg-secondary text-secondary-foreground rounded-lg hover:bg-secondary/80 disabled:opacity-50 flex items-center gap-2 transition-colors"
        >
          {fetching ? <Loader2 className="w-4 h-4 animate-spin" /> : <CalendarCheck className="w-4 h-4" />}
          Add speakers from Planning Center
        </button>
      </div>
      <p className="text-xs text-muted-foreground mt-1">
        From Planning Center: who can be scheduled for the main sermon, and who was in the last 30 plans.
      </p>
      {fetchNote && <p className="text-sm text-muted-foreground mt-2">{fetchNote}</p>}
      {fetchError && <ErrorBanner className="mt-2" message={fetchError} onRetry={addFromPlanningCenter} />}
      <FieldError message={fieldErrors.recent_preachers} />
    </div>
  );
}
