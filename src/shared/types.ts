export type SlideContent =
  | { kind: "Image"; base64_png: string }
  | { kind: "Html"; markup: string }
  | { kind: "ImageFrames"; base64_pngs: string[] }
  | { kind: "Web"; deck: number; page: number; title: string; clicks: number; driver: "Slidev" | "Keys" };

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

export type TimerPhase = "setup" | "talk" | "qa";

export interface TimerSnapshot {
  phase: TimerPhase;
  talk_duration_secs: number;
  qa_duration_secs: number;
  elapsed_secs: number;
  qa_budget_secs: number | null;
}

export interface SlideChangedPayload {
  deck_id: number;
  current: SlideLike;
  next: SlideLike | null;
  current_index: number;
  current_frame: number;
  slide_count: number;
  timer: TimerSnapshot;
  deck_has_notes: boolean;
}
