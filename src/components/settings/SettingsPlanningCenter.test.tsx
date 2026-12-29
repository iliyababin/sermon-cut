import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Settings } from "@/lib/types";
import { SettingsPlanningCenter } from "./SettingsPlanningCenter";

const serviceTypes = [
  { id: "11", name: "Youth Service" },
  { id: "12", name: "Thursday service" },
  { id: "13", name: "Bible School" },
];

function show(chosen: string | null, more: Partial<Parameters<typeof SettingsPlanningCenter>[0]> = {}) {
  const edit = vi.fn();
  const settings = {
    planning_center_status: "signed_in",
    planning_center_organization: "Test Church",
    planning_center_user: null,
    planning_center_service_type: chosen,
  } as Settings;
  render(
    <SettingsPlanningCenter
      settings={settings}
      edit={edit}
      fieldErrors={{}}
      loading={false}
      error={null}
      onSignIn={vi.fn()}
      onSignOut={vi.fn()}
      serviceTypes={serviceTypes}
      serviceTypesLoading={false}
      serviceTypesError={null}
      loadServiceTypes={vi.fn()}
      {...more}
    />
  );
  return { edit, select: screen.getByLabelText("Service") as HTMLSelectElement };
}

afterEach(cleanup);

describe("choosing the service", () => {
  it("offers one service to choose, with none chosen at first", () => {
    const { select } = show(null);
    expect([...select.options].map((o) => o.text)).toEqual(["Choose a service…", "Youth Service", "Thursday service", "Bible School"]);
    expect(select.value).toBe("");
    expect(screen.getByText(/Choose one to fill in the speaker/)).toBeTruthy();
  });

  it("saves the one chosen, and clears it", () => {
    const { edit, select } = show(null);
    fireEvent.change(select, { target: { value: "11" } });
    expect(edit).toHaveBeenCalledWith("planning_center_service_type", "11", 0);
    fireEvent.change(select, { target: { value: "" } });
    expect(edit).toHaveBeenLastCalledWith("planning_center_service_type", null, 0);
  });

  it("shows the saved choice", () => {
    const { select } = show("12");
    expect(select.value).toBe("12");
    expect(screen.queryByText(/Choose one to fill in the speaker/)).toBeNull();
  });

  it("keeps a choice that's gone from Planning Center visible", () => {
    const { select } = show("99");
    expect(select.value).toBe("99");
    expect(select.options[select.selectedIndex].text).toBe("A service that's no longer in Planning Center");
  });
});
