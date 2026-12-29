import { describe, expect, it } from "vitest";
import { clampWhole } from "./SettingsYouTube";

describe("the automatic upload's numbers", () => {
  it("are whole numbers kept in range", () => {
    expect(clampWhole("5", 1, 30, 2)).toBe(5);
    expect(clampWhole("0", 1, 30, 2)).toBe(1);
    expect(clampWhole("90", 1, 30, 2)).toBe(30);
    expect(clampWhole("2.6", 0, 60, 2)).toBe(3);
    expect(clampWhole("", 0, 60, 2)).toBe(2);
    expect(clampWhole("abc", 0, 60, 2)).toBe(2);
  });
});
