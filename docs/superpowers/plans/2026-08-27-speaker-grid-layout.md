# Сетка экрана докладчика: текущий слайд, пресеты раскладки — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a "current slide" preview to the speaker screen and make the
speaker-screen layout switchable between three presets (2×2 grid, single
column, today's compact layout), selected once at file-open time and
persisted in `localStorage`.

**Architecture:** Two new pure TypeScript modules (`grid-layout.ts` for the
CSS-values-from-state computation, `grid-settings.ts` for persistence),
mirroring the existing `timer.ts`/`timer-settings.ts` split. `speaker.html`'s
`.body` container switches from flexbox to CSS Grid; `speaker.ts` sets the
grid's `grid-template-*` inline styles at runtime by calling the pure
function. The settings modal (`open-presentation.ts`) gains a third field
(preset `<select>`) alongside the existing talk/QA duration inputs, wired the
same way. No Rust/backend changes — this is a frontend-only display concern.

**Tech Stack:** TypeScript, Vite, Vitest, plain DOM (no framework), Tauri v2
frontend APIs (`@tauri-apps/api/event`, `@tauri-apps/plugin-dialog`).

## Global Constraints

- Tauri commands default to `ArgumentCase::Camel` — JS `invoke()` calls use
  camelCase keys. Not relevant to this plan's new code (no new Tauri
  commands are added), but do not break this convention in any code you
  touch that does call `invoke`.
- `tsconfig.json`'s `include` already covers `src`, `audience.ts`, and
  `speaker.ts` — new files under `src/` are automatically type-checked; no
  `tsconfig.json` change needed.
- `vitest.setup.ts` already points `globalThis.localStorage` at a real jsdom
  `Storage` instance — new tests using `localStorage` need no additional
  setup.
- Follow the design doc exactly:
  `docs/superpowers/specs/2026-08-27-speaker-grid-layout-design.md`.

---

## File Structure

- **Create** `src/grid-layout.ts` — pure function computing
  `grid-template-columns/rows/areas` from `(preset, hasNotes)`. No DOM, no
  Tauri, no localStorage.
- **Create** `src/grid-layout.test.ts` — all 6 `(preset, hasNotes)`
  combinations.
- **Create** `src/grid-settings.ts` — `loadGridPreset()`/`saveGridPreset()`,
  mirrors `src/timer-settings.ts`.
- **Create** `src/grid-settings.test.ts` — mirrors
  `src/timer-settings.test.ts`'s load/save/corrupted-value tests.
- **Modify** `speaker.html` — add `#current-col`/`#current-slide` markup,
  shared `.slide-col`/`.slide-preview` classes, `.body` becomes a grid
  container, add the preset `<select>` to the settings modal.
- **Modify** `src/open-presentation.ts` — `showTimerSettingsModal()` reads
  and writes the grid preset alongside durations; `openPresentationFlow`
  returns it.
- **Modify** `speaker.ts` — render the current slide, call
  `applyGridLayout()` on load and on every `slide-changed`, remove the
  `.next-col-full` special case it replaces.

---

### Task 1: `grid-layout.ts` — pure layout computation

**Files:**
- Create: `src/grid-layout.ts`
- Test: `src/grid-layout.test.ts`

**Interfaces:**
- Produces: `export type GridPreset = "grid" | "single-column" | "compact";`
  `export interface GridLayoutStyle { gridTemplateColumns: string; gridTemplateRows: string; gridTemplateAreas: string; }`
  `export function computeGridLayout(preset: GridPreset, hasNotes: boolean): GridLayoutStyle`

- [ ] **Step 1: Write the failing tests**

Create `src/grid-layout.test.ts`:

