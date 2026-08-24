import { describe, expect, it } from "vitest";
import { needsConfirmation } from "./notes-export-guard";
import type { SlideLike } from "./shared/types";

function slide(isNotesExport: boolean): SlideLike {
  return {
    content: { kind: "Image", base64_png: "AAAA" },
    notes: null,
    is_probably_notes_export: isNotesExport,
    overlays: [],
  };
}

describe("needsConfirmation", () => {
  it("is false when no slide looks like a notes export", () => {
    expect(needsConfirmation([slide(false), slide(false)])).toBe(false);
  });

  it("is true when any slide looks like a notes export", () => {
    expect(needsConfirmation([slide(false), slide(true)])).toBe(true);
  });

  it("is false for an empty deck", () => {
    expect(needsConfirmation([])).toBe(false);
  });
});
