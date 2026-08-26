import type { TimerSnapshot } from "./shared/types";

export function computeRemainingSeconds(snapshot: TimerSnapshot, deltaSec: number): number {
  if (snapshot.phase === "setup") {
    return snapshot.talk_duration_secs;
  }
  if (snapshot.phase === "talk") {
    return snapshot.talk_duration_secs - (snapshot.elapsed_secs + deltaSec);
  }
  return (snapshot.qa_budget_secs ?? 0) - (snapshot.elapsed_secs + deltaSec);
}

export function formatRemaining(totalSeconds: number): string {
  const sign = totalSeconds < 0 ? "-" : "";
  const abs = Math.floor(Math.abs(totalSeconds));
  const minutes = Math.floor(abs / 60).toString().padStart(2, "0");
  const seconds = (abs % 60).toString().padStart(2, "0");
  return `${sign}${minutes}:${seconds}`;
}
