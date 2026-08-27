import type { GridPreset } from "./grid-layout";

const STORAGE_KEY = "presenter-kit:grid-preset";
const DEFAULT_PRESET: GridPreset = "grid";
const VALID_PRESETS: GridPreset[] = ["grid", "single-column", "compact"];

export function loadGridPreset(): GridPreset {
  const raw = localStorage.getItem(STORAGE_KEY);
  return (VALID_PRESETS as readonly string[]).includes(raw ?? "") ? (raw as GridPreset) : DEFAULT_PRESET;
}

export function saveGridPreset(preset: GridPreset): void {
  localStorage.setItem(STORAGE_KEY, preset);
}