```typescript
import { describe, expect, it } from "vitest";
import { computeGridLayout } from "./grid-layout";

describe("computeGridLayout", () => {
  it("grid preset with notes: current+next stacked left, notes full-height right", () => {
    expect(computeGridLayout("grid", true)).toEqual({
      gridTemplateColumns: "1fr 1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current notes" "next notes"',
    });
  });

  it("grid preset without notes: single column of current+next", () => {
    expect(computeGridLayout("grid", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current" "next"',
    });
  });

  it("single-column preset with notes: current, next, notes stacked", () => {
    expect(computeGridLayout("single-column", true)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr 1fr",
      gridTemplateAreas: '"current" "next" "notes"',
    });
  });

  it("single-column preset without notes: current, next stacked", () => {
    expect(computeGridLayout("single-column", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr 1fr",
      gridTemplateAreas: '"current" "next"',
    });
  });

  it("compact preset with notes: next and notes side by side, no current row", () => {
    expect(computeGridLayout("compact", true)).toEqual({
      gridTemplateColumns: "1fr 1fr",
      gridTemplateRows: "1fr",
      gridTemplateAreas: '"next notes"',
    });
  });

  it("compact preset without notes: next alone", () => {
    expect(computeGridLayout("compact", false)).toEqual({
      gridTemplateColumns: "1fr",
      gridTemplateRows: "1fr",
      gridTemplateAreas: '"next"',
    });
  });
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run src/grid-layout.test.ts`
Expected: FAIL — `Cannot find module './grid-layout'` (file doesn't exist yet).

- [ ] **Step 3: Write the implementation**

Create `src/grid-layout.ts`:

```typescript
export type GridPreset = "grid" | "single-column" | "compact";

export interface GridLayoutStyle {
  gridTemplateColumns: string;
  gridTemplateRows: string;
  gridTemplateAreas: string;
}

export function computeGridLayout(preset: GridPreset, hasNotes: boolean): GridLayoutStyle {
  if (preset === "compact") {
    return hasNotes
      ? { gridTemplateColumns: "1fr 1fr", gridTemplateRows: "1fr", gridTemplateAreas: '"next notes"' }
      : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr", gridTemplateAreas: '"next"' };
  }

  if (preset === "single-column") {
    return hasNotes
      ? { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr 1fr", gridTemplateAreas: '"current" "next" "notes"' }
      : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current" "next"' };
  }

  // preset === "grid"
  return hasNotes
    ? { gridTemplateColumns: "1fr 1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current notes" "next notes"' }
    : { gridTemplateColumns: "1fr", gridTemplateRows: "1fr 1fr", gridTemplateAreas: '"current" "next"' };
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `npx vitest run src/grid-layout.test.ts`
Expected: PASS, 6/6.

- [ ] **Step 5: Typecheck**

Run: `npx tsc --noEmit`
Expected: no errors.

- [ ] **Step 6: Commit**

```bash
git add src/grid-layout.ts src/grid-layout.test.ts
git commit -m "feat: add pure grid-layout computation for speaker-screen presets"
```

---

### Task 2: `grid-settings.ts` — preset persistence

**Files:**
- Create: `src/grid-settings.ts`
- Test: `src/grid-settings.test.ts`

**Interfaces:**
- Consumes: `GridPreset` from `./grid-layout` (Task 1).
- Produces: `export function loadGridPreset(): GridPreset`
  `export function saveGridPreset(preset: GridPreset): void`

- [ ] **Step 1: Write the failing tests**

Create `src/grid-settings.test.ts`:

```typescript
import { beforeEach, describe, expect, it } from "vitest";
import { loadGridPreset, saveGridPreset } from "./grid-settings";

describe("loadGridPreset / saveGridPreset", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("falls back to the grid preset when nothing was ever saved", () => {
    expect(loadGridPreset()).toBe("grid");
  });

  it("returns the last saved preset", () => {
    saveGridPreset("single-column");
    expect(loadGridPreset()).toBe("single-column");
  });

  it("falls back to the grid preset if stored data is not a known preset", () => {
    localStorage.setItem("presenter-kit:grid-preset", "not-a-real-preset");
    expect(loadGridPreset()).toBe("grid");
  });
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run src/grid-settings.test.ts`
Expected: FAIL — `Cannot find module './grid-settings'`.

- [ ] **Step 3: Write the implementation**

Create `src/grid-settings.ts`:

```typescript
import type { GridPreset } from "./grid-layout";

const STORAGE_KEY = "presenter-kit:grid-preset";
const DEFAULT_PRESET: GridPreset = "grid";
const VALID_PRESETS: GridPreset[] = ["grid", "single-column", "compact"];

export function loadGridPreset(): GridPreset {
  const raw = localStorage.getItem(STORAGE_KEY);
  return VALID_PRESETS.includes(raw as GridPreset) ? (raw as GridPreset) : DEFAULT_PRESET;
}

export function saveGridPreset(preset: GridPreset): void {
  localStorage.setItem(STORAGE_KEY, preset);
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `npx vitest run src/grid-settings.test.ts`
Expected: PASS, 3/3.

- [ ] **Step 5: Typecheck**

Run: `npx tsc --noEmit`
Expected: no errors.

- [ ] **Step 6: Commit**

```bash
git add src/grid-settings.ts src/grid-settings.test.ts
git commit -m "feat: add grid-preset persistence in localStorage"
```

---

### Task 3: `speaker.html` — grid container, current-slide block, preset select

**Files:**
- Modify: `speaker.html`

**Interfaces:**
- Consumes: nothing (markup/CSS only).
- Produces: DOM ids `current-col`, `current-slide`, `timer-settings-grid`
  that Tasks 4 and 5 attach behavior to.

- [ ] **Step 1: Replace the `.next-col`/`.notes-col` CSS with shared
      `.slide-col`/`.slide-preview` classes and switch `.body` to grid**

In `speaker.html`, replace lines 97–117 (from `.body { display: flex; ... }`
through the end of the `#notes { ... }` block) with:

```css
      .body {
        display: grid;
        gap: 20px; padding: 20px 22px; flex: 1; min-height: 0;
      }

      .slide-col { display: flex; flex-direction: column; gap: 10px; min-height: 0; }
      .current-col { grid-area: current; }
      .next-col { grid-area: next; }
      .section-label {
        font-size: 11px; font-weight: 700; letter-spacing: 0.08em;
        text-transform: uppercase; color: #7d8695;
      }
      .slide-preview {
        position: relative; border-radius: 14px; overflow: hidden;
        border: 1px solid #262c36; aspect-ratio: 16/9; background: #161a21;
      }
      .slide-preview img, .slide-preview > *:not(.next-slide-number) { width: 100%; height: 100%; }

      .notes-col { grid-area: notes; min-width: 0; display: flex; flex-direction: column; gap: 10px; min-height: 0; }
      #notes {
        flex: 1; min-height: 0; overflow-y: auto;
        border: 1px solid #262c36; border-radius: 14px; background: #161a21;
        padding: 22px 24px; font-size: 17px; line-height: 1.65; color: #e3e7ec;
        white-space: pre-line;
      }
```

This removes `.next-col { width: 340px; flex-shrink: 0; ... }` and
`.next-col.next-col-full { width: 100%; }` (superseded by
`computeGridLayout`'s per-preset templates from Task 1) and the old
`#next-slide { ... }` / `#next-slide img, #next-slide > *:not(...) { ... }`
rules (renamed to the shared `.slide-preview` class so `#current-slide` can
reuse them).

- [ ] **Step 2: Update `.thumb`'s child selector to match the renamed pattern (no rename needed there — leave as is)**

`.thumb img, .thumb > *:not(.slide-number-badge) { width: 100%; height: 100%; }`
is unrelated to `.slide-preview` and stays untouched.

- [ ] **Step 3: Add the `select` styling to the existing `.modal-field input` rule**

Change:
```css
      .modal-field input {
```
to:
```css
      .modal-field input, .modal-field select {
```
(same rule body, just widen the selector — this is the block starting
`background: #101318; border: 1px solid #333a46; ...`).

- [ ] **Step 4: Add the current-slide block and preset select to the body markup**

Replace the `.body` block:
```html
    <div class="body">
      <div class="next-col" id="next-col">
        <div class="section-label">Следующий слайд</div>
        <div id="next-slide"></div>
      </div>
      <div class="notes-col hidden" id="notes-col">
        <div class="section-label">Тезисы</div>
        <div id="notes"></div>
      </div>
    </div>
```
with:
```html
    <div class="body">
      <div class="current-col slide-col" id="current-col">
        <div class="section-label">Текущий слайд</div>
        <div id="current-slide" class="slide-preview"></div>
      </div>
      <div class="next-col slide-col" id="next-col">
        <div class="section-label">Следующий слайд</div>
        <div id="next-slide" class="slide-preview"></div>
      </div>
      <div class="notes-col hidden" id="notes-col">
        <div class="section-label">Тезисы</div>
        <div id="notes"></div>
      </div>
    </div>
```

- [ ] **Step 5: Add the preset `<select>` to the settings modal**

In the `#timer-settings-overlay` modal, after the QA duration field and
before `#timer-settings-error`, add:
```html
        <label class="modal-field">
          <span>Раскладка экрана</span>
          <select id="timer-settings-grid">
            <option value="grid">Сетка 2×2</option>
            <option value="single-column">Одна колонка</option>
            <option value="compact">Компактная (без текущего слайда)</option>
          </select>
        </label>
```
so the modal reads:
```html
        <label class="modal-field">
          <span>Длительность доклада, мин</span>
          <input id="timer-settings-talk" type="number" min="1" step="1" />
        </label>
        <label class="modal-field">
          <span>Длительность QA, мин</span>
          <input id="timer-settings-qa" type="number" min="1" step="1" />
        </label>
        <label class="modal-field">
          <span>Раскладка экрана</span>
          <select id="timer-settings-grid">
            <option value="grid">Сетка 2×2</option>
            <option value="single-column">Одна колонка</option>
            <option value="compact">Компактная (без текущего слайда)</option>
          </select>
        </label>
        <div id="timer-settings-error" class="modal-error"></div>
```

- [ ] **Step 6: Typecheck and build the frontend to catch markup/CSS mistakes**

Run: `npx tsc --noEmit && npx vite build`
Expected: both succeed (vite build will fail loudly on malformed HTML).

Note: `speaker.ts` still references the old, now-removed
`nextColEl.classList.toggle("next-col-full", ...)` call at this point —
that's fine, it's plain JS calling `classList.toggle` with a class that no
longer has a CSS rule; it doesn't break the build. Task 5 removes that line.

- [ ] **Step 7: Commit**

```bash
git add speaker.html
git commit -m "feat: restructure speaker-screen body into a CSS grid with a current-slide block"
```

---

### Task 4: `open-presentation.ts` — wire the preset select into the modal

**Files:**
- Modify: `src/open-presentation.ts`

**Interfaces:**
- Consumes: `GridPreset` from `./grid-layout` (Task 1),
  `loadGridPreset`/`saveGridPreset` from `./grid-settings` (Task 2), DOM id
  `timer-settings-grid` (Task 3).
- Produces: `openPresentationFlow` now resolves
  `{ filename: string; gridPreset: GridPreset } | null` — Task 5 consumes
  `result.gridPreset`.

- [ ] **Step 1: Add the import and element reference**

In `src/open-presentation.ts`, change:
```typescript
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";

const settingsOverlay = document.getElementById("timer-settings-overlay")!;
const talkInput = document.getElementById("timer-settings-talk") as HTMLInputElement;
const qaInput = document.getElementById("timer-settings-qa") as HTMLInputElement;
```
to:
```typescript
import { loadDefaultDurationsMin, parseDurationMinutes, saveDurationsMin } from "./timer-settings";
import { loadGridPreset, saveGridPreset } from "./grid-settings";
import type { GridPreset } from "./grid-layout";

const settingsOverlay = document.getElementById("timer-settings-overlay")!;
const talkInput = document.getElementById("timer-settings-talk") as HTMLInputElement;
const qaInput = document.getElementById("timer-settings-qa") as HTMLInputElement;
const gridSelect = document.getElementById("timer-settings-grid") as HTMLSelectElement;
```

- [ ] **Step 2: Pre-fill and read back the preset in `showTimerSettingsModal`**

Change the function signature and body:
```typescript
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
```

- [ ] **Step 3: Propagate `gridPreset` through `openPresentationFlow`**

Change:
```typescript
export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
  const durations = await showTimerSettingsModal();
  if (!durations) return null;
```
to:
```typescript
export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string; gridPreset: GridPreset } | null> {
  const durations = await showTimerSettingsModal();
  if (!durations) return null;
```

And change the return in the success branch:
```typescript
    const filename = path.split(/[\\/]/).pop() ?? path;
    return { filename };
```
to:
```typescript
    const filename = path.split(/[\\/]/).pop() ?? path;
    return { filename, gridPreset: durations.gridPreset };
```

- [ ] **Step 4: Typecheck**

Run: `npx tsc --noEmit`
Expected: errors in `speaker.ts` about the changed `openPresentationFlow`
return type not yet being handled — that's expected, Task 5 fixes it. Confirm
the error is scoped to `speaker.ts` and `open-presentation.ts` itself has no
errors (e.g. run `npx tsc --noEmit 2>&1 | grep open-presentation` — expect no
output from that file).

- [ ] **Step 5: Run the existing open-presentation unit tests**

Run: `npx vitest run src/open-presentation.test.ts`
Expected: PASS — this file only tests `pipelineErrorToUserMessage`, which is
untouched.

- [ ] **Step 6: Commit**

```bash
git add src/open-presentation.ts
git commit -m "feat: add grid-preset field to the presentation-open settings modal"
```

---

### Task 5: `speaker.ts` — render the current slide, apply the grid layout

**Files:**
- Modify: `speaker.ts`

**Interfaces:**
- Consumes: `computeGridLayout`, `GridPreset` from `src/grid-layout.ts`
  (Task 1); `openPresentationFlow` now resolving
  `{ filename; gridPreset }` (Task 4); DOM ids `current-col`,
  `current-slide` (Task 3).

- [ ] **Step 1: Add imports and element references**

Change:
```typescript
import { renderSlideInto } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFlow } from "./src/open-presentation";
import { computeRemainingSeconds, formatRemaining } from "./src/timer";
import type { SlideChangedPayload, SlideLike, TimerSnapshot } from "./src/shared/types";
```
to:
```typescript
import { renderSlideInto } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFlow } from "./src/open-presentation";
import { computeRemainingSeconds, formatRemaining } from "./src/timer";
import { computeGridLayout } from "./src/grid-layout";
import type { GridPreset } from "./src/grid-layout";
import type { SlideChangedPayload, SlideLike, TimerSnapshot } from "./src/shared/types";
```

Change:
```typescript
const nextSlideEl = document.getElementById("next-slide")!;
const nextColEl = document.getElementById("next-col")!;
const notesEl = document.getElementById("notes")!;
const notesColEl = document.getElementById("notes-col")!;
```
to:
```typescript
const bodyEl = document.querySelector(".body") as HTMLElement;
const currentSlideEl = document.getElementById("current-slide")!;
const currentColEl = document.getElementById("current-col")!;
const nextSlideEl = document.getElementById("next-slide")!;
const notesEl = document.getElementById("notes")!;
const notesColEl = document.getElementById("notes-col")!;
```

(`nextColEl` is dropped — it was only used for the now-removed
`next-col-full` toggle.)

- [ ] **Step 2: Add `gridPreset` state and `applyGridLayout`**

After the existing `let qaAutoStartRequested = false;` line, add:
```typescript
let gridPreset: GridPreset = "grid";

function applyGridLayout(hasNotes: boolean) {
  const layout = computeGridLayout(gridPreset, hasNotes);
  bodyEl.style.gridTemplateColumns = layout.gridTemplateColumns;
  bodyEl.style.gridTemplateRows = layout.gridTemplateRows;
  bodyEl.style.gridTemplateAreas = layout.gridTemplateAreas;
  currentColEl.classList.toggle("hidden", gridPreset === "compact");
}

applyGridLayout(false);
```

Placing `applyGridLayout(false)` here (module scope, top-level, runs once on
page load) establishes a deterministic layout before the first
`"slide-changed"` event — see the design doc's "Начальное состояние" note.

- [ ] **Step 3: Render the current slide and its badge in the `slide-changed` handler**

Change:
```typescript
listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, timer } = event.payload;
  currentIndex = current_index;
  renderSlideInto(nextSlideEl, next);
  if (next) addSlideNumberBadge(nextSlideEl, current_index + 2, "next-slide-number");
  notesEl.textContent = current.notes ?? "";
  notesColEl.classList.toggle("hidden", !current.notes);
  nextColEl.classList.toggle("next-col-full", !current.notes);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
  applyTimerSnapshot(timer);
});
```
to:
```typescript
listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, timer } = event.payload;
  currentIndex = current_index;
  renderSlideInto(currentSlideEl, current);
  addSlideNumberBadge(currentSlideEl, current_index + 1, "next-slide-number");
  renderSlideInto(nextSlideEl, next);
  if (next) addSlideNumberBadge(nextSlideEl, current_index + 2, "next-slide-number");
  notesEl.textContent = current.notes ?? "";
  notesColEl.classList.toggle("hidden", !current.notes);
  applyGridLayout(!!current.notes);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
  applyTimerSnapshot(timer);
});
```

- [ ] **Step 4: Capture the chosen preset when a presentation is opened**

Change:
```typescript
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
to:
```typescript
openButton.addEventListener("click", () => {
  void openPresentationFlow((message) => {
    errorBanner.textContent = message;
    errorBanner.style.display = "block";
  }).then((result) => {
    if (result) {
      errorBanner.style.display = "none";
      filenameEl.textContent = result.filename;
      gridPreset = result.gridPreset;
      void loadThumbnails();
    }
  });
});
```

- [ ] **Step 5: Typecheck**

Run: `npx tsc --noEmit`
Expected: no errors (this resolves the errors Task 4 introduced).

- [ ] **Step 6: Run the full frontend test suite**

Run: `npx vitest run`
Expected: all suites PASS, including the new `grid-layout.test.ts` and
`grid-settings.test.ts` from Tasks 1–2.

- [ ] **Step 7: Commit**

```bash
git add speaker.ts
git commit -m "feat: render the current slide and apply the chosen grid-layout preset"
```

---

### Task 6: Full verification — build, e2e, manual check

**Files:** none (verification only).

- [ ] **Step 1: Typecheck and unit-test the whole frontend**

Run: `npx tsc --noEmit && npx vitest run`
Expected: no type errors; all tests pass.

- [ ] **Step 2: Run the Rust test suite**

Run: `cd src-tauri && cargo test && cd ..`
Expected: all pass — this plan makes no Rust changes, this is a regression
guard.

- [ ] **Step 3: Production frontend build**

Run: `npx vite build`
Expected: succeeds, no warnings about missing files/broken imports.

- [ ] **Step 4: Full Tauri release build and reinstall**

```bash
npx tauri build
pkill -f "/Applications/presenter-kit.app" 2>/dev/null
sleep 1
rm -rf "/Applications/presenter-kit.app"
cp -R "src-tauri/target/release/bundle/macos/presenter-kit.app" "/Applications/presenter-kit.app"
open "/Applications/presenter-kit.app"
```
Expected: build succeeds; app launches.

- [ ] **Step 5: Manual check (report results, do not click through the live app yourself if the user is testing live — hand this checklist to the user)**

1. Open a presentation, leave the layout `<select>` on "Сетка 2×2" (default).
   Expect: current slide top-left, next slide bottom-left, thumbnails strip
   at bottom. If the slide's first slide has no notes, the right column
   should be absent and the left column should span full width.
2. Navigate to a slide that has notes (if the deck has any) — expect the
   notes column to appear on the right, current+next slides both visible in
   the left column, each with its own numbered badge in the corner matching
   its actual slide number.
3. Re-open (or open another file) choosing "Одна колонка" — expect current,
   next, and (if present) notes stacked vertically, each full width.
4. Re-open choosing "Компактная (без текущего слайда)" — expect no current-
   slide block at all; layout matches the pre-this-plan appearance (next +
   notes side by side, or next alone if no notes).
5. Confirm the chosen preset is remembered: close and reopen the settings
   modal without changing the `<select>` — its value should match the last
   choice, not reset to "Сетка 2×2".

- [ ] **Step 6: Update the SDD ledger / wrap up**

If running under `subagent-driven-development`, append the Task 6 completion
entry to the SDD progress ledger and proceed to the plan's final
whole-branch review per that skill's process.
