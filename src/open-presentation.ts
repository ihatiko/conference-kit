import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";
import { loadGridPreset, saveGridPreset } from "./grid-settings";
import type { GridPreset } from "./grid-layout";

const settingsOverlay = document.getElementById("timer-settings-overlay")!;
const talkInput = document.getElementById("timer-settings-talk") as HTMLInputElement;
const qaInput = document.getElementById("timer-settings-qa") as HTMLInputElement;
const gridSelect = document.getElementById("timer-settings-grid") as HTMLSelectElement;
const settingsError = document.getElementById("timer-settings-error")!;
const cancelButton = document.getElementById("timer-settings-cancel")!;
const continueButton = document.getElementById("timer-settings-continue")!;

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
  return `Не удалось открыть файл: ${rawError}`;
}

function showTimerSettingsModal(): Promise<{ talkMin: number; qaMin: number; gridPreset: GridPreset } | null> {
  const { talkMin, qaMin } = loadDefaultDurationsMin();
  talkInput.value = String(talkMin);
  qaInput.value = String(qaMin);
  gridSelect.value = loadGridPreset();
  settingsError.textContent = "";
  settingsOverlay.classList.add("modal-open");

  return new Promise((resolve) => {
    function cleanup() {
      settingsOverlay.classList.remove("modal-open");
      continueButton.removeEventListener("click", onContinue);
      cancelButton.removeEventListener("click", onCancel);
    }
    function onCancel() {
      cleanup();
      resolve(null);
    }
    function onContinue() {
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
      resolve({ talkMin, qaMin, gridPreset });
    }
    continueButton.addEventListener("click", onContinue);
    cancelButton.addEventListener("click", onCancel);
  });
}

export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string; gridPreset: GridPreset } | null> {
  const durations = await showTimerSettingsModal();
  if (!durations) return null;

  // A missing `title` makes tauri-plugin-dialog's open() take ~2s to appear
  // on macOS (widely reported: https://github.com/tauri-apps/tauri/issues/6675
  // — community-verified fix is exactly this, an explicit title).
  const path = await open({
    multiple: false,
    title: "Открыть презентацию",
    filters: [{ name: "Presentations", extensions: ["pdf", "pptx", "pptm", "key"] }],
  });
  if (!path || Array.isArray(path)) return null;

  try {
    await invoke("open_presentation", {
      path,
      talkDurationSecs: durations.talkMin * 60,
      qaDurationSecs: durations.qaMin * 60,
    });
    const filename = path.split(/[\\/]/).pop() ?? path;
    return { filename, gridPreset: durations.gridPreset };
  } catch (e) {
    onError(pipelineErrorToUserMessage(String(e)));
    return null;
  }
}
