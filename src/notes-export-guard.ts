import type { SlideLike } from "./shared/types";

export function needsConfirmation(slides: SlideLike[]): boolean {
  return slides.some((s) => s.is_probably_notes_export);
}
