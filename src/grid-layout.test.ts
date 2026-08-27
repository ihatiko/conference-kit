import { describe, expect, it } from "vitest";
import { computeGridLayout } from "./grid-layout";

describe("computeGridLayout", () => {
  it("grid preset with notes: current+next stacked left, notes full-height right", () => {
    expect(computeGridLayout("grid", true)).toEqual({
      gridTemplateColumns: "1fr 1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current notes" "next notes"',
    });
  });

  it("grid preset without notes: single column of current+next", () => {
    expect(computeGridLayout("grid", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current" "next"',
    });
  });

  it("single-column preset with notes: current, next, notes stacked", () => {
    expect(computeGridLayout("single-column", true)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr 1fr",
      gridTemplateAreas: '"current" "next" "notes"',
    });
  });

  it("single-column preset without notes: current, next stacked", () => {
    expect(computeGridLayout("single-column", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current" "next"',
    });
  });

  it("compact preset with notes: next and notes side by side, no current row", () => {
    expect(computeGridLayout("compact", true)).toEqual({
      gridTemplateColumns: "1fr 1fr",
      gridTemplateRows: "1fr",
      gridTemplateAreas: '"next notes"',
    });
  });

  it("compact preset without notes: next alone", () => {
    expect(computeGridLayout("compact", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr",
      gridTemplateAreas: '"next"',
    });
  });
});
