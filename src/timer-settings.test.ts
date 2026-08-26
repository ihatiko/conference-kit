import { beforeEach, describe, expect, it } from "vitest";
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";

describe("parseDurationMinutes", () => {
  it("accepts a positive integer string", () => {
    expect(parseDurationMinutes("20")).toBe(20);
  });

  it("rejects an empty string", () => {
    expect(parseDurationMinutes("")).toBeNull();
  });

  it("rejects zero", () => {
    expect(parseDurationMinutes("0")).toBeNull();
  });

  it("rejects a negative number", () => {
    expect(parseDurationMinutes("-5")).toBeNull();
  });

  it("rejects a non-integer", () => {
    expect(parseDurationMinutes("5.5")).toBeNull();
  });

  it("rejects non-numeric input", () => {
    expect(parseDurationMinutes("abc")).toBeNull();
  });
});

describe("loadDefaultDurationsMin / saveDurationsMin", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("falls back to 30/15 when nothing was ever saved", () => {
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 30, qaMin: 15 });
  });

  it("returns the last saved values", () => {
    saveDurationsMin(45, 10);
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 45, qaMin: 10 });
  });

  it("falls back to defaults if stored data is corrupted", () => {
    localStorage.setItem("presenter-kit:talk-duration-min", "not-a-number");
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 30, qaMin: 15 });
  });
});
