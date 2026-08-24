import { listen } from "@tauri-apps/api/event";
import { renderSlideInto } from "./src/shared/render-slide";
import type { SlideChangedPayload } from "./src/shared/types";

const stage = document.getElementById("stage")!;

listen<SlideChangedPayload>("slide-changed", (event) => {
  renderSlideInto(stage, event.payload.current);
});
