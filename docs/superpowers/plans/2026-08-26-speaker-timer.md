# Speaker Timer with QA Overtime Deduction Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix the speaker timer (it currently only updates on slide navigation, not in real time) and add talk/QA duration settings with overtime-aware QA budget deduction.

**Architecture:** Backend (`PresentationState` in `src-tauri/src/presentation.rs`) owns three timer phases (`Setup` → `Talk` → `Qa`) driven by two idempotent commands (`start_timer`, `start_qa`); it emits a `TimerSnapshot` on every phase change and on every slide change. The frontend ticks locally every second from the last received snapshot (no per-second IPC), and calls `start_qa` itself, exactly once, when the talk countdown reaches zero.

**Tech Stack:** Rust (Tauri v2 commands, `std::time::Instant`), TypeScript (Vite, Vitest, jsdom), vanilla DOM (no framework, matches existing `speaker.ts`/`audience.ts` style).

## Global Constraints

- Tauri command arguments cross the JS↔Rust boundary as **camelCase** by default (`ArgumentCase::Camel`, confirmed by reading `tauri-macros` source) — every `invoke()` call in this plan uses camelCase keys (`talkDurationSecs`, not `talk_duration_secs`) even though the Rust-side parameter names are snake_case.
- `TimerPhase` serializes as lowercase strings (`#[serde(rename_all = "lowercase")]`): `"setup" | "talk" | "qa"`.
- No new dependencies — everything here is stdlib (`std::time::Instant`) plus what's already in `Cargo.toml`/`package.json`.
- Follow existing repo conventions: pure logic in small standalone modules with a co-located `*.test.ts` (see `src/notes-export-guard.ts`), DOM wiring directly by `getElementById` in `speaker.ts`/`open-presentation.ts` (no framework).

---

### Task 1: `PresentationState` timer phases (Rust)

**Files:**
- Modify: `src-tauri/src/presentation.rs`

**Interfaces:**
- Produces: `pub enum TimerPhase { Setup, Talk, Qa }` (derives `Debug, Clone, Copy, PartialEq, Eq, Serialize`, `#[serde(rename_all = "lowercase")]`); `pub struct TimerSnapshot { pub phase: TimerPhase, pub talk_duration_secs: u64, pub qa_duration_secs: u64, pub elapsed_secs: u64, pub qa_budget_secs: Option<u64> }` (derives `Debug, Clone, Serialize`); `PresentationState::new(deck: Deck, talk_duration_secs: u64, qa_duration_secs: u64) -> Self`; `PresentationState::start_timer(&mut self)`; `PresentationState::start_qa(&mut self)`; `PresentationState::timer_phase(&self) -> TimerPhase`; `PresentationState::timer_snapshot(&self) -> TimerSnapshot`.
- Removes: `PresentationState::elapsed_seconds(&self) -> u64` (superseded by `timer_snapshot()`) and the old single-arg `PresentationState::new(deck: Deck)`.

- [ ] **Step 1: Write the failing tests**

