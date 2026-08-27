# Сетка экрана докладчика: текущий слайд, пресеты раскладки

Дата: 2026-08-27

## Контекст

Экран докладчика (`speaker.html`/`speaker.ts`) сейчас не показывает сам
текущий слайд — только превью следующего (`#next-slide`), тезисы
(`#notes-col`, уже скрывается, когда у слайда нет тезисов) и полосу
мини-слайдов внизу. Докладчику неудобно ориентироваться без текущего слайда
перед глазами, и раскладка (`.body` — flex-ряд из двух колонок) негибкая:
единственный на сегодня спецслучай — растягивание превью следующего слайда
на всю ширину, когда тезисов нет.

## Цель

1. Добавить блок «Текущий слайд» — рендер уже приходящего в
   `SlideChangedPayload.current` слайда (сейчас используется только для
   тезисов/счётчика/мини-слайдов, самого слайда на экране докладчика ещё не
   было). Бэкенд не меняется.
2. Ввести сетку 2×2 как раскладку по умолчанию: слева сверху вниз «Текущий»
   и «Следующий» (равные по высоте), справа — «Тезисы» на всю высоту обеих
   строк. Полоса мини-слайдов — как и сейчас, отдельной строкой на всю
   ширину под сеткой, вне грида.
3. Добавить два дополнительных пресета раскладки, выбираемых докладчиком в
   модалке настроек при открытии файла (там же, где сейчас длительность
   доклада/QA):
   - **Сетка 2×2** (по умолчанию) — раскладка из п. 2.
   - **Одна колонка** — текущий, следующий, тезисы друг под другом на всю
     ширину.
   - **Компактная** — сегодняшняя раскладка: блока «Текущий слайд» нет,
     следующий и тезисы в ряд.
4. Выбранный пресет запоминается в `localStorage` — по тому же принципу,
   что и длительность доклада/QA (`src/timer-settings.ts`).
5. Во всех пресетах при отсутствии тезисов у слайда колонка/блок тезисов
   по-прежнему скрывается (существующее поведение), а оставшиеся блоки
   раскладки перестраиваются, чтобы не оставлять пустого места — это
   заменяет собой сегодняшний точечный костыль `.next-col-full`.

## Вне рамок

- Настройка пропорций (ширины колонок, высоты строк) — только выбор из
  трёх готовых пресетов.
- Переключение пресета во время показа презентации — только в модалке
  перед открытием файла, как и длительность доклада/QA.
- Мини-слайды остаются как есть (отдельная горизонтальная полоса снизу,
  вне сетки) ни в одном из трёх пресетов не встраиваются внутрь грида.

## Раскладка пресетов

Три пресета описываются как `grid-template-columns` /
`grid-template-rows` / `grid-template-areas` контейнера `.body`, при этом
у каждого дочернего блока фиксированный `grid-area` (`current` / `next` /
`notes`), одинаковый во всех пресетах:

```css
.current-col { grid-area: current; }
.next-col    { grid-area: next; }
.notes-col   { grid-area: notes; }
```

**Сетка 2×2** (`grid`, есть тезисы):
```
grid-template-columns: 1fr 1fr;
grid-template-rows: 1fr 1fr;
grid-template-areas:
  "current notes"
  "next    notes";
```

**Сетка 2×2** (`grid`, тезисов нет — колонка тезисов скрыта):
```
grid-template-columns: 1fr;
grid-template-rows: 1fr 1fr;
grid-template-areas:
  "current"
  "next";
```

**Одна колонка** (`single-column`, есть тезисы):
```
grid-template-columns: 1fr;
grid-template-rows: 1fr 1fr 1fr;
grid-template-areas:
  "current"
  "next"
  "notes";
```

**Одна колонка** (`single-column`, тезисов нет):
```
grid-template-columns: 1fr;
grid-template-rows: 1fr 1fr;
grid-template-areas:
  "current"
  "next";
```

**Компактная** (`compact`, есть тезисы) — блок «Текущий» скрыт всегда,
независимо от тезисов:
```
grid-template-columns: 1fr 1fr;
grid-template-rows: 1fr;
grid-template-areas: "next notes";
```

**Компактная** (`compact`, тезисов нет):
```
grid-template-columns: 1fr;
grid-template-rows: 1fr;
grid-template-areas: "next";
```

**Риск для реализации (проверить визуально):** `.slide-preview`
(`#current-slide`/`#next-slide`) держит `aspect-ratio: 16/9`, а высоту
строки в гриде теперь задаёт `1fr`, а не содержимое, как раньше во
flex-колонке. Пока у `.slide-col` (грид-элемента) остаётся `min-height: 0`
(уже заложено в общем классе), браузер имеет право сжать содержимое ниже
его "естественной" по aspect-ratio высоты вместо того, чтобы раздувать
строку грида — то есть переполнения быть не должно, но сам слайд может
не дотягивать по высоте до всей выделенной строки (пустая полоса снизу
превью) либо обрезаться `overflow:hidden`. Не блокер дизайна, но
разработчику стоит открыть реальную презентацию в пресете «Сетка 2×2» и
глазами проверить, что оба превью выглядят опрятно, а не обрезаны/с
разрывом.

Скрытие блоков — через существующий класс `.hidden` (`display: none`), а
не через отсутствие в `grid-template-areas` (иначе браузер расставит
скрытые-по-области, но не по `display`, элементы в неявную сетку и
испортит раскладку):
- `.notes-col` — скрыт, когда у текущего слайда нет тезисов (как сейчас).
- `.current-col` — скрыт всегда в пресете `compact`.

## Архитектура

### `src/grid-layout.ts` (новый, чистый модуль — без DOM/Tauri)

