export type SlideContent =
  | { kind: "Image"; base64_png: string }
  | { kind: "Html"; markup: string };

export type OverlayContent =
  | { kind: "Video"; mime: string; base64_data: string }
  | { kind: "Chart"; base64_png: string };

export interface Overlay {
  x_px: number;
  y_px: number;
  width_px: number;
  height_px: number;
  content: OverlayContent;
}

export interface SlideLike {
  content: SlideContent;
  notes: string | null;
  is_probably_notes_export: boolean;
  overlays: Overlay[];
}

export interface SlideChangedPayload {
  current: SlideLike;
  next: SlideLike | null;
  current_index: number;
  slide_count: number;
  elapsed_seconds: number;
}
