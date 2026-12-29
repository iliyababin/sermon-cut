import { Loader2, LogOut } from "lucide-react";
import { YoutubeIcon } from "@/components/YoutubeIcon";
import type { PlaylistInfo, Settings as SettingsType, YouTubeAuthStatus } from "@/lib/types";
import { ErrorBanner } from "../ErrorBanner";
import { FieldError, type EditSetting, type Field } from "./fields";

interface SettingsYouTubeProps {
  settings: SettingsType;
  edit: EditSetting;
  fieldErrors: Partial<Record<Field, string>>;
  youtubeAuth: YouTubeAuthStatus | null;
  youtubeLoading: boolean;
  youtubeError: string | null;
  handleYoutubeSignIn: () => void;
  handleYoutubeSignOut: () => void;
  playlists: PlaylistInfo[];
  playlistsLoading: boolean;
  playlistsError: string | null;
  loadPlaylists: () => void;
}

export function SettingsYouTube({
  settings,
  edit,
  fieldErrors,
  youtubeAuth,
  youtubeLoading,
  youtubeError,
  handleYoutubeSignIn,
  handleYoutubeSignOut,
  playlists,
  playlistsLoading,
  playlistsError,
  loadPlaylists,
}: SettingsYouTubeProps) {
  return (
    <div className="bg-card border border-border rounded-lg p-6">
      <h3 className="text-lg font-semibold mb-4">YouTube Account</h3>
      <p className="text-sm text-muted-foreground mb-4">
        Connect your YouTube account to upload processed videos directly.
      </p>

      {youtubeAuth?.is_authenticated ? (
        <div className="flex items-center justify-between p-4 bg-muted rounded-lg">
          <div className="flex items-center gap-3">
            <div className="w-10 h-10 bg-red-600 rounded-full flex items-center justify-center">
              <YoutubeIcon className="w-5 h-5 text-white" />
            </div>
            <div>
              <p className="font-medium">{youtubeAuth.channel_name}</p>
              <p className="text-sm text-muted-foreground">Connected</p>
            </div>
          </div>
          <button
            onClick={handleYoutubeSignOut}
            disabled={youtubeLoading}
            className="px-4 py-2 bg-secondary text-secondary-foreground rounded-lg hover:bg-secondary/80 disabled:opacity-50 flex items-center gap-2 transition-colors"
          >
            {youtubeLoading ? (
              <Loader2 className="w-4 h-4 animate-spin" />
            ) : (
              <LogOut className="w-4 h-4" />
            )}
            Sign Out
          </button>
        </div>
      ) : (
        <button
          onClick={handleYoutubeSignIn}
          title={youtubeLoading ? "Finish signing in in the browser, or click to start again" : undefined}
          className="w-full px-4 py-3 bg-red-600 text-white rounded-lg hover:bg-red-700 disabled:opacity-50 flex items-center justify-center gap-2 transition-colors"
        >
          {youtubeLoading ? (
            <>
              <Loader2 className="w-5 h-5 animate-spin" />
              Waiting for the browser… (click to start again)
            </>
          ) : (
            <>
              <YoutubeIcon className="w-5 h-5" />
              Sign in with YouTube
            </>
          )}
        </button>
      )}

      {youtubeError && (
        <ErrorBanner className="mt-3" message={youtubeError} />
      )}

      {youtubeAuth?.is_authenticated && (
        <div className="mt-4">
          <label htmlFor="settings-playlist" className="block text-sm font-medium mb-2">
            Upload Playlist
          </label>
          <p className="text-sm text-muted-foreground mb-2">
            Automatically add uploaded videos to a playlist.
          </p>
          {playlistsLoading ? (
            <div className="flex items-center gap-2 text-sm text-muted-foreground py-2">
              <Loader2 className="w-4 h-4 animate-spin" />
              Loading playlists...
            </div>
          ) : (
            <select
              id="settings-playlist"
              value={settings.youtube_playlist_id ?? ""}
              onChange={(e) => edit("youtube_playlist_id", e.target.value || null, 0)}
              className="w-full px-4 py-2 border border-input rounded-lg focus:outline-hidden focus:ring-2 focus:ring-ring bg-background"
            >
              <option value="">None</option>
              {playlists.map((pl) => (
                <option key={pl.id} value={pl.id}>
                  {pl.title}
                </option>
              ))}
            </select>
          )}
          {playlistsError && (
            <ErrorBanner className="mt-2" message={playlistsError} onRetry={loadPlaylists} />
          )}
          <FieldError message={fieldErrors.youtube_playlist_id} />
        </div>
      )}

      <div className="mt-4">
        <label className="flex items-start gap-3 cursor-pointer">
          <input
            type="checkbox"
            checked={settings.auto_upload}
            onChange={(e) => edit("auto_upload", e.target.checked, 0)}
            className="mt-1 rounded"
          />
          <span>
            <span className="block text-sm font-medium">Upload new recordings automatically</span>
            <span className="block text-sm text-muted-foreground">
              When a recording that was processed automatically matches a Planning Center plan with a sermon, and
              has a title and a speaker, it uploads after a countdown (with the default playlist and the last
              privacy used), unless you cancel it or review it first. Only while Sermon Cut is open.
            </span>
          </span>
        </label>
        <FieldError message={fieldErrors.auto_upload} />

        <div className={`mt-3 ml-7 grid gap-3 sm:grid-cols-2 ${settings.auto_upload ? "" : "opacity-50"}`}>
          <NumberSetting
            id="settings-auto-upload-days"
            label="Only recordings from the last"
            unit={(n) => (n === 1 ? "day" : "days")}
            value={settings.auto_upload_max_age_days}
            min={1}
            max={30}
            disabled={!settings.auto_upload}
            onChange={(n) => edit("auto_upload_max_age_days", n)}
            hint="Older ones found in the folder wait for you."
          />
          <NumberSetting
            id="settings-auto-upload-delay"
            label="Countdown before uploading"
            unit={(n) => (n === 1 ? "minute" : "minutes")}
            value={settings.auto_upload_delay_minutes}
            min={0}
            max={60}
            disabled={!settings.auto_upload}
            onChange={(n) => edit("auto_upload_delay_minutes", n)}
            hint="Time to cancel or review first."
          />
        </div>
        <FieldError message={fieldErrors.auto_upload_max_age_days ?? fieldErrors.auto_upload_delay_minutes} />
      </div>
    </div>
  );
}

