import { beforeEach, describe, expect, it } from "vitest";
import { loadGridPreset, saveGridPreset } from "./grid-settings";

describe("loadGridPreset / saveGridPreset", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("falls back to the grid preset when nothing was ever saved", () => {
    expect(loadGridPreset()).toBe("grid");
  });

  it("returns the last saved preset", () => {
    saveGridPreset("single-column");
    expect(loadGridPreset()).toBe("single-column");
  });

  it("falls back to the grid preset if stored data is not a known preset", () => {
    localStorage.setItem("presenter-kit:grid-preset", "not-a-real-preset");
    expect(loadGridPreset()).toBe("grid");
  });
});
