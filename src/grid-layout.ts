export type GridPreset = "grid" | "single-column" | "compact";

export interface GridLayoutStyle {
  gridTemplateColumns: string;
  gridTemplateRows: string;
  gridTemplateAreas: string;
}

export function computeGridLayout(preset: GridPreset, hasNotes: boolean): GridLayoutStyle {
  if (preset === "compact") {
    return hasNotes
      ? { gridTemplateColumns: "1fr 1fr", gridTemplateRows: "1fr", gridTemplateAreas: '"next notes"' }
      : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr", gridTemplateAreas: '"next"' };
  }

  if (preset === "single-column") {
    return hasNotes
      ? { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr 1fr", gridTemplateAreas: '"current" "next" "notes"' }
      : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current" "next"' };
  }

  // preset === "grid"
  return hasNotes
    ? { gridTemplateColumns: "1fr 1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current notes" "next notes"' }
    : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current" "next"' };
}
