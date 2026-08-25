import { describe, expect, it } from "vitest";
import { pipelineErrorToUserMessage } from "./open-presentation";

describe("pipelineErrorToUserMessage", () => {
  it("gives a specific message for a missing Keynote install", () => {
    expect(pipelineErrorToUserMessage("Keynote is not installed at /Applications/Keynote.app")).toBe(
      "Keynote не установлен. Экспортируйте файл в PDF или PPTX вручную и откройте его."
    );
  });

  it("gives a specific message for a pptx conversion failure", () => {
    expect(pipelineErrorToUserMessage("pptx conversion failed: unexpected end of XML")).toBe(
      "Не удалось прочитать этот PPTX. Пересохраните или экспортируйте файл заново и попробуйте снова."
    );
  });

  it("falls back to a generic message for unrecognized errors", () => {
    expect(pipelineErrorToUserMessage("something exploded")).toBe(
      "Не удалось открыть файл: something exploded"
    );
  });
});
