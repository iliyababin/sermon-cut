import { CalendarCheck, Loader2, LogOut } from "lucide-react";
import type { ServiceType, Settings as SettingsType } from "@/lib/types";
import { ErrorBanner } from "../ErrorBanner";
import { FieldError, type EditSetting, type Field } from "./fields";

interface SettingsPlanningCenterProps {
  settings: SettingsType;
  edit: EditSetting;
  fieldErrors: Partial<Record<Field, string>>;
  loading: boolean;
  error: string | null;
  onSignIn: () => void;
  onSignOut: () => void;
  serviceTypes: ServiceType[];
  serviceTypesLoading: boolean;
  serviceTypesError: string | null;
  loadServiceTypes: () => void;
}

/** The chosen service types after ticking or unticking `id`. None chosen
 * means all; unticking one of "all" chooses the others, and the last one
 * ticked stays ticked. */
export function toggleServiceType(chosen: string[], all: ServiceType[], id: string): string[] {
  const current = chosen.length === 0 ? all.map((t) => t.id) : chosen;
  const next = current.includes(id) ? current.filter((c) => c !== id) : [...current, id];
  if (next.length === 0) return chosen;
  // Every one ticked is the same as none chosen (new ones count too).
  return all.length > 0 && all.every((t) => next.includes(t.id)) ? [] : next;
}

export function SettingsPlanningCenter({
  settings,
  edit,
  fieldErrors,
  loading,
  error,
  onSignIn,
  onSignOut,
  serviceTypes,
  serviceTypesLoading,
  serviceTypesError,
  loadServiceTypes,
}: SettingsPlanningCenterProps) {
  const status = settings.planning_center_status;
  const chosen = settings.planning_center_service_types;
  return (
    <div className="bg-card border border-border rounded-lg p-6">
      <h3 className="text-lg font-semibold mb-4">Planning Center</h3>
      <p className="text-sm text-muted-foreground mb-4">
        Match each recording to its service plan, so the speaker and the sermon are filled in for you.
      </p>

      {status === "signed_in" ? (
        <div className="flex items-center justify-between p-4 bg-muted rounded-lg">
          <div className="flex items-center gap-3">
            <div className="w-10 h-10 bg-blue-600 rounded-full flex items-center justify-center">
              <CalendarCheck className="w-5 h-5 text-white" />
            </div>
            <div>
              <p className="font-medium">{settings.planning_center_organization ?? "Planning Center"}</p>
              <p className="text-sm text-muted-foreground">
                Connected{settings.planning_center_user ? ` as ${settings.planning_center_user}` : ""}
              </p>
            </div>
          </div>
          <button
            onClick={onSignOut}
            disabled={loading}
            className="px-4 py-2 bg-secondary text-secondary-foreground rounded-lg hover:bg-secondary/80 disabled:opacity-50 flex items-center gap-2 transition-colors"
          >
            {loading ? <Loader2 className="w-4 h-4 animate-spin" /> : <LogOut className="w-4 h-4" />}
            Sign Out
          </button>
        </div>
      ) : (
        <>
          {status === "expired" && (
            <ErrorBanner
              className="mb-3"
              message={`The Planning Center sign-in${settings.planning_center_organization ? ` for ${settings.planning_center_organization}` : ""} has expired. Sign in again to keep matching recordings.`}
            />
          )}
          <button
            onClick={onSignIn}
            title={loading ? "Finish signing in in the browser, or click to start again" : undefined}
            className="w-full px-4 py-3 bg-blue-600 text-white rounded-lg hover:bg-blue-700 disabled:opacity-50 flex items-center justify-center gap-2 transition-colors"
          >
            {loading ? (
              <>
                <Loader2 className="w-5 h-5 animate-spin" />
                Waiting for the browser… (click to start again)
              </>
            ) : (
              <>
                <CalendarCheck className="w-5 h-5" />
                {status === "expired" ? "Sign in to Planning Center again" : "Sign in with Planning Center"}
              </>
            )}
          </button>
        </>
      )}

      {error && <ErrorBanner className="mt-3" message={error} />}

      {status === "signed_in" && (
        <fieldset className="mt-4">
          <legend className="block text-sm font-medium mb-2">Service types</legend>
          <p className="text-sm text-muted-foreground mb-2">
            Recordings are matched against these. With none ticked, all of them are used.
          </p>
          {serviceTypesLoading ? (
            <div className="flex items-center gap-2 text-sm text-muted-foreground py-2">
              <Loader2 className="w-4 h-4 animate-spin" />
              Loading service types...
            </div>
          ) : (
            <div className="space-y-1">
              {serviceTypes.map((t) => (
                <label key={t.id} className="flex items-center gap-2 text-sm cursor-pointer">
                  <input
                    type="checkbox"
                    className="rounded"
                    checked={chosen.length === 0 || chosen.includes(t.id)}
                    onChange={() => edit("planning_center_service_types", toggleServiceType(chosen, serviceTypes, t.id), 0)}
                  />
                  {t.name}
                </label>
              ))}
            </div>
          )}
          {serviceTypesError && <ErrorBanner className="mt-2" message={serviceTypesError} onRetry={loadServiceTypes} />}
          <FieldError message={fieldErrors.planning_center_service_types} />
        </fieldset>
      )}
    </div>
  );
}