```typescript
export type GridPreset = "grid" | "single-column" | "compact";

export interface GridLayoutStyle {
  gridTemplateColumns: string;
  gridTemplateRows: string;
  gridTemplateAreas: string;
}

export function computeGridLayout(preset: GridPreset, hasNotes: boolean): GridLayoutStyle
```

Возвращает одну из шести комбинаций выше (3 пресета × наличие тезисов).
Юнит-тестируется по образцу `src/timer.ts` — без DOM, без localStorage.

### `src/grid-settings.ts` (новый, аналог `src/timer-settings.ts`)

```typescript
const STORAGE_KEY = "presenter-kit:grid-preset";
const DEFAULT_PRESET: GridPreset = "grid";

export function loadGridPreset(): GridPreset   // валидирует значение, иначе DEFAULT_PRESET
export function saveGridPreset(preset: GridPreset): void
```

### `speaker.html`

- Новый блок в `.body`: `<div class="current-col slide-col" id="current-col"><div class="section-label">Текущий слайд</div><div id="current-slide" class="slide-preview"></div></div>`.
- `#next-slide`/`#current-slide` делят общий класс `.slide-preview` (сегодняшние правила `#next-slide { position: relative; border-radius: ...; aspect-ratio: 16/9; ... }` переносятся на этот класс). `.next-col`/`.current-col` делят общий класс `.slide-col` (`display:flex; flex-direction:column; gap:10px; min-height:0` — без фиксированной ширины: её теперь задаёт грид).
- `.body` — `display: grid` вместо `display: flex`; `gap`/`padding`/`flex:1`/`min-height:0` остаются. Inline `style` на `grid-template-*` не пишется в разметке — выставляется из `speaker.ts`.
- В модалке `#timer-settings-overlay` — новое поле:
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
  Стилизуется как существующие `.modal-field input` (общий селектор `.modal-field input, .modal-field select`).

### `src/open-presentation.ts`

- `showTimerSettingsModal()` при открытии модалки выставляет
  `gridSelect.value = loadGridPreset()`; при «Продолжить» —
  `saveGridPreset(...)` и добавляет `gridPreset` в резолвимый объект.
- `openPresentationFlow` пробрасывает `gridPreset` в возвращаемый
  результат: `{ filename, gridPreset }`. Пресет не передаётся в
  `open_presentation` (Rust) — это чисто фронтенд-настройка отображения,
  бэкенд о ней не знает.

### `speaker.ts`

- Новые элементы: `currentColEl`, `currentSlideEl`, `bodyEl` (контейнер
  `.body`).
- Модульная переменная `let gridPreset: GridPreset = "grid";`, обновляется
  в обработчике клика по «Открыть…» из `result.gridPreset`.
- Новая функция `applyGridLayout(hasNotes: boolean)`: вызывает
  `computeGridLayout(gridPreset, hasNotes)` и присваивает три поля
  `bodyEl.style.gridTemplateColumns/Rows/Areas`; также
  `currentColEl.classList.toggle("hidden", gridPreset === "compact")`.
- **Начальное состояние.** До первого `"slide-changed"` (между загрузкой
  страницы и открытием файла) `applyGridLayout` иначе не вызывается, а
  `grid-area`-имена на дочерних блоках без заданного
  `grid-template-areas` на `.body` уводят раскладку в недетерминированную
  неявную сетку браузера. Поэтому: `applyGridLayout(false)` вызывается
  один раз в конце модуля при загрузке (сразу после объявления функции,
  до `listen(...)`), с дефолтным `gridPreset = "grid"`, то есть до
  открытия файла страница уже стоит в раскладке «Сетка 2×2, тезисов нет»
  (`current`/`next` в одну колонку). `#notes-col` и `#current-col` при
  этом остаются видимыми, но пустыми — как и сегодня `#notes-col` до
  первого слайда (это не регрессия: контейнеры и сейчас существуют в
  разметке и видны пустыми до открытия файла).
- В обработчике `"slide-changed"`:
  - `renderSlideInto(currentSlideEl, current)`, затем
    `addSlideNumberBadge(currentSlideEl, current_index + 1, "next-slide-number")`
    — тот же вызов и тот же CSS-класс (`next-slide-number`, крупный
    кружок), что уже используется для превью следующего слайда; название
    класса описывает размер бейджа, а не то, к какому блоку он
    привязан, так что переименование не требуется.
  - вызов `applyGridLayout(!!current.notes)` вместо сегодняшних
    отдельных строк `notesColEl.classList.toggle(...)` и
    `nextColEl.classList.toggle("next-col-full", ...)` (второе — удаляется
    вместе с классом `.next-col-full` в CSS, эта логика теперь внутри
    `computeGridLayout`).

## Обработка ошибок

- Некорректное/устаревшее значение в `localStorage` под ключом пресета
  (например, от будущей версии с другим набором пресетов) — трактуется
  как отсутствующее, откат на `DEFAULT_PRESET`, как и в
  `timer-settings.ts` для длительностей.

## Тестирование

- `src/grid-layout.test.ts`: все 6 комбинаций (3 пресета × наличие/отсутствие
  тезисов) — точное совпадение `columns`/`rows`/`areas` с ожидаемым.
- `src/grid-settings.test.ts` (по образцу `timer-settings.test.ts`):
  - без сохранённого значения → `DEFAULT_PRESET`;
  - сохранённое валидное значение возвращается как есть;
  - сохранённое невалидное/чужеродное значение → откат на `DEFAULT_PRESET`.
- Разметка/DOM-склейка в `speaker.ts`/`speaker.html`/`open-presentation.ts`
  юнит-тестами не покрывается — как и остальная DOM-логика этих файлов
  сегодня (нативный диалог выбора файла, слушатели событий Tauri).
