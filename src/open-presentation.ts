import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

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

export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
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
    await invoke("open_presentation", { path });
    const filename = path.split(/[\\/]/).pop() ?? path;
    return { filename };
  } catch (e) {
    onError(pipelineErrorToUserMessage(String(e)));
    return null;
  }
}
