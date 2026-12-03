import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";
import { loadGridPreset, saveGridPreset } from "./grid-settings";
import { computeGridLayout } from "./grid-layout";
import type { GridPreset } from "./grid-layout";

const settingsOverlay = document.getElementById("timer-settings-overlay")!;
const loadingOverlay = document.getElementById("loading-overlay")!;
const fileButton = document.getElementById("timer-settings-file-button")!;
const fileLabel = document.getElementById("timer-settings-file-label")!;
const talkInput = document.getElementById("timer-settings-talk") as HTMLInputElement;
const qaInput = document.getElementById("timer-settings-qa") as HTMLInputElement;
const gridSelect = document.getElementById("timer-settings-grid") as HTMLSelectElement;
const layoutPreview = document.getElementById("layout-preview")!;
const layoutPreviewCurrent = document.getElementById("layout-preview-current")!;
const settingsError = document.getElementById("timer-settings-error")!;
const cancelButton = document.getElementById("timer-settings-cancel")!;
const continueButton = document.getElementById("timer-settings-continue") as HTMLButtonElement;

export function pipelineErrorToUserMessage(rawError: string): string {
  if (rawError.includes("Keynote is not installed")) {
    return "Keynote не установлен. Экспортируйте файл в PDF или PPTX вручную и откройте его.";
  }
  if (rawError.startsWith("pptx conversion failed")) {
    return "Не удалось прочитать этот PPTX. Пересохраните или экспортируйте файл заново и попробуйте снова.";
  }
  if (rawError.startsWith("Keynote export failed")) {
    return "Keynote не смог экспортировать файл. Экспортируйте его в PPTX вручную и откройте результат.";
  }
  if (rawError.startsWith("the presentation has no slides")) {
    return "В этом файле нет ни одного слайда.";
  }
  if (rawError.startsWith("unsupported HTML")) {
    return "Не удалось прочитать слайды этого экспорта Slidev. Соберите экспорт заново и откройте снова.";
  }
  return `Не удалось открыть файл: ${rawError}`;
}

// Preview always assumes notes are present so all three blocks show — the
// actual per-slide notes state is unknown until a file is open.
function updateLayoutPreview(): void {
  const preset = gridSelect.value as GridPreset;
  const layout = computeGridLayout(preset, true);
  layoutPreview.style.gridTemplateColumns = layout.gridTemplateColumns;
  layoutPreview.style.gridTemplateRows = layout.gridTemplateRows;
  layoutPreview.style.gridTemplateAreas = layout.gridTemplateAreas;
  layoutPreviewCurrent.classList.toggle("hidden", preset === "compact");
}

function showTimerSettingsModal(): Promise<{ talkMin: number; qaMin: number; path: string } | null> {
  const { talkMin, qaMin } = loadDefaultDurationsMin();
  talkInput.value = String(talkMin);
  qaInput.value = String(qaMin);
  gridSelect.value = loadGridPreset();
  updateLayoutPreview();
  settingsError.textContent = "";
  fileLabel.textContent = "Выбрать файл…";
  fileButton.classList.remove("file-chosen");
  continueButton.disabled = true;
  settingsOverlay.classList.add("modal-open");

  let chosenPath: string | null = null;

  return new Promise((resolve) => {
    const returnFocus = document.activeElement as HTMLElement | null;
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        onCancel();
      }
    }
    function cleanup() {
      settingsOverlay.classList.remove("modal-open");
      settingsOverlay.removeEventListener("keydown", onKey);
      returnFocus?.focus();
      continueButton.removeEventListener("click", onContinue);
      cancelButton.removeEventListener("click", onCancel);
      fileButton.removeEventListener("click", onChooseFile);
      gridSelect.removeEventListener("change", updateLayoutPreview);
    }
    async function onChooseFile() {
      // A missing `title` makes tauri-plugin-dialog's open() take ~2s to appear
      // on macOS (widely reported: https://github.com/tauri-apps/tauri/issues/6675
      // — community-verified fix is exactly this, an explicit title).
      const path = await open({
        multiple: false,
        title: "Открыть презентацию",
        filters: [{ name: "Presentations", extensions: PRESENTATION_EXTENSIONS }],
      });
      if (!path || Array.isArray(path)) return;
      chosenPath = path;
      fileLabel.textContent = path.split(/[\\/]/).pop() ?? path;
      fileButton.classList.add("file-chosen");
      continueButton.disabled = false;
    }
    function onCancel() {
      cleanup();
      resolve(null);
    }
    function onContinue() {
      if (!chosenPath) return;
      const talkMin = parseDurationMinutes(talkInput.value);
      const qaMin = parseDurationMinutes(qaInput.value);
      if (talkMin === null || qaMin === null) {
        settingsError.textContent = "Введите положительное целое число минут.";
        return;
      }
      const gridPreset = gridSelect.value as GridPreset;
      saveDurationsMin(talkMin, qaMin);
      saveGridPreset(gridPreset);
      cleanup();
      resolve({ talkMin, qaMin, path: chosenPath });
    }
    settingsOverlay.addEventListener("keydown", onKey);
    fileButton.focus();
    continueButton.addEventListener("click", onContinue);
    cancelButton.addEventListener("click", onCancel);
    fileButton.addEventListener("click", onChooseFile);
    gridSelect.addEventListener("change", updateLayoutPreview);
  });
}

export const PRESENTATION_EXTENSIONS = ["pdf", "pptx", "pptm", "key", "html", "htm"];

/** Opens a file straight away with the given durations (the track program's path). */
export async function openPresentationFile(
  path: string,
  talkMin: number,
  qaMin: number,
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
  loadingOverlay.classList.add("modal-open");
  try {
    await invoke("open_presentation", { path, talkDurationSecs: talkMin * 60, qaDurationSecs: qaMin * 60 });
    return { filename: path.split(/[\\/]/).pop() ?? path };
  } catch (e) {
    onError(pipelineErrorToUserMessage(String(e)));
    return null;
  } finally {
    loadingOverlay.classList.remove("modal-open");
  }
}

export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
  const result = await showTimerSettingsModal();
  if (!result) return null;
  return openPresentationFile(result.path, result.talkMin, result.qaMin, onError);
}
