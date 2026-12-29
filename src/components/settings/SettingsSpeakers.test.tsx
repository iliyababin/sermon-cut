import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Settings } from "@/lib/types";
import { SettingsSpeakers, speakerLines } from "./SettingsSpeakers";

function show(names: string[]) {
  const edit = vi.fn();
  const flushField = vi.fn();
  const view = (list: string[]) => (
    <SettingsSpeakers settings={{ recent_preachers: list } as Settings} edit={edit} flushField={flushField} fieldErrors={{}} />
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
});