Replace the whole `#[cfg(test)] mod tests` block at the bottom of `src-tauri/src/presentation.rs` with the version below — it updates the five existing tests' `PresentationState::new` calls to the new 3-arg signature and adds the new timer tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::SlideContent;

    fn deck_of(n: usize) -> Deck {
        Deck {
            slides: (0..n)
                .map(|i| Slide {
                    content: SlideContent::Html { markup: format!("<p>{i}</p>") },
                    notes: None,
                    is_probably_notes_export: false,
                    overlays: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn starts_on_the_first_slide() {
        let state = PresentationState::new(deck_of(3), 1200, 300);
        assert_eq!(state.current_index(), 0);
        assert_eq!(state.slide_count(), 3);
    }

    #[test]
    fn next_advances_and_returns_true_until_the_last_slide() {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(state.next());
        assert_eq!(state.current_index(), 1);
        assert!(state.next());
        assert_eq!(state.current_index(), 2);
        assert!(!state.next(), "next() past the last slide should return false");
        assert_eq!(state.current_index(), 2, "index must not move past the last slide");
    }

    #[test]
    fn prev_retreats_and_returns_false_at_the_first_slide() {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(!state.prev(), "prev() at the first slide should return false");
        assert_eq!(state.current_index(), 0);
        state.next();
        assert!(state.prev());
        assert_eq!(state.current_index(), 0);
    }

    #[test]
    fn go_to_clamps_to_valid_range() {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(state.go_to(2));
        assert_eq!(state.current_index(), 2);
        assert!(!state.go_to(5), "out-of-range index should be rejected");
        assert_eq!(state.current_index(), 2, "index must not change on rejected go_to");
    }

    #[test]
    fn next_slide_is_none_on_the_last_slide() {
        let mut state = PresentationState::new(deck_of(2), 1200, 300);
        assert!(state.next_slide().is_some());
        state.next();
        assert!(state.next_slide().is_none());
    }

    #[test]
    fn timer_starts_in_setup_phase_with_no_elapsed_time_and_no_qa_budget() {
        let state = PresentationState::new(deck_of(1), 1200, 300);
        let snap = state.timer_snapshot();
        assert_eq!(snap.phase, TimerPhase::Setup);
        assert_eq!(snap.talk_duration_secs, 1200);
        assert_eq!(snap.qa_duration_secs, 300);
        assert_eq!(snap.elapsed_secs, 0);
        assert_eq!(snap.qa_budget_secs, None);
    }

    #[test]
    fn start_timer_moves_to_talk_phase() {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        state.start_timer();
        assert_eq!(state.timer_phase(), TimerPhase::Talk);
    }

    #[test]
    fn start_timer_is_idempotent_and_does_not_reset_the_clock() {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        state.start_timer();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        state.start_timer(); // second call must be a no-op
        assert_eq!(
            state.timer_snapshot().elapsed_secs,
            1,
            "a second start_timer() call must not push started_at forward"
        );
    }

    #[test]
    fn start_qa_before_start_timer_does_not_panic_and_charges_zero_overtime() {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        state.start_qa();
        let snap = state.timer_snapshot();
        assert_eq!(snap.phase, TimerPhase::Qa);
        assert_eq!(snap.qa_budget_secs, Some(300), "no talk time elapsed means no overtime to deduct");
    }

    #[test]
    fn start_qa_deducts_overtime_from_the_qa_budget() {
        // talk_duration_secs = 0 means any elapsed time at all is overtime.
        let mut state = PresentationState::new(deck_of(1), 0, 300);
        state.start_timer();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        state.start_qa();
        assert_eq!(
            state.timer_snapshot().qa_budget_secs,
            Some(299),
            "1s of overtime against a 0s talk budget should shave 1s off the 300s QA budget"
        );
    }

    #[test]
    fn start_qa_saturates_the_budget_at_zero_when_overtime_exceeds_qa_duration() {
        let mut state = PresentationState::new(deck_of(1), 0, 0);
        state.start_timer();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        state.start_qa();
        assert_eq!(state.timer_snapshot().qa_budget_secs, Some(0));
    }

    #[test]
    fn start_qa_is_idempotent_and_does_not_recompute_the_budget() {
        let mut state = PresentationState::new(deck_of(1), 0, 300);
        state.start_timer();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        state.start_qa();
        let first_budget = state.timer_snapshot().qa_budget_secs;
        std::thread::sleep(std::time::Duration::from_millis(1100));
        state.start_qa(); // second call must be a no-op
        assert_eq!(
            state.timer_snapshot().qa_budget_secs,
            first_budget,
            "a second start_qa() call must not recompute the budget from more elapsed time"
        );
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail to compile**

Run: `cd src-tauri && cargo test presentation:: 2>&1 | tail -40`
Expected: compile errors — `new` takes 1 argument but 3 supplied, no method `start_timer`/`start_qa`/`timer_snapshot`/`timer_phase` found, `TimerPhase` not found.

- [ ] **Step 3: Implement the timer phases**

Replace the struct definition and `impl` block above the `#[cfg(test)]` module in `src-tauri/src/presentation.rs` with:

```rust
use crate::deck::{Deck, Slide};
use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TimerPhase {
    Setup,
    Talk,
    Qa,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimerSnapshot {
    pub phase: TimerPhase,
    pub talk_duration_secs: u64,
    pub qa_duration_secs: u64,
    pub elapsed_secs: u64,
    pub qa_budget_secs: Option<u64>,
}

pub struct PresentationState {
    deck: Deck,
    current: usize,
    talk_duration_secs: u64,
    qa_duration_secs: u64,
    timer_started_at: Option<Instant>,
    qa_started_at: Option<Instant>,
    qa_budget_secs: Option<u64>,
}

impl PresentationState {
    pub fn new(deck: Deck, talk_duration_secs: u64, qa_duration_secs: u64) -> Self {
        Self {
            deck,
            current: 0,
            talk_duration_secs,
            qa_duration_secs,
            timer_started_at: None,
            qa_started_at: None,
            qa_budget_secs: None,
        }
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn slide_count(&self) -> usize {
        self.deck.slides.len()
    }

    pub fn next(&mut self) -> bool {
        if self.current + 1 < self.deck.slides.len() {
            self.current += 1;
            true
        } else {
            false
        }
    }

    pub fn prev(&mut self) -> bool {
        if self.current > 0 {
            self.current -= 1;
            true
        } else {
            false
        }
    }

    pub fn go_to(&mut self, index: usize) -> bool {
        if index < self.deck.slides.len() {
            self.current = index;
            true
        } else {
            false
        }
    }

    pub fn current_slide(&self) -> &Slide {
        &self.deck.slides[self.current]
    }

    pub fn next_slide(&self) -> Option<&Slide> {
        self.deck.slides.get(self.current + 1)
    }

    /// No-op after the first call — the "Старт" button firing twice (or a
    /// stray double click) must not push the talk clock forward.
    pub fn start_timer(&mut self) {
        if self.timer_started_at.is_none() {
            self.timer_started_at = Some(Instant::now());
        }
    }

    /// No-op after the first call — both the manual "Начать QA" button and
    /// the frontend's automatic call when the talk countdown hits zero can
    /// race or double-fire; only the first call may set the QA budget.
    pub fn start_qa(&mut self) {
        if self.qa_started_at.is_some() {
            return;
        }
        let talk_elapsed = self.timer_started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let overtime = talk_elapsed.saturating_sub(self.talk_duration_secs);
        self.qa_budget_secs = Some(self.qa_duration_secs.saturating_sub(overtime));
        self.qa_started_at = Some(Instant::now());
    }

    pub fn timer_phase(&self) -> TimerPhase {
        if self.qa_started_at.is_some() {
            TimerPhase::Qa
        } else if self.timer_started_at.is_some() {
            TimerPhase::Talk
        } else {
            TimerPhase::Setup
        }
    }

    pub fn timer_snapshot(&self) -> TimerSnapshot {
        let phase = self.timer_phase();
        let elapsed_secs = match phase {
            TimerPhase::Setup => 0,
            TimerPhase::Talk => self
                .timer_started_at
                .expect("Talk phase implies timer_started_at is set")
                .elapsed()
                .as_secs(),
            TimerPhase::Qa => self
                .qa_started_at
                .expect("Qa phase implies qa_started_at is set")
                .elapsed()
                .as_secs(),
        };
        TimerSnapshot {
            phase,
            talk_duration_secs: self.talk_duration_secs,
            qa_duration_secs: self.qa_duration_secs,
            elapsed_secs,
            qa_budget_secs: self.qa_budget_secs,
        }
    }

    pub fn deck_slides(&self) -> &[Slide] {
        &self.deck.slides
    }
}
```

This replaces everything from the top-of-file `use crate::deck::{Deck, Slide};` line down to the end of the old `impl PresentationState` block (the block above keeps that same import as its first line and adds `serde::Serialize`/`std::time::Instant` alongside it). The old `elapsed_seconds()` method is gone from the new block — it's superseded by `timer_snapshot()`.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cd src-tauri && cargo test presentation:: 2>&1 | tail -40`
Expected: all tests in `presentation::tests` pass (14 total: 5 existing + 9 new).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/presentation.rs
git commit -m "feat: add timer phases (Setup/Talk/Qa) to PresentationState"
```

---

### Task 2: Wire timer commands into `commands.rs` and `lib.rs` (Rust)

**Files:**
- Modify: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Consumes: `crate::presentation::{PresentationState, TimerSnapshot}` from Task 1 (`PresentationState::new(deck, talk_duration_secs, qa_duration_secs)`, `start_timer()`, `start_qa()`, `timer_snapshot()`).
- Produces: Tauri commands `start_timer(app, state) -> Result<TimerSnapshot, String>`, `start_qa(app, state) -> Result<TimerSnapshot, String>`, both registered in `tauri::generate_handler!`; `open_presentation` gains `talk_duration_secs: u64, qa_duration_secs: u64` parameters; `SlideChangedPayload.elapsed_seconds: u64` is replaced by `SlideChangedPayload.timer: TimerSnapshot`; both new commands emit a `"timer-changed"` event carrying the fresh `TimerSnapshot`.

- [ ] **Step 1: Update `SlideChangedPayload`, `payload()`, and `open_presentation`**

In `src-tauri/src/commands.rs`, change the import line:

```rust
use crate::presentation::{PresentationState, TimerSnapshot};
```

Change the `SlideChangedPayload` struct:

```rust
#[derive(Serialize, Clone)]
pub struct SlideChangedPayload {
    pub current: Slide,
    pub next: Option<Slide>,
    pub current_index: usize,
    pub slide_count: usize,
    pub timer: TimerSnapshot,
}
```

Change the `payload()` helper:

```rust
fn payload(state: &PresentationState) -> SlideChangedPayload {
    SlideChangedPayload {
        current: state.current_slide().clone(),
        next: state.next_slide().cloned(),
        current_index: state.current_index(),
        slide_count: state.slide_count(),
        timer: state.timer_snapshot(),
    }
}
```

Change `open_presentation`:

```rust
#[tauri::command]
pub async fn open_presentation(
    path: String,
    talk_duration_secs: u64,
    qa_duration_secs: u64,
    app: AppHandle,
    state: State<'_, SharedPresentation>,
) -> Result<SlideChangedPayload, String> {
    let deck = tauri::async_runtime::spawn_blocking(move || pipeline::convert(std::path::Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let new_state = PresentationState::new(deck, talk_duration_secs, qa_duration_secs);
    let p = payload(&new_state);
    *state.lock().unwrap() = Some(new_state);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}
```

- [ ] **Step 2: Add the `start_timer`/`start_qa` commands**

Add directly after `open_presentation` in `src-tauri/src/commands.rs`:

```rust
#[tauri::command]
pub fn start_timer(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.start_timer();
    let snapshot = s.timer_snapshot();
    app.emit("timer-changed", &snapshot).map_err(|e| e.to_string())?;
    Ok(snapshot)
}

#[tauri::command]
pub fn start_qa(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.start_qa();
    let snapshot = s.timer_snapshot();
    app.emit("timer-changed", &snapshot).map_err(|e| e.to_string())?;
    Ok(snapshot)
}
```

- [ ] **Step 3: Register the new commands in `lib.rs`**

In `src-tauri/src/lib.rs`, change the `invoke_handler!` list:

```rust
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::open_presentation,
            commands::next_slide,
            commands::prev_slide,
            commands::go_to_slide,
            commands::get_deck_summary,
            commands::start_timer,
            commands::start_qa,
        ])
```

- [ ] **Step 4: Verify it compiles and existing tests still pass**

Run: `cd src-tauri && cargo test 2>&1 | tail -60`
Expected: all tests pass (the `commands::tests` module doesn't construct `PresentationState` directly, so it's unaffected by the constructor signature change — confirmed by reading `commands.rs`'s existing tests before writing this plan). `start_timer`/`start_qa` are thin command wrappers with no dedicated unit test here, matching the existing untested pattern for `next_slide`/`prev_slide`/`go_to_slide` in this same file — their logic is covered by Task 1's `PresentationState` tests, and the full round-trip is covered by Task 10's e2e run.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat: add start_timer/start_qa commands, thread talk/QA durations through open_presentation"
```

---

### Task 3: `TimerSnapshot`/`TimerPhase` TypeScript types

**Files:**
- Modify: `src/shared/types.ts`

**Interfaces:**
- Produces: `export type TimerPhase = "setup" | "talk" | "qa";`, `export interface TimerSnapshot { phase: TimerPhase; talk_duration_secs: number; qa_duration_secs: number; elapsed_secs: number; qa_budget_secs: number | null; }`; `SlideChangedPayload.timer: TimerSnapshot` replaces `SlideChangedPayload.elapsed_seconds: number`.

- [ ] **Step 1: Update the types**

Replace the `SlideChangedPayload` interface at the bottom of `src/shared/types.ts` and add the new types above it:

```typescript
export type TimerPhase = "setup" | "talk" | "qa";

export interface TimerSnapshot {
  phase: TimerPhase;
  talk_duration_secs: number;
  qa_duration_secs: number;
  elapsed_secs: number;
  qa_budget_secs: number | null;
}

export interface SlideChangedPayload {
  current: SlideLike;
  next: SlideLike | null;
  current_index: number;
  slide_count: number;
  timer: TimerSnapshot;
}
```

- [ ] **Step 2: Verify the project still typechecks**

Run: `npx tsc --noEmit 2>&1 | head -60`
Expected: errors in `speaker.ts` (still destructures `elapsed_seconds` from the payload) — that's expected, Task 8 fixes it. Confirm the *only* errors mention `elapsed_seconds`/`formatElapsed` in `speaker.ts`, nothing else.

- [ ] **Step 3: Commit**

```bash
git add src/shared/types.ts
git commit -m "feat: add TimerSnapshot/TimerPhase types, replace elapsed_seconds in SlideChangedPayload"
```

---

### Task 4: Pure timer-math module `src/timer.ts`

**Files:**
- Create: `src/timer.ts`
- Test: `src/timer.test.ts`

**Interfaces:**
- Consumes: `TimerSnapshot`/`TimerPhase` from Task 3 (`src/shared/types.ts`).
- Produces: `export function computeRemainingSeconds(snapshot: TimerSnapshot, deltaSec: number): number;` `export function formatRemaining(totalSeconds: number): string;`

- [ ] **Step 1: Write the failing tests**

Create `src/timer.test.ts`:

```typescript
import { describe, expect, it } from "vitest";
import { computeRemainingSeconds, formatRemaining } from "./timer";
import type { TimerSnapshot } from "./shared/types";

function snapshot(overrides: Partial<TimerSnapshot>): TimerSnapshot {
  return {
    phase: "setup",
    talk_duration_secs: 1200,
    qa_duration_secs: 300,
    elapsed_secs: 0,
    qa_budget_secs: null,
    ...overrides,
  };
}

describe("computeRemainingSeconds", () => {
  it("in setup phase always returns the full talk duration, ignoring deltaSec", () => {
    const snap = snapshot({ phase: "setup" });
    expect(computeRemainingSeconds(snap, 999)).toBe(1200);
  });

  it("in talk phase subtracts elapsed time and the local tick delta", () => {
    const snap = snapshot({ phase: "talk", elapsed_secs: 100 });
    expect(computeRemainingSeconds(snap, 5)).toBe(1200 - 100 - 5);
  });

  it("in talk phase goes negative once elapsed exceeds the talk duration", () => {
    const snap = snapshot({ phase: "talk", elapsed_secs: 1250 });
    expect(computeRemainingSeconds(snap, 0)).toBe(-50);
  });

  it("in qa phase subtracts elapsed time from the qa budget, not the qa duration", () => {
    const snap = snapshot({ phase: "qa", elapsed_secs: 10, qa_budget_secs: 250 });
    expect(computeRemainingSeconds(snap, 0)).toBe(240);
  });

  it("in qa phase treats a null qa_budget_secs as zero", () => {
    const snap = snapshot({ phase: "qa", elapsed_secs: 0, qa_budget_secs: null });
    expect(computeRemainingSeconds(snap, 0)).toBe(0);
  });
});

describe("formatRemaining", () => {
  it("formats whole minutes and seconds", () => {
    expect(formatRemaining(125)).toBe("02:05");
  });

  it("formats zero", () => {
    expect(formatRemaining(0)).toBe("00:00");
  });

  it("floors fractional seconds", () => {
    expect(formatRemaining(59.9)).toBe("00:59");
  });

  it("formats negative remaining time with a leading minus and no double sign", () => {
    expect(formatRemaining(-5)).toBe("-00:05");
    expect(formatRemaining(-65)).toBe("-01:05");
  });
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx vitest run src/timer.test.ts 2>&1 | tail -30`
Expected: FAIL — `Failed to resolve import "./timer"`.

- [ ] **Step 3: Implement `src/timer.ts`**

```typescript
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
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `npx vitest run src/timer.test.ts 2>&1 | tail -30`
Expected: PASS, 9 tests.

- [ ] **Step 5: Commit**

```bash
git add src/timer.ts src/timer.test.ts
git commit -m "feat: add pure timer-math module (computeRemainingSeconds, formatRemaining)"
```

---

### Task 5: Duration settings persistence `src/timer-settings.ts`

**Files:**
- Create: `src/timer-settings.ts`
- Test: `src/timer-settings.test.ts`

**Interfaces:**
- Produces: `export function parseDurationMinutes(raw: string): number | null;` `export function loadDefaultDurationsMin(): { talkMin: number; qaMin: number };` `export function saveDurationsMin(talkMin: number, qaMin: number): void;`

- [ ] **Step 1: Write the failing tests**

Create `src/timer-settings.test.ts`:

```typescript
import { beforeEach, describe, expect, it } from "vitest";
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";

describe("parseDurationMinutes", () => {
  it("accepts a positive integer string", () => {
    expect(parseDurationMinutes("20")).toBe(20);
  });

  it("rejects an empty string", () => {
    expect(parseDurationMinutes("")).toBeNull();
  });

  it("rejects zero", () => {
    expect(parseDurationMinutes("0")).toBeNull();
  });

  it("rejects a negative number", () => {
    expect(parseDurationMinutes("-5")).toBeNull();
  });

  it("rejects a non-integer", () => {
    expect(parseDurationMinutes("5.5")).toBeNull();
  });

  it("rejects non-numeric input", () => {
    expect(parseDurationMinutes("abc")).toBeNull();
  });
});

describe("loadDefaultDurationsMin / saveDurationsMin", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("falls back to 20/5 when nothing was ever saved", () => {
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 20, qaMin: 5 });
  });

  it("returns the last saved values", () => {
    saveDurationsMin(30, 10);
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 30, qaMin: 10 });
  });

  it("falls back to defaults if stored data is corrupted", () => {
    localStorage.setItem("presenter-kit:talk-duration-min", "not-a-number");
    expect(loadDefaultDurationsMin()).toEqual({ talkMin: 20, qaMin: 5 });
  });
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx vitest run src/timer-settings.test.ts 2>&1 | tail -30`
Expected: FAIL — `Failed to resolve import "./timer-settings"`.

- [ ] **Step 3: Implement `src/timer-settings.ts`**

```typescript
const STORAGE_KEY_TALK = "presenter-kit:talk-duration-min";
const STORAGE_KEY_QA = "presenter-kit:qa-duration-min";
const DEFAULT_TALK_MIN = 20;
const DEFAULT_QA_MIN = 5;

export function parseDurationMinutes(raw: string): number | null {
  if (raw.trim() === "") return null;
  const n = Number(raw);
  if (!Number.isInteger(n) || n <= 0) return null;
  return n;
}

export function loadDefaultDurationsMin(): { talkMin: number; qaMin: number } {
  const talkMin = parseDurationMinutes(localStorage.getItem(STORAGE_KEY_TALK) ?? "") ?? DEFAULT_TALK_MIN;
  const qaMin = parseDurationMinutes(localStorage.getItem(STORAGE_KEY_QA) ?? "") ?? DEFAULT_QA_MIN;
  return { talkMin, qaMin };
}

export function saveDurationsMin(talkMin: number, qaMin: number): void {
  localStorage.setItem(STORAGE_KEY_TALK, String(talkMin));
  localStorage.setItem(STORAGE_KEY_QA, String(qaMin));
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `npx vitest run src/timer-settings.test.ts 2>&1 | tail -30`
Expected: PASS, 9 tests.

- [ ] **Step 5: Commit**

```bash
git add src/timer-settings.ts src/timer-settings.test.ts
git commit -m "feat: add talk/QA duration settings persistence (localStorage)"
```

---

### Task 6: Settings modal + Start/QA buttons markup (`speaker.html`)

**Files:**
- Modify: `speaker.html`

**Interfaces:**
- Produces DOM elements consumed by Task 7 (`#timer-settings-overlay`, `#timer-settings-talk`, `#timer-settings-qa`, `#timer-settings-error`, `#timer-settings-cancel`, `#timer-settings-continue`) and Task 8 (`#timer-start-button`, `#timer-qa-button`, plus CSS classes `.hidden` and `#timer.timer-overtime`).

- [ ] **Step 1: Add CSS**

In `speaker.html`, inside the `<style>` block, right after the existing `#timer { ... }` rule, add:

```css
      #timer.timer-overtime { color: #ff6b6b; }
      .hidden { display: none !important; }

      .timer-action-button {
        background: transparent; border: 1px solid #333a46; color: #c7ccd4;
        font-size: 12px; font-weight: 600; padding: 6px 12px; border-radius: 8px;
        cursor: pointer; font-family: inherit;
      }
      .timer-action-button:hover { border-color: #465067; color: #eef1f5; }

      .modal-overlay {
        display: none; position: fixed; inset: 0; background: rgba(6,8,12,0.6);
        align-items: center; justify-content: center; z-index: 50;
      }
      .modal-overlay.modal-open { display: flex; }
      .modal {
        background: #161a21; border: 1px solid #262c36; border-radius: 14px;
        padding: 24px; width: 280px; display: flex; flex-direction: column; gap: 14px;
      }
      .modal-title { font-size: 15px; font-weight: 650; }
      .modal-field { display: flex; flex-direction: column; gap: 6px; font-size: 12.5px; color: #c7ccd4; }
      .modal-field input {
        background: #101318; border: 1px solid #333a46; border-radius: 8px;
        color: #eef1f5; padding: 8px 10px; font-size: 14px; font-family: inherit;
      }
      .modal-error { font-size: 12px; color: #ff9e9e; min-height: 14px; }
      .modal-actions { display: flex; justify-content: flex-end; gap: 10px; }
      .modal-button-secondary {
        background: transparent; border: 1px solid #333a46; color: #c7ccd4;
        font-size: 13px; font-weight: 550; padding: 8px 14px; border-radius: 9px;
        cursor: pointer; font-family: inherit;
      }
      .modal-button-primary {
        background: #35c7c2; border: 1px solid #35c7c2; color: #0b1013;
        font-size: 13px; font-weight: 650; padding: 8px 14px; border-radius: 9px;
        cursor: pointer; font-family: inherit;
      }
```

- [ ] **Step 2: Add the Start/QA buttons to the header**

Replace the `.timer-group` block in the `<body>`:

```html
      <div class="timer-group">
        <span class="timer-dot"></span>
        <span id="timer">00:00</span>
        <button id="timer-start-button" type="button" class="timer-action-button hidden">Старт</button>
        <button id="timer-qa-button" type="button" class="timer-action-button hidden">Начать QA</button>
      </div>
```

- [ ] **Step 3: Add the settings modal markup**

Add right before `<script type="module" src="/speaker.ts"></script>`:

```html
    <div id="timer-settings-overlay" class="modal-overlay">
      <div class="modal">
        <div class="modal-title">Настройки таймера</div>
        <label class="modal-field">
          <span>Длительность доклада, мин</span>
          <input id="timer-settings-talk" type="number" min="1" step="1" />
        </label>
        <label class="modal-field">
          <span>Длительность QA, мин</span>
          <input id="timer-settings-qa" type="number" min="1" step="1" />
        </label>
        <div id="timer-settings-error" class="modal-error"></div>
        <div class="modal-actions">
          <button id="timer-settings-cancel" type="button" class="modal-button-secondary">Отмена</button>
          <button id="timer-settings-continue" type="button" class="modal-button-primary">Продолжить</button>
        </div>
      </div>
    </div>
```

- [ ] **Step 4: Manually verify the markup renders**

Run: `npm run dev` (leave it running), open the printed local URL for `speaker.html` in a regular browser tab (not the Tauri window — no backend needed for a markup check). Confirm: the "Старт"/"Начать QA" buttons are invisible (both have `.hidden`), and the modal is invisible until `.modal-open` is toggled (check via devtools: temporarily add `modal-open` class to `#timer-settings-overlay` in the inspector and confirm it renders centered with both inputs and both buttons visible, then stop the dev server).

- [ ] **Step 5: Commit**

```bash
git add speaker.html
git commit -m "feat: add timer settings modal and Start/QA button markup to speaker.html"
```

---

### Task 7: Settings modal wiring + `open_presentation` call (`src/open-presentation.ts`)

**Files:**
- Modify: `src/open-presentation.ts`

**Interfaces:**
- Consumes: `parseDurationMinutes`, `loadDefaultDurationsMin`, `saveDurationsMin` from Task 5 (`src/timer-settings.ts`); DOM elements from Task 6 (`speaker.html`).
- Produces: `openPresentationFlow` (same exported signature as before: `(onError: (message: string) => void) => Promise<{ filename: string } | null>`) now shows the settings modal first and passes `talkDurationSecs`/`qaDurationSecs` (camelCase — see Global Constraints) to `invoke("open_presentation", ...)`.

- [ ] **Step 1: Update `src/open-presentation.ts`**

Replace the full file contents:

```typescript
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";

const settingsOverlay = document.getElementById("timer-settings-overlay")!;
const talkInput = document.getElementById("timer-settings-talk") as HTMLInputElement;
const qaInput = document.getElementById("timer-settings-qa") as HTMLInputElement;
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

function showTimerSettingsModal(): Promise<{ talkMin: number; qaMin: number } | null> {
  const { talkMin, qaMin } = loadDefaultDurationsMin();
  talkInput.value = String(talkMin);
  qaInput.value = String(qaMin);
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
      saveDurationsMin(talkMin, qaMin);
      cleanup();
      resolve({ talkMin, qaMin });
    }
    continueButton.addEventListener("click", onContinue);
    cancelButton.addEventListener("click", onCancel);
  });
}

export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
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
    return { filename };
  } catch (e) {
    onError(pipelineErrorToUserMessage(String(e)));
    return null;
  }
}
```

- [ ] **Step 2: Verify the existing pure-function test still passes**

Run: `npx vitest run src/open-presentation.test.ts 2>&1 | tail -30`
Expected: PASS (that test file only imports `pipelineErrorToUserMessage`, which is unchanged).

- [ ] **Step 3: Verify it typechecks**

Run: `npx tsc --noEmit 2>&1 | head -60`
Expected: no errors from `src/open-presentation.ts` (remaining errors, if any, are in `speaker.ts`, fixed in Task 8).

- [ ] **Step 4: Commit**

```bash
git add src/open-presentation.ts
git commit -m "feat: show talk/QA duration settings modal before opening a presentation"
```

---

### Task 8: `speaker.ts` — ticking timer, Start/QA buttons, phase-driven UI

**Files:**
- Modify: `speaker.ts`

**Interfaces:**
- Consumes: `TimerSnapshot` (Task 3), `computeRemainingSeconds`/`formatRemaining` (Task 4), `#timer-start-button`/`#timer-qa-button` (Task 6), `SlideChangedPayload.timer` (Task 2/3).

- [ ] **Step 1: Update `speaker.ts`**

Replace the full file contents:

```typescript
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFlow } from "./src/open-presentation";
import { computeRemainingSeconds, formatRemaining } from "./src/timer";
import type { SlideChangedPayload, SlideLike, TimerSnapshot } from "./src/shared/types";

// E2E testing bridge (@wdio/tauri-service). No-ops without the wdio-e2e
// Cargo feature's backend plugin, which is never compiled into a normal
// `tauri dev`/`tauri build`.
import("@wdio/tauri-plugin").catch(() => {});

const nextSlideEl = document.getElementById("next-slide")!;
const notesEl = document.getElementById("notes")!;
const timerEl = document.getElementById("timer")!;
const timerStartButton = document.getElementById("timer-start-button")!;
const timerQaButton = document.getElementById("timer-qa-button")!;
const thumbnailsEl = document.getElementById("thumbnails")!;
const slideCounterEl = document.getElementById("slide-counter")!;
const errorBanner = document.getElementById("error-banner")!;
const openButton = document.getElementById("open-button")!;
const filenameEl = document.getElementById("filename")!;

let thumbnails: SlideLike[] = [];
let currentIndex = 0;

let lastSnapshot: TimerSnapshot | null = null;
let lastReceivedAtMs = 0;
let qaAutoStartRequested = false;

export async function loadThumbnails(): Promise<void> {
  thumbnails = await invoke<SlideLike[]>("get_deck_summary");
  renderThumbnails(currentIndex);
}

function renderThumbnails(currentIndex: number) {
  thumbnailsEl.innerHTML = "";
  thumbnails.forEach((slide, i) => {
    const thumb = document.createElement("div");
    thumb.className = i === currentIndex ? "thumb thumb-active" : "thumb";
    renderSlideInto(thumb, slide);
    thumb.addEventListener("click", () => {
      void invoke("go_to_slide", { index: i });
    });
    thumbnailsEl.appendChild(thumb);
  });
}

function applyTimerSnapshot(snapshot: TimerSnapshot) {
  lastSnapshot = snapshot;
  lastReceivedAtMs = Date.now();
  if (snapshot.phase === "talk") qaAutoStartRequested = false;
  timerStartButton.classList.toggle("hidden", snapshot.phase !== "setup");
  timerQaButton.classList.toggle("hidden", snapshot.phase !== "talk");
  renderTimer();
}

function renderTimer() {
  if (!lastSnapshot) return;
  const deltaSec = (Date.now() - lastReceivedAtMs) / 1000;
  const remaining = computeRemainingSeconds(lastSnapshot, deltaSec);
  timerEl.textContent = formatRemaining(remaining);
  timerEl.classList.toggle("timer-overtime", remaining < 0);
  if (lastSnapshot.phase === "talk" && remaining <= 0 && !qaAutoStartRequested) {
    qaAutoStartRequested = true;
    void invoke("start_qa");
  }
}

setInterval(renderTimer, 1000);

listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, timer } = event.payload;
  currentIndex = current_index;
  renderSlideInto(nextSlideEl, next);
  notesEl.textContent = current.notes ?? "";
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
  applyTimerSnapshot(timer);
});

listen<TimerSnapshot>("timer-changed", (event) => {
  applyTimerSnapshot(event.payload);
});

window.addEventListener("keydown", (e) => {
  const action = keyToAction(e.key);
  if (!action) return;
  e.preventDefault();
  void invoke(action === "next" ? "next_slide" : "prev_slide");
});

timerStartButton.addEventListener("click", () => {
  void invoke("start_timer");
});

timerQaButton.addEventListener("click", () => {
  void invoke("start_qa");
});

openButton.addEventListener("click", () => {
  void openPresentationFlow((message) => {
    errorBanner.textContent = message;
    errorBanner.style.display = "block";
  }).then((result) => {
    if (result) {
      errorBanner.style.display = "none";
      filenameEl.textContent = result.filename;
      void loadThumbnails();
    }
  });
});
```

This removes the old inline `formatElapsed` function (superseded by `formatRemaining` from `src/timer.ts`) and the old direct `timerEl.textContent = formatElapsed(elapsed_seconds)` line inside the `slide-changed` listener (superseded by `applyTimerSnapshot`).

- [ ] **Step 2: Verify it typechecks**

Run: `npx tsc --noEmit 2>&1 | head -60`
Expected: no errors anywhere in the project.

- [ ] **Step 3: Run the full frontend test suite**

Run: `npx vitest run 2>&1 | tail -40`
Expected: all suites pass (`timer.test.ts`, `timer-settings.test.ts`, `open-presentation.test.ts`, `notes-export-guard.test.ts`, `shared/keymap.test.ts`, `shared/render-slide.test.ts`).

- [ ] **Step 4: Commit**

```bash
git add speaker.ts
git commit -m "feat: tick the speaker timer locally every second, wire Start/QA buttons and phase-driven UI"
```

---

### Task 9: Fix the e2e spec for the new `open_presentation` signature

**Files:**
- Modify: `e2e/specs/open-presentation.spec.js`

**Interfaces:**
- Consumes: `open_presentation` now requires `talkDurationSecs`/`qaDurationSecs` (camelCase) in addition to `path` (Task 2).

- [ ] **Step 1: Update the `core.invoke("open_presentation", ...)` call**

In `e2e/specs/open-presentation.spec.js`, change:

```javascript
      const slowDone = core.invoke("open_presentation", { path }).then(
```

to:

```javascript
      const slowDone = core.invoke("open_presentation", { path, talkDurationSecs: 1200, qaDurationSecs: 300 }).then(
```

- [ ] **Step 2: Commit**

```bash
git add e2e/specs/open-presentation.spec.js
git commit -m "test: pass talk/QA durations to open_presentation in the e2e spec"
```

(Full re-run of this spec happens in Task 10 alongside the rest of the verification pass — running it here alone would rebuild the release binary twice for no reason.)

---

### Task 10: Full verification pass

**Files:** none (verification only).

- [ ] **Step 1: Run every automated check**

```bash
cd /Users/v.morozov/projects/conference-kit
(cd src-tauri && cargo test 2>&1 | tail -60)
npx tsc --noEmit
npx vitest run 2>&1 | tail -60
npm run build
```

Expected: every command exits 0; `cargo test` shows the 9 new `presentation::tests` cases from Task 1 alongside the rest; `vitest run` shows the new `timer.test.ts`/`timer-settings.test.ts` suites passing.

- [ ] **Step 2: Run the real e2e test against a compiled binary**

```bash
npm run test:e2e:build
npx wdio run e2e/wdio.conf.js 2>&1 | tail -60
```

Expected: `open_presentation` spec passes with the updated invoke call from Task 9 — this exercises the *actual* compiled `talk_duration_secs`/`qa_duration_secs` parameters end-to-end, not just a typecheck.

- [ ] **Step 3: Manual short-duration check on a real build**

Rebuild and reinstall the app (same procedure used earlier this session to pick up the pdfium fix):

```bash
npx tauri build
pkill -f "/Applications/presenter-kit.app" 2>/dev/null; sleep 1
rm -rf "/Applications/presenter-kit.app"
cp -R "/Users/v.morozov/projects/conference-kit/src-tauri/target/release/bundle/macos/presenter-kit.app" "/Applications/presenter-kit.app"
open "/Applications/presenter-kit.app"
```

In the running app: click "Открыть…", set talk duration to `1` minute and QA duration to `1` minute in the modal (short values so overtime is quick to observe), open any real presentation file. Confirm, by watching the screen without touching the keyboard:

1. The timer shows `01:00` and does **not** count down yet; the "Старт" button is visible.
2. Clicking "Старт" hides it, shows "Начать QA", and the timer starts counting down once per second on its own (no slide navigation needed).
3. Around `00:00` the timer goes negative (`-00:0X`, red) and — without clicking anything — automatically switches to counting down from `01:00` again (the QA phase), confirming the auto-transition fired.
4. Let QA run past its own `01:00` and confirm it also goes negative/red instead of stopping at zero.
5. Repeat once more, this time clicking "Начать QA" manually a few seconds into the talk (well before `00:00`) — confirm the QA countdown starts from a value close to the full `01:00` (small overtime), demonstrating the deduction formula with a near-zero deduction.

This is the step that actually proves the feature works on screen — Task 1–9's automated tests only prove the arithmetic and the wiring compile, not that a human watching the app sees a ticking countdown (the same gap that let the pdfium concurrency crash and the frozen-thumbnails bug ship earlier in this project).

- [ ] **Step 4: Commit anything left uncommitted**

```bash
git status --short
```

If this shows anything beyond the untracked `src-tauri/target/`/`dist/` build output (already gitignored), investigate before finishing — every prior task already committed its own changes, so this should be empty.
