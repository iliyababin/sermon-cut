import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Settings } from "@/lib/types";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args?: unknown) => invoke(cmd, args) }));

import { mergeSpeakers, SettingsSpeakers, speakerLines } from "./SettingsSpeakers";

function show(names: string[], planningCenterReady = false) {
  const edit = vi.fn();
  const flushField = vi.fn();
  const view = (list: string[]) => (
    <SettingsSpeakers
      settings={{ recent_preachers: list } as Settings}
      edit={edit}
      flushField={flushField}
      fieldErrors={{}}
      planningCenterReady={planningCenterReady}
    />
  );
  const { rerender } = render(view(names));
  return { edit, flushField, box: screen.getByLabelText("Speaker names") as HTMLTextAreaElement, rerender: (l: string[]) => rerender(view(l)) };
}

afterEach(cleanup);

describe("the speakers list", () => {
  it("is one name a line, blank lines left out", () => {
    expect(speakerLines("  Stan Piddubnyy \r\n\nAndy Ivantsov\n  \n")).toEqual(["Stan Piddubnyy", "Andy Ivantsov"]);
    expect(speakerLines("")).toEqual([]);
  });

  it("shows the saved names and saves a pasted list", () => {
    const { edit, flushField, box } = show(["Andy Ivantsov"]);
    expect(box.value).toBe("Andy Ivantsov");
    expect(screen.getByText("1 name")).toBeTruthy();
    fireEvent.focus(box);
    fireEvent.change(box, { target: { value: "Andy Ivantsov\nStan Piddubnyy\n\nRadu Turcan" } });
    expect(edit).toHaveBeenLastCalledWith("recent_preachers", ["Andy Ivantsov", "Stan Piddubnyy", "Radu Turcan"]);
    fireEvent.blur(box);
    expect(flushField).toHaveBeenCalledWith("recent_preachers");
  });

  it("keeps what's being typed, and takes a newer saved list when not editing", () => {
    const { box, rerender } = show(["Andy Ivantsov"]);
    fireEvent.focus(box);
    fireEvent.change(box, { target: { value: "Andy Ivantsov\n" } });
    rerender(["Andy Ivantsov"]);
    expect(box.value).toBe("Andy Ivantsov\n");
    fireEvent.blur(box);
    rerender(["Guest", "Andy Ivantsov"]);
    expect(box.value).toBe("Guest\nAndy Ivantsov");
  });

  it("adds the names from Planning Center it doesn't have yet", async () => {
    expect(mergeSpeakers(["Andy Ivantsov"], ["stan piddubnyy", "andy ivantsov", "Yan"])).toEqual({
      list: ["Andy Ivantsov", "stan piddubnyy", "Yan"],
      added: 2,
    });
    invoke.mockResolvedValue(["Stan Piddubnyy", "Andy Ivantsov"]);
    const { edit } = show(["Andy Ivantsov"], true);
    fireEvent.click(screen.getByText("Add speakers from Planning Center"));
    await waitFor(() => expect(screen.getByText("Added 1 name from Planning Center.")).toBeTruthy());
    expect(invoke).toHaveBeenCalledWith("planning_center_speakers", undefined);
    expect(edit).toHaveBeenCalledWith("recent_preachers", ["Andy Ivantsov", "Stan Piddubnyy"], 0);
  });

  it("says when there's nothing new, and can't be used before Planning Center is set up", async () => {
    invoke.mockResolvedValue(["Andy Ivantsov"]);
    const { edit } = show(["Andy Ivantsov"], true);
    fireEvent.click(screen.getByText("Add speakers from Planning Center"));
    await waitFor(() => expect(screen.getByText("No new names in Planning Center.")).toBeTruthy());
    expect(edit).not.toHaveBeenCalled();
    cleanup();
    show([], false);
    expect((screen.getByText("Add speakers from Planning Center").closest("button") as HTMLButtonElement).disabled).toBe(true);
  });
});
