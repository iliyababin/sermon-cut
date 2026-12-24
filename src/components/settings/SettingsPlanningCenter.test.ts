import { describe, expect, it } from "vitest";
import { toggleServiceType } from "./SettingsPlanningCenter";

const all = [
  { id: "11", name: "Youth Service" },
  { id: "12", name: "English Service" },
  { id: "13", name: "Russian Service" },
];

describe("choosing service types", () => {
  it("unticking one of all chooses the others", () => {
    expect(toggleServiceType([], all, "12")).toEqual(["11", "13"]);
  });

  it("ticking the last one goes back to all", () => {
    expect(toggleServiceType(["11", "13"], all, "12")).toEqual([]);
  });

  it("ticks and unticks one", () => {
    expect(toggleServiceType(["11"], all, "13")).toEqual(["11", "13"]);
    expect(toggleServiceType(["11", "13"], all, "11")).toEqual(["13"]);
  });

  it("keeps the last one ticked", () => {
    expect(toggleServiceType(["13"], all, "13")).toEqual(["13"]);
  });
});
