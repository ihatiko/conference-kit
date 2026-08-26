import { describe, expect, it } from "vitest";
import { computeRemainingSeconds, formatRemaining } from "./timer";
import type { TimerSnapshot } from "./shared/types";

function snapshot(overrides: Partial<TimerSnapshot>): TimerSnapshot {
  return {
    phase: "setup",
    talk_duration_secs: 1200,
    qa_duration_secs: 300,
    elapsed_secs: 0,
    qa_budget_secs: null,
    ...overrides,
  };
}

describe("computeRemainingSeconds", () => {
  it("in setup phase always returns the full talk duration, ignoring deltaSec", () => {
    const snap = snapshot({ phase: "setup" });
    expect(computeRemainingSeconds(snap, 999)).toBe(1200);
  });

  it("in talk phase subtracts elapsed time and the local tick delta", () => {
    const snap = snapshot({ phase: "talk", elapsed_secs: 100 });
    expect(computeRemainingSeconds(snap, 5)).toBe(1200 - 100 - 5);
  });

  it("in talk phase goes negative once elapsed exceeds the talk duration", () => {
    const snap = snapshot({ phase: "talk", elapsed_secs: 1250 });
    expect(computeRemainingSeconds(snap, 0)).toBe(-50);
  });

  it("in qa phase subtracts elapsed time from the qa budget, not the qa duration", () => {
    const snap = snapshot({ phase: "qa", elapsed_secs: 10, qa_budget_secs: 250 });
    expect(computeRemainingSeconds(snap, 0)).toBe(240);
  });

  it("in qa phase treats a null qa_budget_secs as zero", () => {
    const snap = snapshot({ phase: "qa", elapsed_secs: 0, qa_budget_secs: null });
    expect(computeRemainingSeconds(snap, 0)).toBe(0);
  });
});

describe("formatRemaining", () => {
  it("formats whole minutes and seconds", () => {
    expect(formatRemaining(125)).toBe("02:05");
  });

  it("formats zero", () => {
    expect(formatRemaining(0)).toBe("00:00");
  });

  it("floors fractional seconds", () => {
    expect(formatRemaining(59.9)).toBe("00:59");
  });

  it("formats negative remaining time with a leading minus and no double sign", () => {
    expect(formatRemaining(-5)).toBe("-00:05");
    expect(formatRemaining(-65)).toBe("-01:05");
  });
});