/** A whole number in [min, max]; out of range or not a number is moved
 * into it (the backend clamps the same way). */
export function clampWhole(raw: string, min: number, max: number, fallback: number): number {
  const n = Math.round(Number(raw));
  return raw.trim() === "" || !Number.isFinite(n) ? fallback : Math.min(max, Math.max(min, n));
}

function NumberSetting(props: {
  id: string;
  label: string;
  unit: (n: number) => string;
  value: number;
  min: number;
  max: number;
  disabled: boolean;
  onChange: (n: number) => void;
  hint: string;
}) {
  return (
    <div>
      <label htmlFor={props.id} className="block text-sm font-medium mb-1">
        {props.label}
      </label>
      <div className="flex items-center gap-2">
        <input
          id={props.id}
          type="number"
          min={props.min}
          max={props.max}
          step={1}
          value={props.value}
          disabled={props.disabled}
          onChange={(e) => props.onChange(clampWhole(e.target.value, props.min, props.max, props.value))}
          className="w-20 px-3 py-1.5 border border-input rounded-lg focus:outline-hidden focus:ring-2 focus:ring-ring bg-background disabled:cursor-not-allowed"
        />
        <span className="text-sm text-muted-foreground">{props.unit(props.value)}</span>
      </div>
      <p className="text-xs text-muted-foreground mt-1">{props.hint}</p>
    </div>
  );
}
