// The splash in the speaker window: its pictures and interval, and whether
// the room sees it. Spec: docs/superpowers/specs/2026-12-04-splash-images-design.md
import { emit } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type { InterludePayload } from "./program-panel";
import {
  clampInterval,
  fileName,
  loadSplashSettings,
  MAX_INTERVAL_SEC,
  MIN_INTERVAL_SEC,
  SPLASH_EXTENSIONS,
  splashImageUrl,
  storeSplashSettings,
  type SplashPayload,
  type SplashSettings,
} from "./splash";

const panel = document.getElementById("splash-panel")!;
const grid = document.getElementById("splash-grid")!;
const intervalInput = document.getElementById("splash-interval") as HTMLInputElement;
const splashButton = document.getElementById("interlude-button")!;
const settingsButton = document.getElementById("splash-button")!;

let settings: SplashSettings = loadSplashSettings();
let shown = false;
let programCard: () => InterludePayload = () => null;

const ICON_REMOVE = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>`;

function hasFrames(): boolean {
  return settings.images.length > 0 || programCard() !== null;
}

/** Sends the room what it should see now; call when the program changes. */
export async function refreshSplash(): Promise<void> {
  splashButton.classList.toggle("hidden", !hasFrames());
  if (shown && !hasFrames()) shown = false;
  splashButton.setAttribute("aria-pressed", String(shown));
  splashButton.textContent = shown ? "Скрыть заставку" : "Заставка";
  const payload: SplashPayload = shown ? { ...settings, program: programCard() } : null;
  await emit("splash", payload);
}

export async function setSplashShown(next: boolean): Promise<void> {
  shown = next && hasFrames();
  await refreshSplash();
}

function setSettings(next: SplashSettings): void {
  settings = next;
  storeSplashSettings(settings);
  render();
  void refreshSplash();
}

function tile(path: string, index: number): HTMLElement {
  const item = document.createElement("figure");
  item.className = "splash-tile";
  const picture = document.createElement("div");
  picture.className = "splash-tile-picture";
  splashImageUrl(path).then(
    (url) => {
      const img = document.createElement("img");
      img.src = url;
      img.alt = "";
      picture.append(img);
    },
    () => {
      item.classList.add("is-missing");
      picture.textContent = "Файл не найден";
    },
  );
  const caption = document.createElement("figcaption");
  const name = document.createElement("span");
  name.textContent = fileName(path);
  name.title = path;
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "program-remove";
  remove.innerHTML = ICON_REMOVE;
  remove.setAttribute("aria-label", `Убрать ${fileName(path)}`);
  remove.addEventListener("click", () => setSettings({ ...settings, images: settings.images.filter((_, i) => i !== index) }));
  caption.append(name, remove);
  item.append(picture, caption);
  return item;
}

function render(): void {
  intervalInput.value = String(settings.intervalSec);
  if (settings.images.length === 0) {
    grid.innerHTML = `<div class="program-empty"><strong>Картинок пока нет</strong>Добавьте картинки организаторов: спонсоров, расписание, Wi-Fi. Между докладами зал увидит их по очереди${programCard() ? " вместе с карточкой «Далее»" : ""}.</div>`;
    return;
  }
  grid.replaceChildren(...settings.images.map(tile));
}

function setPanelOpen(opened: boolean): void {
  if (opened && document.body.classList.contains("program-open")) document.getElementById("program-done")!.click();
  panel.classList.toggle("hidden", !opened);
  document.body.classList.toggle("splash-open", opened);
  settingsButton.setAttribute("aria-pressed", String(opened));
  if (opened) render();
}

/** `card` gives the track program's "next up" card, or `null` without talks. */
export function initSplashPanel(card: () => InterludePayload): void {
  programCard = card;
  intervalInput.min = String(MIN_INTERVAL_SEC);
  intervalInput.max = String(MAX_INTERVAL_SEC);
  settingsButton.addEventListener("click", () => setPanelOpen(panel.classList.contains("hidden")));
  document.getElementById("splash-done")!.addEventListener("click", () => setPanelOpen(false));
  splashButton.addEventListener("click", () => void setSplashShown(!shown));
  intervalInput.addEventListener("change", () => setSettings({ ...settings, intervalSec: clampInterval(Number(intervalInput.value)) }));
  document.getElementById("splash-add")!.addEventListener("click", async () => {
    const picked = await open({ multiple: true, filters: [{ name: "Картинки", extensions: SPLASH_EXTENSIONS }] });
    if (!picked) return;
    const added = (Array.isArray(picked) ? picked : [picked]).filter((p) => !settings.images.includes(p));
    setSettings({ ...settings, images: [...settings.images, ...added] });
  });
  void refreshSplash();
}
