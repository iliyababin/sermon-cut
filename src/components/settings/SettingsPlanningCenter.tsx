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
  const chosen = settings.planning_center_service_type;
  // A saved choice that isn't in the list (any more) still shows as chosen.
  const missing = chosen !== null && !serviceTypesLoading && !serviceTypes.some((t) => t.id === chosen);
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
        <div className="mt-4">
          <label htmlFor="settings-service-type" className="block text-sm font-medium mb-2">
            Service
          </label>
          <p className="text-sm text-muted-foreground mb-2">
            The service you record. Each recording is matched to this service's plan for its date and time.
          </p>
          {serviceTypesLoading ? (
            <div className="flex items-center gap-2 text-sm text-muted-foreground py-2">
              <Loader2 className="w-4 h-4 animate-spin" />
              Loading services...
            </div>
          ) : (
            <select
              id="settings-service-type"
              value={chosen ?? ""}
              onChange={(e) => edit("planning_center_service_type", e.target.value || null, 0)}
              className="w-full px-4 py-2 border border-input rounded-lg focus:outline-hidden focus:ring-2 focus:ring-ring bg-background"
            >
              <option value="">Choose a service…</option>
              {missing && <option value={chosen}>A service that's no longer in Planning Center</option>}
              {serviceTypes.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          )}
          {chosen === null && !serviceTypesLoading && (
            <p className="text-sm text-amber-700 mt-2">
              Choose one to fill in the speaker and title from Planning Center.
            </p>
          )}
          {serviceTypesError && <ErrorBanner className="mt-2" message={serviceTypesError} onRetry={loadServiceTypes} />}
          <FieldError message={fieldErrors.planning_center_service_type} />
        </div>
      )}
    </div>
  );
}
