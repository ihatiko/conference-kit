# Presenter Kit Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a macOS Tauri app that opens a PDF/PPTX/PPTM/KEY presentation and drives two windows — a fullscreen audience view on the external display and a speaker view (next slide, notes, timer, thumbnail grid) on the built-in display.

**Architecture:** Rust core (Tauri) owns the conversion pipeline, presentation state, and window/monitor management; a thin HTML/TS UI layer renders whatever the core emits (a base64 PNG for PDF slides, or a self-contained HTML fragment for PPTX slides) into an identical `<div>` in both windows.

**Tech Stack:** Rust, Tauri v2, `pdfium-render` (dynamic-linked Pdfium, vendored `.dylib` bundled as a Tauri resource — no static build exists for macOS), `pptx2html-core` (git dependency, crate `pptx2html-core` from `kim62210/pptx2html-turbo` tag `v2.0.1`), `charming` (chart rendering, `ssr`+`ssr-raster` features), `quick-xml` + `zip` for notes/geometry/media/chart-data extraction, TypeScript (no framework — vanilla DOM) for the two windows, Vitest for frontend unit tests.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-08-24-presenter-view-design.md` (rev. commit `06d459c`).
- Supported formats in v1: `.pdf`, `.pptx`, `.pptm`, `.key`. No `.odp`, no LibreOffice anywhere in the codebase.
- No fallback conversion path for `.pptx`/`.pptm` — a `pptx2html-core` failure is a terminal error surfaced to the user, not retried through another converter.
- Navigation is keyboard-only (arrows, PageUp/PageDown, space). No network/remote-control code in v1.
- Build-animations inside a single slide are not implemented — a slide's elements render fully visible immediately; `pptx2html-core`'s in-slide click/timing JS is not wired into our navigation.
- Distribution is direct (`.dmg`, Developer ID notarized), not Mac App Store — this is what makes the Keynote AppleScript automation viable; do not add Mac App Store sandboxing entitlements.
- Timer is a simple count-up from zero starting at the first slide shown — no duration input, no countdown mode.
- **Rendering-strategy amendment (post-Task-1-spike, see `docs/superpowers/plans/2026-08-24-pptx2html-spike-findings.md`):** the Task 1 spike found `pptx2html-core` reliable for text/images/tables on real files, but embedded video always falls back to a static poster (codec-unsupported) and 0/26 real charts rendered as charts (inert placeholder). Compensating mechanism, built in Tasks 7-8: video is extracted and composited as a real `<video>` overlay positioned over `pptx2html-core`'s output using independently-parsed shape geometry; charts are redrawn from their underlying data via `charming` and composited the same way. GIF is not overlaid — it travels through `pptx2html-core`'s normal base64 image-embedding path, unconfirmed by the spike (no GIF fixture found) but structurally expected to work; verify this specifically in Task 17's manual QA pass before relying on it. Click-to-reveal animation (already out of scope per this file's earlier constraint) and silent loss of slide-master/layout background images (spike-confirmed, no diagnostic raised by the library) remain undiagnosed, accepted v1 limitations — no detection mechanism is built for the latter.

---

## Task 1: Spike — validate `pptx2html-core` against real presentations

This task produces a decision, not product code. It must complete (with a "go" decision) before Task 6 starts, per the spec's testing section: `pptx2html-core` is a small, freshly-built library (~4 GitHub stars as of this writing) and it is the entire rendering strategy for PPTX — if it can't handle real-world files, the strategy needs to be revisited before more code is built around it.

**Files:**
- Create: `spike/pptx2html-spike/Cargo.toml`
- Create: `spike/pptx2html-spike/src/main.rs`
- Create: `spike/pptx2html-spike/fixtures/` (real `.pptx` files gathered for this spike — not committed if large; see Step 3)
- Create: `docs/superpowers/plans/2026-08-24-pptx2html-spike-findings.md`

**Interfaces:**
- Produces: a written go/no-go decision that Task 6 depends on. No Rust types are produced for later tasks.

- [ ] **Step 1: Scaffold the spike binary**

```toml
# spike/pptx2html-spike/Cargo.toml
[package]
name = "pptx2html-spike"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
pptx2html-core = { git = "https://github.com/kim62210/pptx2html-turbo", tag = "v2.0.1" }
```

```rust
// spike/pptx2html-spike/src/main.rs
use pptx2html_core::{convert_file_with_metadata, get_info};
use std::path::PathBuf;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: pptx2html-spike <fixtures-dir>");
    let mut failures = Vec::new();

    for entry in std::fs::read_dir(&dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("pptx") {
            continue;
        }

        match get_info(&path) {
            Ok(info) => println!(
                "{}: {} slides, {}x{}",
                path.display(),
                info.slide_count,
                info.width_px,
                info.height_px
            ),
            Err(e) => {
                println!("{}: get_info FAILED: {e}", path.display());
                failures.push(path.clone());
                continue;
            }
        }

        match convert_file_with_metadata(&path) {
            Ok(result) => {
                let out = PathBuf::from(&dir).join(format!(
                    "{}.html",
                    path.file_stem().unwrap().to_string_lossy()
                ));
                std::fs::write(&out, &result.html).expect("write html");
                println!(
                    "  -> {} ({} bytes), {} diagnostics, {} unresolved elements",
                    out.display(),
                    result.html.len(),
                    result.diagnostics().len(),
                    result.unresolved_elements.len()
                );
            }
            Err(e) => {
                println!("{}: convert FAILED: {e}", path.display());
                failures.push(path);
            }
        }
    }

    if !failures.is_empty() {
        eprintln!("\n{} file(s) failed:", failures.len());
        for f in &failures {
            eprintln!("  {}", f.display());
        }
        std::process::exit(1);
    }
}
```

- [ ] **Step 2: Gather 5-10 real `.pptx` files**

Collect real-world presentations into `spike/pptx2html-spike/fixtures/`: at least one export from PowerPoint, one from Google Slides ("Download as .pptx"), and one from Canva, and make sure at least two of them contain a GIF, an embedded video, and slide transitions respectively. Use your own past conference talks if you have `.pptx` copies, or export a couple of throwaway Google Slides decks with a GIF and a video pasted in.

- [ ] **Step 3: Run the spike and open each generated HTML file in a real browser**

Run: `cd spike/pptx2html-spike && cargo run --release -- fixtures/`

For every `<fixture>.html` produced, open it in Safari/Chrome and manually check: does the layout resemble the original slide, does the GIF animate, does the embedded video have a visible player, are diagnostics/unresolved-element counts reported by the tool actually matching visible glitches (missing shapes, wrong colors)? Also open the browser dev tools and inspect any slide that had a click-to-reveal bullet animation in the original file **before clicking anything** — note whether the bullet element is already visible or hidden (`opacity: 0`, `visibility: hidden`, `display: none`, or something else) in that pre-click state. Task 13 needs this: it force-reveals elements left hidden by an unclicked entrance animation, and the exact inline-style pattern it clears must match what you observe here.

- [ ] **Step 4: Write the findings doc and decide go/no-go**

```markdown
# pptx2html-core spike findings

Date: <fill in when run>

| File | Slides | Conversion result | Visual fidelity | GIF live? | Video playable? | Pre-click bullet state | Notes |
|------|--------|--------------------|------------------|-----------|------------------|------------------------|-------|
| ...  | ...    | OK / FAILED        | good/ok/bad      | yes/no    | yes/no           | visible / opacity:0 / display:none / visibility:hidden / n/a | ...   |

## Decision

<GO — pptx2html-core is sound enough to build on, proceed to Task 6.>
<or: NO-GO — <specific files/patterns that broke>, revisit rendering strategy before Task 6.>
```

Fill this in with real results from Step 3. Commit one small representative fixture (ideally under a few hundred KB, with a GIF in it) into `src-tauri/tests/fixtures/sample.pptx` — Task 6's integration test depends on it existing.

- [ ] **Step 5: Commit**

```bash
git add spike/ docs/superpowers/plans/2026-08-24-pptx2html-spike-findings.md src-tauri/tests/fixtures/sample.pptx
git commit -m "spike: validate pptx2html-core against real presentations"
```

If the decision is NO-GO, stop here and re-open the design spec instead of continuing to Task 2 — the rest of this plan assumes `pptx2html-core` works well enough on real files.

---

## Task 2: Project scaffolding

**Files:**
- Create: `src-tauri/Cargo.toml`
- Create: `src-tauri/tauri.conf.json`
- Create: `src-tauri/src/main.rs`
- Create: `src-tauri/build.rs`
- Create: `package.json`
- Create: `vite.config.ts`
- Create: `src/audience.html`
- Create: `src/speaker.html`
- Create: `vendor/pdfium/README.md`

**Interfaces:**
- Produces: a buildable, launchable two-window Tauri shell that later tasks fill in. No product types yet.

- [ ] **Step 1: Scaffold the Tauri v2 project**

Run: `npm create tauri-app@latest -- --manager npm --template vanilla-ts --yes` in the repo root, naming the app `presenter-kit`. This generates `src-tauri/`, `src/`, `package.json`, `vite.config.ts`, and a default `tauri.conf.json`.

- [ ] **Step 2: Add two windows to `tauri.conf.json`**

```json
{
  "app": {
    "windows": [
      {
        "label": "audience",
        "title": "Presenter Kit — Audience",
        "url": "audience.html",
        "visible": false,
        "decorations": false
      },
      {
        "label": "speaker",
        "title": "Presenter Kit — Speaker",
        "url": "speaker.html",
        "visible": false,
        "width": 1024,
        "height": 700
      }
    ]
  }
}
```

Both windows start hidden (`visible: false`) — Task 11 shows them once monitor roles are decided, instead of them flashing at their default position first.

- [ ] **Step 3: Create placeholder HTML for both windows**

```html
<!-- src/audience.html -->
<!doctype html>
<html>
  <head><meta charset="utf-8" /><title>Audience</title></head>
  <body style="margin:0;background:black;">
    <div id="stage"></div>
  </body>
</html>
```

```html
<!-- src/speaker.html -->
<!doctype html>
<html>
  <head><meta charset="utf-8" /><title>Speaker</title></head>
  <body>
    <div id="next-slide"></div>
    <div id="notes"></div>
    <div id="timer"></div>
    <div id="thumbnails"></div>
  </body>
</html>
```

- [ ] **Step 4: Vendor a dynamic Pdfium library for macOS**

`bblanchon/pdfium-binaries` (the only real source `pdfium-render`'s own README lists for native, i.e. non-WASM, platforms) does not publish a static `libpdfium.a` for macOS — every macOS release asset is a dynamic `libpdfium.dylib`. Static linking is not an option here without building Pdfium from source, which is out of scope. Download the dynamic `arm64`/`x86_64` macOS build from `https://github.com/bblanchon/pdfium-binaries/releases` (the `pdfium-mac-*` artifact) and place the extracted `lib/libpdfium.dylib` under `vendor/pdfium/<arch>/`. Document the exact release version used:

```markdown
<!-- vendor/pdfium/README.md -->
# Vendored Pdfium

Dynamic library from https://github.com/bblanchon/pdfium-binaries/releases,
release `<fill in exact tag used>`, artifacts `pdfium-mac-arm64.tgz` and
`pdfium-mac-x64.tgz`. This source only ships dynamic libraries for macOS —
there is no static `.a` build available — so Presenter Kit binds to Pdfium
at runtime rather than linking it at compile time. Extracted
`lib/libpdfium.dylib` into `arm64/` and `x64/` respectively. Re-vendor by
re-downloading the same release for both architectures if Pdfium needs to
be upgraded.
```

- [ ] **Step 5: Bundle the dylib as a Tauri resource and wire runtime binding**

```json
// src-tauri/tauri.conf.json (add)
{
  "bundle": {
    "resources": ["../vendor/pdfium/**/*.dylib"]
  }
}
```

This copies both architectures' dylibs into the packaged `.app`'s
`Contents/Resources/vendor/pdfium/<arch>/libpdfium.dylib` at build time —
`pdfium-render` needs no build-time linking at all now, so `build.rs` stays
whatever the scaffold generated (no custom link-search logic needed).

```toml
# src-tauri/Cargo.toml (relevant excerpt — no `static` feature; this is
# dynamic runtime binding)
[dependencies]
tauri = { version = "2", features = [] }
pdfium-render = { version = "0.9" }
```

The actual `Pdfium::bind_to_library(...)` call comes in Task 4, where
`render_pdf` is implemented — that function tries, in order: the dylib next
to the running executable (the packaged `.app`'s `Contents/Resources/`,
matching the `bundle.resources` layout above), the vendored dylib at a path
relative to this crate (for `cargo test`/`cargo run` during development,
where there is no `.app` bundle yet), then a system-installed Pdfium as a
last resort. Nothing in this task calls Pdfium yet — Step 6 below only
confirms the app launches with the resource bundled, not that binding
succeeds; that's proven for real in Task 4.

- [ ] **Step 6: Verify the app builds and launches with two empty windows**

Run: `npm install && npm run tauri dev`
Expected: the dev build compiles and the app launches without crashing, even though both windows stay hidden (nothing calls `.show()` yet). This does not yet prove Pdfium binding works — no code calls into `pdfium-render` until Task 4. Confirm the vendored dylib is actually present at `vendor/pdfium/<arch>/libpdfium.dylib` for the architecture you're building on (`uname -m`), since that's what Task 4 will need to find.

- [ ] **Step 7: Commit**

```bash
git add src-tauri package.json vite.config.ts src vendor
git commit -m "chore: scaffold Tauri v2 project, bundle dynamic Pdfium as a resource"
```

---

## Task 3: Pipeline error type and format detection

**Files:**
- Create: `src-tauri/src/pipeline/mod.rs`
- Test: `src-tauri/src/pipeline/mod.rs` (inline `#[cfg(test)]` module)
- Modify: `src-tauri/src/lib.rs:1` (add `mod pipeline;`) — Tauri v2's scaffold puts app setup (`mod` declarations, `tauri::Builder`, `.invoke_handler()`, `.setup()`) in `lib.rs`; `main.rs` is a thin wrapper calling `presenter_kit_lib::run()` and is never touched by this plan again.

**Interfaces:**
- Produces: `pub enum Format { Pdf, Pptx, Key }`, `pub enum PipelineError { UnsupportedExtension(String), KeynoteNotInstalled, KeynoteExportFailed(String), PptxConversionFailed(String), PdfRenderingFailed(String), Io(std::io::Error) }`, `pub fn detect_format(path: &std::path::Path) -> Result<Format, PipelineError>`.

- [ ] **Step 1: Write the failing tests**

```rust
// src-tauri/src/pipeline/mod.rs
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Pptx,
    Key,
}

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("unsupported file extension: {0}")]
    UnsupportedExtension(String),
    #[error("Keynote is not installed at /Applications/Keynote.app")]
    KeynoteNotInstalled,
    #[error("Keynote export failed: {0}")]
    KeynoteExportFailed(String),
    #[error("pptx conversion failed: {0}")]
    PptxConversionFailed(String),
    #[error("pdf rendering failed: {0}")]
    PdfRenderingFailed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn detect_format(_path: &Path) -> Result<Format, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_pdf() {
        assert_eq!(detect_format(Path::new("talk.pdf")).unwrap(), Format::Pdf);
    }

    #[test]
    fn detects_pptx_and_pptm() {
        assert_eq!(detect_format(Path::new("talk.pptx")).unwrap(), Format::Pptx);
        assert_eq!(detect_format(Path::new("talk.pptm")).unwrap(), Format::Pptx);
    }

    #[test]
    fn detects_key() {
        assert_eq!(detect_format(Path::new("talk.key")).unwrap(), Format::Key);
    }

    #[test]
    fn is_case_insensitive() {
        assert_eq!(detect_format(Path::new("talk.PDF")).unwrap(), Format::Pdf);
    }

    #[test]
    fn rejects_odp_explicitly() {
        let err = detect_format(Path::new("talk.odp")).unwrap_err();
        assert!(matches!(err, PipelineError::UnsupportedExtension(ext) if ext == "odp"));
    }

    #[test]
    fn rejects_missing_extension() {
        assert!(detect_format(Path::new("talk")).is_err());
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd src-tauri && cargo test pipeline::tests -- --nocapture`
Expected: all 6 tests FAIL (compiles, but `unimplemented!()` panics).

- [ ] **Step 3: Implement `detect_format`**

```rust
pub fn detect_format(path: &Path) -> Result<Format, PipelineError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    match ext.as_str() {
        "pdf" => Ok(Format::Pdf),
        "pptx" | "pptm" => Ok(Format::Pptx),
        "key" => Ok(Format::Key),
        other => Err(PipelineError::UnsupportedExtension(other.to_string())),
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::tests`
Expected: all 6 tests PASS.

- [ ] **Step 5: Add `thiserror` dependency and wire the module**

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
thiserror = "1"
```

```rust
// src-tauri/src/lib.rs (add near the top)
mod pipeline;
```

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/lib.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: add pipeline error type and format detection"
```

---

## Task 4: PDF rendering and notes-export heuristic

**Files:**
- Create: `src-tauri/src/deck.rs`
- Create: `src-tauri/src/pipeline/pdf.rs`
- Test: `src-tauri/src/pipeline/pdf.rs` (inline)
- Modify: `src-tauri/src/lib.rs` (add `mod deck;`) — see Task 3's note on why `lib.rs`, not `main.rs`.
- Modify: `src-tauri/Cargo.toml` (add `image`, dev-dependency `printpdf`)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3).
- Produces: `pub enum SlideContent { Image { base64_png: String }, Html { markup: String } }`, `pub struct Overlay { pub x_px: f32, pub y_px: f32, pub width_px: f32, pub height_px: f32, pub content: OverlayContent }`, `pub enum OverlayContent { Video { mime: String, base64_data: String }, Chart { base64_png: String } }`, `pub struct Slide { pub content: SlideContent, pub notes: Option<String>, pub is_probably_notes_export: bool, pub overlays: Vec<Overlay> }`, `pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError>`, `pub fn is_portrait(width_pts: f32, height_pts: f32) -> bool`.

- [ ] **Step 1: Define the shared `Slide`/`SlideContent`/`Overlay` types**

```rust
// src-tauri/src/deck.rs
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum SlideContent {
    Image { base64_png: String },
    Html { markup: String },
}

/// A real piece of content (video or a redrawn chart) composited on top of
/// a Html slide's static layout, at the pixel position/size its source
/// shape occupied in the original pptx. Always empty for `SlideContent::Image`
/// slides (PDF has no shape geometry to overlay against). Populated by
/// Tasks 7 (video) and 8 (charts) — this task only defines the type and
/// leaves every PDF slide's `overlays` empty.
#[derive(Debug, Clone, Serialize)]
pub struct Overlay {
    pub x_px: f32,
    pub y_px: f32,
    pub width_px: f32,
    pub height_px: f32,
    pub content: OverlayContent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum OverlayContent {
    Video { mime: String, base64_data: String },
    Chart { base64_png: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct Slide {
    pub content: SlideContent,
    pub notes: Option<String>,
    pub is_probably_notes_export: bool,
    pub overlays: Vec<Overlay>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Deck {
    pub slides: Vec<Slide>,
}
```

```rust
// src-tauri/src/lib.rs (add)
mod deck;
```

- [ ] **Step 2: Write the failing test for the portrait heuristic**

```rust
// src-tauri/src/pipeline/pdf.rs
use crate::deck::{Slide, SlideContent};
use crate::pipeline::PipelineError;
use std::path::Path;

/// Notes-page PDF exports are portrait; ordinary slide decks are landscape.
/// ponytail: aspect-ratio heuristic, not a content-based detector — upgrade
/// to inspecting text-layer position if false positives show up in practice.
pub fn is_portrait(width_pts: f32, height_pts: f32) -> bool {
    height_pts > width_pts
}

pub fn render_pdf(_path: &Path) -> Result<Vec<Slide>, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widescreen_16_9_is_landscape() {
        assert!(!is_portrait(960.0, 540.0));
    }

    #[test]
    fn us_letter_is_portrait() {
        assert!(is_portrait(612.0, 792.0));
    }

    #[test]
    fn square_page_is_not_portrait() {
        assert!(!is_portrait(500.0, 500.0));
    }
}
```

- [ ] **Step 3: Run tests to verify they fail on the missing pieces**

Run: `cd src-tauri && cargo test pipeline::pdf::tests`
Expected: the three heuristic tests PASS already (pure function), confirming `is_portrait` needs no further work. `render_pdf` has no test yet — that's added next with a generated fixture.

- [ ] **Step 4: Add a dev-dependency for generating test PDFs and write the `render_pdf` test**

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
image = { version = "0.25", default-features = false, features = ["png"] }

[dev-dependencies]
printpdf = "0.7"
```

```rust
// src-tauri/src/pipeline/pdf.rs (append to tests module)
use printpdf::{Mm, PdfDocument};

fn write_test_pdf(path: &Path, pages: &[(f32, f32)]) {
    let (doc, page1, layer1) = PdfDocument::new(
        "test",
        Mm(pages[0].0 * 0.352_778),
        Mm(pages[0].1 * 0.352_778),
        "layer1",
    );
    let _ = (page1, layer1);
    for (i, (w, h)) in pages.iter().enumerate().skip(1) {
        doc.add_page(Mm(w * 0.352_778), Mm(h * 0.352_778), format!("layer{i}"));
    }
    doc.save(&mut std::io::BufWriter::new(std::fs::File::create(path).unwrap()))
        .unwrap();
}

#[test]
fn render_pdf_returns_one_slide_per_page_with_correct_orientation_flag() {
    let dir = std::env::temp_dir().join(format!("presenter-kit-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pdf_path = dir.join("two-page.pdf");
    write_test_pdf(&pdf_path, &[(960.0, 540.0), (612.0, 792.0)]);

    let slides = render_pdf(&pdf_path).expect("render_pdf should succeed");

    assert_eq!(slides.len(), 2);
    assert!(!slides[0].is_probably_notes_export, "landscape page flagged as notes export");
    assert!(slides[1].is_probably_notes_export, "portrait page not flagged as notes export");
    for slide in &slides {
        assert!(slide.notes.is_none(), "PDF slides never carry structured notes");
        match &slide.content {
            SlideContent::Image { base64_png } => assert!(!base64_png.is_empty()),
            SlideContent::Html { .. } => panic!("PDF slides must render as Image, not Html"),
        }
    }

    std::fs::remove_dir_all(&dir).ok();
}
```

- [ ] **Step 5: Run the new test to verify it fails**

Run: `cd src-tauri && cargo test pipeline::pdf::tests::render_pdf_returns_one_slide`
Expected: FAIL — `render_pdf` still `unimplemented!()`.

- [ ] **Step 6: Implement `render_pdf`**

`vendor/pdfium/<arch>/libpdfium.dylib` (Task 2) has no static build available on macOS, so this binds to the dylib at runtime instead of linking at compile time — see Task 2 Step 5. Three locations are tried in order: next to the running executable's `Resources/` folder (the packaged `.app`, matching the `bundle.resources` layout from Task 2), the vendored dylib relative to this crate (so `cargo test`/`cargo run` during development work without a `.app` bundle), then a system-installed Pdfium as a last resort.

`pdfium-render` binds Pdfium into a process-wide global exactly once — a second `bind_to_library`/`bind_to_system_library`/`Pdfium::new` call in the same process fails, even against the same library. Since this app opens more than one file per run (any real usage — switching decks, reopening a file), `render_pdf` must bind once and reuse the same `Pdfium` for every call, not re-bind per call.

```rust
use base64::{engine::general_purpose::STANDARD, Engine};
use pdfium_render::prelude::*;
use std::sync::OnceLock;

fn pdfium_arch_dir() -> &'static str {
    if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }
}

fn bind_pdfium() -> Result<Pdfium, PipelineError> {
    let arch_dir = pdfium_arch_dir();

    // Packaged .app: executable sits at Contents/MacOS/<exe>, resources at
    // Contents/Resources/vendor/pdfium/<arch>/ (see Task 2's bundle.resources).
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(macos_dir) = exe_path.parent() {
            let resources_dir = macos_dir.join("../Resources/vendor/pdfium").join(arch_dir);
            if let Ok(bindings) = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(resources_dir.to_string_lossy().as_ref())) {
                return Ok(Pdfium::new(bindings));
            }
        }
    }

    // Development / `cargo test`: no .app bundle yet, use the vendored dylib
    // directly relative to this crate (src-tauri/../vendor/pdfium/<arch>).
    let dev_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor/pdfium").join(arch_dir);
    if let Ok(bindings) = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(dev_dir.to_string_lossy().as_ref())) {
        return Ok(Pdfium::new(bindings));
    }

    // Last resort: a system-installed Pdfium, if one happens to exist.
    Pdfium::bind_to_system_library()
        .map(Pdfium::new)
        .map_err(|e| PipelineError::PdfRenderingFailed(format!("no Pdfium library found: {e}")))
}

/// Binds Pdfium at most once per process (see the note above) and returns a
/// shared reference to it for every subsequent call. Uses `get_or_init`
/// rather than a check-then-set pattern: two first-time callers racing on a
/// plain `get()`/`set()` can both observe `None` and both enter Pdfium's FFI
/// init concurrently, which segfaults rather than erroring — `get_or_init`
/// serializes concurrent first callers so only one ever runs the closure.
/// `bind_pdfium()` is fallible, and `OnceLock`'s value type isn't, so the
/// slot holds a `Result` (stringifying the error, since `PipelineError`
/// isn't `Clone`) and the caller re-wraps it on the way out.
fn pdfium_instance() -> Result<&'static Pdfium, PipelineError> {
    static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

    PDFIUM
        .get_or_init(|| bind_pdfium().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| PipelineError::PdfRenderingFailed(e.clone()))
}

pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let pdfium = pdfium_instance()?;

    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

    let render_config = PdfRenderConfig::new()
        .set_target_width(1920)
        .set_maximum_height(1920);

    let mut slides = Vec::new();
    for page in document.pages().iter() {
        let is_portrait = is_portrait(page.width().value, page.height().value);

        let bitmap = page
            .render_with_config(&render_config)
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;
        let image = bitmap
            .as_image()
            .map_err(|_| PipelineError::PdfRenderingFailed("bitmap-to-image failed".into()))?;

        let mut png_bytes = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

        slides.push(Slide {
            content: SlideContent::Image { base64_png: STANDARD.encode(png_bytes) },
            notes: None,
            is_probably_notes_export: is_portrait,
            overlays: Vec::new(),
        });
    }

    Ok(slides)
}
```

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
base64 = "0.22"
```

- [ ] **Step 7: Wire the module into the pipeline tree**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod pdf;
```

Without this, `cargo test pipeline::pdf::tests` in the next step would fail to find the module — `pdf.rs` existing as a file next to `mod.rs` does not put it in the crate's module tree by itself.

- [ ] **Step 8: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::pdf::tests`
Expected: all tests PASS.

- [ ] **Step 9: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/deck.rs src-tauri/src/pipeline/pdf.rs src-tauri/src/lib.rs
git commit -m "feat: render PDF pages to slides via runtime-bound Pdfium, flag notes-export pages"
```

---

## Task 5: Notes extraction from PPTX

**Files:**
- Create: `src-tauri/src/pipeline/notes.rs`
- Test: `src-tauri/src/pipeline/notes.rs` (inline)
- Modify: `src-tauri/Cargo.toml` (add `zip`, `quick-xml`)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3).
- Produces: `pub fn extract_notes(path: &Path) -> Result<Vec<Option<String>>, PipelineError>` — index `i` is the notes text (if any) for slide `i` (0-based, matching slide order in `ppt/presentation.xml`'s slide list).

- [ ] **Step 1: Write the failing test with a synthetic in-memory pptx fixture**

```rust
// src-tauri/src/pipeline/notes.rs
use crate::pipeline::PipelineError;
use std::path::Path;

pub fn extract_notes(_path: &Path) -> Result<Vec<Option<String>>, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;

    /// Builds a minimal two-slide pptx with notes only on slide 2, using just
    /// enough OOXML structure for `extract_notes` to find the relationship
    /// chain: presentation.xml -> slideN.xml -> _rels -> notesSlideN.xml.
    fn write_test_pptx(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst>
        </p:presentation>"#).unwrap();

        zip.start_file("ppt/_rels/presentation.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();

        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide2.xml", opts).unwrap();
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();

        zip.start_file("ppt/slides/_rels/slide2.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide2.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/notesSlides/notesSlide2.xml", opts).unwrap();
        zip.write_all(br#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <p:cSld><p:spTree><p:sp><p:txBody>
                <a:p><a:r><a:t>Remember to mention the </a:t></a:r><a:r><a:t>benchmark numbers.</a:t></a:r></a:p>
            </p:txBody></p:sp></p:spTree></p:cSld>
        </p:notes>"#).unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn extracts_notes_only_for_slides_that_have_them() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-notes-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx(&path);

        let notes = extract_notes(&path).expect("extract_notes should succeed");

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0], None);
        assert_eq!(
            notes[1].as_deref(),
            Some("Remember to mention the benchmark numbers.")
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd src-tauri && cargo test pipeline::notes::tests`
Expected: FAIL (`unimplemented!()`), plus compile errors until `zip`/`quick-xml` are added — do Step 3 first if `cargo test` won't even compile.

- [ ] **Step 3: Add dependencies**

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
zip = "2"
quick-xml = "0.36"
```

- [ ] **Step 4: Implement `extract_notes`**

```rust
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Read;

fn read_zip_entry(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    Some(buf)
}

/// Returns slide relationship IDs in presentation order, e.g. ["rId1", "rId2"].
fn slide_rel_ids(presentation_xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(presentation_xml);
    reader.config_mut().trim_text(true);
    let mut ids = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"p:sldId" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:id" {
                        ids.push(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    ids
}

/// Maps a relationship ID (e.g. "rId1") to its Target path, from a `.rels` file.
fn rel_target(rels_xml: &str, rel_id: &str) -> Option<String> {
    let mut reader = Reader::from_str(rels_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"Relationship" => {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"Id" => id = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        b"Target" => target = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        _ => {}
                    }
                }
                if id.as_deref() == Some(rel_id) {
                    return target;
                }
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

fn notes_slide_path(rels_xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(rels_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"Relationship" => {
                let mut is_notes = false;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"Type" if attr.value.ends_with(b"notesSlide") => is_notes = true,
                        b"Target" => target = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        _ => {}
                    }
                }
                if is_notes {
                    return target;
                }
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

fn extract_text_runs(notes_xml: &str) -> String {
    // No trim_text(true) here, unlike the other readers in this file: it
    // would also trim whitespace inside each <a:t> run's own text, dropping
    // the space between concatenated runs (e.g. "Remember to mention the "
    // + "benchmark numbers." merging into one word without the space).
    let mut reader = Reader::from_str(notes_xml);
    let mut text = String::new();
    let mut in_run_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"a:t" => in_run_text = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"a:t" => in_run_text = false,
            Ok(Event::Text(t)) if in_run_text => {
                text.push_str(&t.unescape().unwrap_or_default());
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    text
}

pub fn extract_notes(path: &Path) -> Result<Vec<Option<String>>, PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PipelineError::PptxConversionFailed(format!("not a valid pptx zip: {e}")))?;

    let presentation_xml = read_zip_entry(&mut archive, "ppt/presentation.xml")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing ppt/presentation.xml".into()))?;
    let presentation_rels = read_zip_entry(&mut archive, "ppt/_rels/presentation.xml.rels")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing presentation.xml.rels".into()))?;

    let mut notes = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let slide_target = match rel_target(&presentation_rels, &rel_id) {
            Some(t) => t,
            None => { notes.push(None); continue; }
        };
        // slide_target looks like "slides/slide1.xml"; its rels file sits next to it.
        let slide_file_name = slide_target.rsplit('/').next().unwrap_or(&slide_target);
        let slide_rels_path = format!("ppt/slides/_rels/{slide_file_name}.rels");

        let slide_rels = match read_zip_entry(&mut archive, &slide_rels_path) {
            Some(x) => x,
            None => { notes.push(None); continue; }
        };

        let notes_target = match notes_slide_path(&slide_rels) {
            Some(t) => t,
            None => { notes.push(None); continue; }
        };
        // notes_target looks like "../notesSlides/notesSlide1.xml", relative to ppt/slides/.
        let notes_path = format!(
            "ppt/notesSlides/{}",
            notes_target.rsplit('/').next().unwrap_or(&notes_target)
        );

        match read_zip_entry(&mut archive, &notes_path) {
            Some(xml) => {
                let text = extract_text_runs(&xml);
                notes.push(if text.trim().is_empty() { None } else { Some(text) });
            }
            None => notes.push(None),
        }
    }

    Ok(notes)
}
```

- [ ] **Step 5: Wire the module into the pipeline tree**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod notes;
```

Without this, `cargo test pipeline::notes::tests` in the next step would fail to find the module.

- [ ] **Step 6: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::notes::tests`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/pipeline/mod.rs src-tauri/src/pipeline/notes.rs
git commit -m "feat: extract speaker notes from pptx notesSlide XML"
```

---

## Task 6: PPTX slide rendering via `pptx2html-core`

Depends on Task 1's GO decision and its committed `src-tauri/tests/fixtures/sample.pptx`.

**Files:**
- Create: `src-tauri/src/pipeline/pptx.rs`
- Test: `src-tauri/src/pipeline/pptx.rs` (inline, using `tests/fixtures/sample.pptx`)
- Modify: `src-tauri/Cargo.toml` (add `pptx2html-core` git dependency)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3), `deck::{Slide, SlideContent}` (Task 4), `notes::extract_notes` (Task 5).
- Produces: `pub fn render_pptx(path: &Path) -> Result<Vec<Slide>, PipelineError>`.

- [ ] **Step 1: Add the dependency**

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
pptx2html-core = { git = "https://github.com/kim62210/pptx2html-turbo", tag = "v2.0.1" }
```

- [ ] **Step 2: Write the failing integration test against the committed fixture**

```rust
// src-tauri/src/pipeline/pptx.rs
use crate::deck::{Slide, SlideContent};
use crate::pipeline::notes::extract_notes;
use crate::pipeline::PipelineError;
use pptx2html_core::{convert_file_with_options_metadata, get_info, ConversionOptions};
use std::path::Path;

pub fn render_pptx(_path: &Path) -> Result<Vec<Slide>, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pptx")
    }

    #[test]
    fn renders_one_slide_per_pptx_slide_with_non_empty_html() {
        let slides = render_pptx(&fixture_path()).expect("render_pptx should succeed");

        assert!(!slides.is_empty(), "expected at least one slide from sample.pptx");
        for slide in &slides {
            match &slide.content {
                SlideContent::Html { markup } => assert!(
                    !markup.trim().is_empty(),
                    "slide HTML must not be empty"
                ),
                SlideContent::Image { .. } => panic!("pptx slides must render as Html, not Image"),
            }
            assert!(!slide.is_probably_notes_export, "pptx slides are never flagged as notes-export");
        }
    }
}
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `cd src-tauri && cargo test pipeline::pptx::tests`
Expected: FAIL (`unimplemented!()`).

- [ ] **Step 4: Implement `render_pptx`**

```rust
pub fn render_pptx(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let info = get_info(path)
        .map_err(|e| PipelineError::PptxConversionFailed(e.to_string()))?;
    let notes = extract_notes(path).unwrap_or_else(|_| vec![None; info.slide_count as usize]);

    let mut slides = Vec::with_capacity(info.slide_count as usize);
    for i in 0..info.slide_count as usize {
        // pptx2html-core's slide_indices is 1-based, not 0-based — confirmed
        // against the resolved crate source. Passing `i` here would silently
        // skip slide 1 of every deck and never request the real last slide.
        let opts = ConversionOptions {
            slide_indices: Some(vec![i + 1]),
            ..Default::default()
        };
        let result = convert_file_with_options_metadata(path, &opts)
            .map_err(|e| PipelineError::PptxConversionFailed(format!("slide {i}: {e}")))?;

        slides.push(Slide {
            content: SlideContent::Html { markup: result.html },
            notes: notes.get(i).cloned().flatten(),
            is_probably_notes_export: false,
            // Tasks 7 and 8 extend this function to populate real overlays
            // (video, then charts) for slides whose shapes need one; this
            // task leaves every slide's overlays empty.
            overlays: Vec::new(),
        });
    }

    Ok(slides)
}
```

- [ ] **Step 5: Wire the module and run tests to verify they pass**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod pptx;
```

Run: `cd src-tauri && cargo test pipeline::pptx::tests`
Expected: PASS. If it fails because `slide_indices` renders relative to full-deck layout differently than expected, inspect the actual HTML output first — do not change the assertion to hide a real fidelity problem; that's exactly the kind of thing the Task 1 spike should already have surfaced.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/pipeline/pptx.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: render pptx slides to per-slide HTML via pptx2html-core"
```

---

## Task 7: Video shape overlay extraction

Compensates for a Task 1 spike finding: `pptx2html-core` never renders embedded video as a playable element — it always falls back to a static poster image (confirmed codec-unsupported on the one video fixture tested, and reasoned to generalize since mp4/h.264 is the standard export format for embedded video in real PowerPoint files). This task extracts the real video file and its on-slide position directly from the pptx package, independent of `pptx2html-core`, so Task 13's renderer can composite a real `<video>` element on top of the static layout.

**Files:**
- Create: `src-tauri/src/pipeline/video_overlay.rs`
- Test: `src-tauri/src/pipeline/video_overlay.rs` (inline, synthetic pptx fixture — same technique as Task 5)
- Modify: `src-tauri/src/pipeline/pptx.rs` (call this module from `render_pptx`)
- Modify: `src-tauri/src/pipeline/mod.rs` (add `pub mod video_overlay;`)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3), `deck::{Overlay, OverlayContent}` (Task 4).
- Produces: `pub fn extract_video_overlays(path: &Path) -> Result<Vec<Vec<Overlay>>, PipelineError>` — index `i` is the list of video overlays (usually 0 or 1) for slide `i`, in the same slide order `notes::extract_notes` and `render_pptx` already use.

- [ ] **Step 1: Write the failing test with a synthetic pptx fixture containing a positioned video shape**

```rust
// src-tauri/src/pipeline/video_overlay.rs
use crate::deck::{Overlay, OverlayContent};
use crate::pipeline::PipelineError;
use std::path::Path;

pub fn extract_video_overlays(_path: &Path) -> Result<Vec<Vec<Overlay>>, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;

    /// A minimal two-slide pptx: slide 1 has no media, slide 2 has one
    /// `<p:pic>` shape whose `<a:videoFile r:link="rId2">` points at a
    /// relationship resolving to `../media/media1.mp4`, positioned at
    /// EMU (914400, 457200) with size (3657600, 2057400) — i.e. 1in, 0.5in
    /// offset, 4in x 2.25in size. The deck's `<p:sldSz>` is 9144000 x
    /// 5143500 EMU (standard 16:9 slide), and `get_info`-equivalent px
    /// canvas size used for the EMU->px scale is fixed at 960x540 for this
    /// test (px_per_emu = 960 / 9144000).
    fn write_test_pptx(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
        </p:presentation>"#).unwrap();

        zip.start_file("ppt/_rels/presentation.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();
        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide2.xml", opts).unwrap();
        zip.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:cSld><p:spTree>
                <p:pic>
                    <p:nvPicPr><p:nvPr><a:videoFile r:link="rId2"/></p:nvPr></p:nvPicPr>
                    <p:spPr><a:xfrm><a:off x="914400" y="457200"/><a:ext cx="3657600" cy="2057400"/></a:xfrm></p:spPr>
                </p:pic>
            </p:spTree></p:cSld>
        </p:sld>"#).unwrap();

        zip.start_file("ppt/slides/_rels/slide2.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/video" Target="../media/media1.mp4"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/media/media1.mp4", opts).unwrap();
        zip.write_all(b"fake-mp4-bytes-for-test").unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn places_a_video_overlay_only_on_the_slide_that_has_one() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-video-overlay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx(&path);

        let overlays = extract_video_overlays(&path).expect("extract_video_overlays should succeed");

        assert_eq!(overlays.len(), 2);
        assert!(overlays[0].is_empty(), "slide 1 has no media, expected no overlays");
        assert_eq!(overlays[1].len(), 1, "slide 2 has exactly one video shape");

        let overlay = &overlays[1];
        match &overlay[0].content {
            OverlayContent::Video { mime, base64_data } => {
                assert_eq!(mime, "video/mp4");
                let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, base64_data).unwrap();
                assert_eq!(decoded, b"fake-mp4-bytes-for-test");
            }
            OverlayContent::Chart { .. } => panic!("expected a Video overlay, got Chart"),
        }

        // EMU (914400, 457200) at scale 960/9144000 px-per-emu -> (96.0, 48.0);
        // EMU size (3657600, 2057400) at the same scale -> (384.0, 216.0).
        assert!((overlay[0].x_px - 96.0).abs() < 0.01, "x_px was {}", overlay[0].x_px);
        assert!((overlay[0].y_px - 48.0).abs() < 0.01, "y_px was {}", overlay[0].y_px);
        assert!((overlay[0].width_px - 384.0).abs() < 0.01, "width_px was {}", overlay[0].width_px);
        assert!((overlay[0].height_px - 216.0).abs() < 0.01, "height_px was {}", overlay[0].height_px);

        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd src-tauri && cargo test pipeline::video_overlay::tests`
Expected: FAIL (`unimplemented!()`).

- [ ] **Step 3: Implement `extract_video_overlays`**

The EMU-to-pixel conversion uses the deck's canvas size in both units: `<p:sldSz cx=".." cy="..">` (EMU, from `ppt/presentation.xml`) is the same slide `pptx2html-core`'s `get_info()` reports as `width_px`/`height_px` — dividing gives the exact px-per-EMU scale `pptx2html-core` itself used, so the overlay lines up with its output without guessing at a conversion constant.

```rust
use crate::pipeline::PipelineError;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Read;
use std::path::Path;

pub(crate) fn read_zip_entry(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf).ok()?;
    Some(buf)
}

pub(crate) fn read_zip_entry_string(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    read_zip_entry(archive, name).and_then(|bytes| String::from_utf8(bytes).ok())
}

/// Reuses the same relationship-chasing shape as `notes::slide_rel_ids` /
/// `notes::rel_target` (Task 5) — duplicated here rather than shared because
/// the two modules read different attributes off the same generic
/// `<Relationship>` element shape, and sharing would need a more general
/// parser than either module needs on its own. `pub(crate)` (not private):
/// Task 8's `chart_overlay.rs` reuses this and the three functions below
/// instead of duplicating them a third time.
pub(crate) fn slide_rel_ids(presentation_xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(presentation_xml);
    reader.config_mut().trim_text(true);
    let mut ids = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"p:sldId" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:id" {
                        ids.push(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    ids
}

pub(crate) fn rel_target(rels_xml: &str, rel_id: &str) -> Option<String> {
    let mut reader = Reader::from_str(rels_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"Relationship" => {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"Id" => id = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        b"Target" => target = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        _ => {}
                    }
                }
                if id.as_deref() == Some(rel_id) {
                    return target;
                }
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

pub(crate) fn slide_size_emu(presentation_xml: &str) -> Option<(f32, f32)> {
    let mut reader = Reader::from_str(presentation_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"p:sldSz" => {
                let mut cx = None;
                let mut cy = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"cx" => cx = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
                        b"cy" => cy = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
                        _ => {}
                    }
                }
                return Some((cx?, cy?));
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

struct VideoShape {
    rel_id: String,
    x_emu: f32,
    y_emu: f32,
    cx_emu: f32,
    cy_emu: f32,
}

/// Finds every `<p:pic>` shape in a slide's XML that references a video via
/// `<a:videoFile r:link="...">`, with its `<a:xfrm>` position/size.
fn video_shapes(slide_xml: &str) -> Vec<VideoShape> {
    let mut reader = Reader::from_str(slide_xml);
    reader.config_mut().trim_text(true);
    let mut shapes = Vec::new();
    let mut in_pic = false;
    let mut rel_id: Option<String> = None;
    let mut off: Option<(f32, f32)> = None;
    let mut ext: Option<(f32, f32)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"p:pic" => {
                in_pic = true;
                rel_id = None;
                off = None;
                ext = None;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"p:pic" => {
                if let (Some(rid), Some((x, y)), Some((cx, cy))) = (rel_id.take(), off, ext) {
                    shapes.push(VideoShape { rel_id: rid, x_emu: x, y_emu: y, cx_emu: cx, cy_emu: cy });
                }
                in_pic = false;
            }
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if in_pic && e.name().as_ref() == b"a:videoFile" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:link" {
                        rel_id = Some(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Empty(e)) if in_pic && e.name().as_ref() == b"a:off" => {
                off = read_xy(&e);
            }
            Ok(Event::Empty(e)) if in_pic && e.name().as_ref() == b"a:ext" => {
                ext = read_cxcy(&e);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    shapes
}

fn read_xy(e: &quick_xml::events::BytesStart) -> Option<(f32, f32)> {
    let mut x = None;
    let mut y = None;
    for attr in e.attributes().flatten() {
        match attr.key.as_ref() {
            b"x" => x = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            b"y" => y = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            _ => {}
        }
    }
    Some((x?, y?))
}

fn read_cxcy(e: &quick_xml::events::BytesStart) -> Option<(f32, f32)> {
    let mut cx = None;
    let mut cy = None;
    for attr in e.attributes().flatten() {
        match attr.key.as_ref() {
            b"cx" => cx = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            b"cy" => cy = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            _ => {}
        }
    }
    Some((cx?, cy?))
}

fn mime_for_extension(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// `canvas_width_px`/`canvas_height_px` are the deck's rendered size in
/// pixels — `pptx2html-core::get_info(path)` already computes these (Task 6
/// calls it in `render_pptx`), so the caller passes them in rather than this
/// function recomputing them a second way. Dividing by the EMU size from
/// `<p:sldSz>` gives the exact px-per-EMU scale `pptx2html-core` itself used.
pub fn extract_video_overlays(
    path: &Path,
    canvas_width_px: f32,
    canvas_height_px: f32,
) -> Result<Vec<Vec<Overlay>>, PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PipelineError::PptxConversionFailed(format!("not a valid pptx zip: {e}")))?;

    let presentation_xml = read_zip_entry_string(&mut archive, "ppt/presentation.xml")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing ppt/presentation.xml".into()))?;
    let presentation_rels = read_zip_entry_string(&mut archive, "ppt/_rels/presentation.xml.rels")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing presentation.xml.rels".into()))?;
    let (slide_w_emu, slide_h_emu) = slide_size_emu(&presentation_xml)
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing p:sldSz".into()))?;
    let px_per_emu_x = canvas_width_px / slide_w_emu;
    let px_per_emu_y = canvas_height_px / slide_h_emu;

    let mut all_overlays = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let slide_target = match rel_target(&presentation_rels, &rel_id) {
            Some(t) => t,
            None => { all_overlays.push(Vec::new()); continue; }
        };
        let slide_file_name = slide_target.rsplit('/').next().unwrap_or(&slide_target).to_string();
        let slide_path = format!("ppt/slides/{slide_file_name}");
        let slide_rels_path = format!("ppt/slides/_rels/{slide_file_name}.rels");

        let (Some(slide_xml), Some(slide_rels)) = (
            read_zip_entry_string(&mut archive, &slide_path),
            read_zip_entry_string(&mut archive, &slide_rels_path),
        ) else {
            all_overlays.push(Vec::new());
            continue;
        };

        let mut slide_overlays = Vec::new();
        for shape in video_shapes(&slide_xml) {
            let Some(media_target) = rel_target(&slide_rels, &shape.rel_id) else { continue };
            // media_target looks like "../media/media1.mp4", relative to ppt/slides/.
            let media_file_name = media_target.rsplit('/').next().unwrap_or(&media_target);
            let media_path = format!("ppt/media/{media_file_name}");
            let Some(media_bytes) = read_zip_entry(&mut archive, &media_path) else { continue };

            slide_overlays.push(Overlay {
                x_px: shape.x_emu * px_per_emu_x,
                y_px: shape.y_emu * px_per_emu_y,
                width_px: shape.cx_emu * px_per_emu_x,
                height_px: shape.cy_emu * px_per_emu_y,
                content: OverlayContent::Video {
                    mime: mime_for_extension(media_file_name).to_string(),
                    base64_data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &media_bytes),
                },
            });
        }
        all_overlays.push(slide_overlays);
    }

    Ok(all_overlays)
}
```

Update the test in Step 1 to call `extract_video_overlays(&path, 960.0, 540.0)` (matching the fixture's comment) instead of the one-argument call shown there — that test was written before this signature was finalized in this step.

- [ ] **Step 4: Wire the module and call it from `render_pptx`**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod video_overlay;
```

```rust
// src-tauri/src/pipeline/pptx.rs (modify render_pptx)
pub fn render_pptx(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let info = get_info(path)
        .map_err(|e| PipelineError::PptxConversionFailed(e.to_string()))?;
    let notes = extract_notes(path).unwrap_or_else(|_| vec![None; info.slide_count as usize]);
    let video_overlays = crate::pipeline::video_overlay::extract_video_overlays(
        path,
        info.width_px as f32,
        info.height_px as f32,
    )
    .unwrap_or_else(|_| vec![Vec::new(); info.slide_count as usize]);

    let mut slides = Vec::with_capacity(info.slide_count as usize);
    for i in 0..info.slide_count as usize {
        // pptx2html-core's slide_indices is 1-based, not 0-based — confirmed
        // against the resolved crate source. Passing `i` here would silently
        // skip slide 1 of every deck and never request the real last slide.
        let opts = ConversionOptions {
            slide_indices: Some(vec![i + 1]),
            ..Default::default()
        };
        let result = convert_file_with_options_metadata(path, &opts)
            .map_err(|e| PipelineError::PptxConversionFailed(format!("slide {i}: {e}")))?;

        slides.push(Slide {
            content: SlideContent::Html { markup: result.html },
            notes: notes.get(i).cloned().flatten(),
            is_probably_notes_export: false,
            overlays: video_overlays.get(i).cloned().unwrap_or_default(),
        });
    }

    Ok(slides)
}
```

A video-overlay extraction failure degrades to "no overlays for this file" (falls back to `pptx2html-core`'s own poster image) rather than failing the whole file open — video is an enhancement over the existing fallback, not a required feature.

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::video_overlay::tests pipeline::pptx::tests`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/pipeline/video_overlay.rs src-tauri/src/pipeline/pptx.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: composite embedded video as a real overlay instead of pptx2html-core's static poster"
```

---

## Task 8: Chart overlay rendering via `charming`

Compensates for the Task 1 spike's other confirmed gap: 0 of 26 real charts rendered as actual charts through `pptx2html-core` — every one became a generic inert placeholder icon. This task redraws the common chart types (bar, line, pie) from their own underlying data using `charming` (an actively-maintained Rust wrapper around Apache ECharts), and composites the result the same way Task 7 composites video — as a positioned `Overlay` on top of the static slide layout. Uncommon/complex chart types are explicitly out of scope for v1 and keep today's inert placeholder.

**Files:**
- Create: `src-tauri/src/pipeline/chart_overlay.rs`
- Test: `src-tauri/src/pipeline/chart_overlay.rs` (inline, synthetic pptx + chart XML fixture)
- Modify: `src-tauri/src/pipeline/pptx.rs` (call this module from `render_pptx`, merge with video overlays)
- Modify: `src-tauri/src/pipeline/mod.rs` (add `pub mod chart_overlay;`)
- Modify: `src-tauri/Cargo.toml` (add `charming`)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3), `deck::{Overlay, OverlayContent}` (Task 4).
- Produces: `pub fn extract_chart_overlays(path: &Path, canvas_width_px: f32, canvas_height_px: f32) -> Result<Vec<Vec<Overlay>>, PipelineError>` — same per-slide indexing convention as Task 7's `extract_video_overlays`.

- [ ] **Step 1: Add the dependency**

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
charming = { version = "0.6", features = ["ssr", "ssr-raster"] }
```

Run: `cd src-tauri && cargo add charming --dry-run` (or just build after adding) and check the installed version's actual docs at `https://docs.rs/charming` for the exact `Axis`/`AxisType`/`Bar`/`Line`/`Pie` builder method names — the crate is under active development and the exact chart-building calls in Step 3 below may need small adjustments to match the version that actually resolves. The shape of the code (parse chart data → build a `charming::Chart` → render to PNG bytes) stays the same regardless.

- [ ] **Step 2: Write the failing test for a single-series bar chart**

```rust
// src-tauri/src/pipeline/chart_overlay.rs
use crate::deck::{Overlay, OverlayContent};
use crate::pipeline::PipelineError;
use std::path::Path;

pub fn extract_chart_overlays(
    _path: &Path,
    _canvas_width_px: f32,
    _canvas_height_px: f32,
) -> Result<Vec<Vec<Overlay>>, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;

    /// One slide with a `<p:graphicFrame>` chart shape referencing
    /// `ppt/charts/chart1.xml`, a minimal single-series `c:barChart` with
    /// three categories. Position/size EMU and deck `<p:sldSz>` match
    /// Task 7's fixture exactly, so the same expected px values apply.
    fn write_test_pptx(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
        </p:presentation>"#).unwrap();

        zip.start_file("ppt/_rels/presentation.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
        zip.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <p:cSld><p:spTree>
                <p:graphicFrame>
                    <p:xfrm><a:off x="914400" y="457200"/><a:ext cx="3657600" cy="2057400"/></p:xfrm>
                    <a:graphic><a:graphicData><c:chart r:id="rId1"/></a:graphicData></a:graphic>
                </p:graphicFrame>
            </p:spTree></p:cSld>
        </p:sld>"#).unwrap();

        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/charts/chart1.xml", opts).unwrap();
        zip.write_all(br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart><c:plotArea><c:barChart><c:ser>
                <c:cat><c:strCache>
                    <c:pt idx="0"><c:v>Q1</c:v></c:pt>
                    <c:pt idx="1"><c:v>Q2</c:v></c:pt>
                    <c:pt idx="2"><c:v>Q3</c:v></c:pt>
                </c:strCache></c:cat>
                <c:val><c:numCache>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                    <c:pt idx="1"><c:v>25</c:v></c:pt>
                    <c:pt idx="2"><c:v>17</c:v></c:pt>
                </c:numCache></c:val>
            </c:ser></c:barChart></c:plotArea></c:chart>
        </c:chartSpace>"#).unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn renders_a_bar_chart_overlay_from_its_underlying_data() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-chart-overlay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx(&path);

        let overlays = extract_chart_overlays(&path, 960.0, 540.0).expect("extract_chart_overlays should succeed");

        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].len(), 1, "slide 1 has exactly one chart shape");
        match &overlays[0][0].content {
            OverlayContent::Chart { base64_png } => {
                let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, base64_png).unwrap();
                // A real PNG starts with this 8-byte signature.
                assert_eq!(&decoded[0..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
            }
            OverlayContent::Video { .. } => panic!("expected a Chart overlay, got Video"),
        }
        assert!((overlays[0][0].x_px - 96.0).abs() < 0.01);
        assert!((overlays[0][0].y_px - 48.0).abs() < 0.01);

        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `cd src-tauri && cargo test pipeline::chart_overlay::tests`
Expected: FAIL (`unimplemented!()`).

- [ ] **Step 4: Implement `extract_chart_overlays`**

This reuses four `pub(crate)` helpers Task 7 already defined in `video_overlay.rs` — `read_zip_entry`, `read_zip_entry_string`, `slide_rel_ids`, `rel_target` — via `crate::pipeline::video_overlay::<name>`, exactly as they're named there (no renaming, no wrapper functions). `notes.rs` has its own private copies of similar-looking functions from Task 5 — leave those alone; this task only reuses Task 7's copies.

```rust
use crate::pipeline::PipelineError;
use charming::series::Bar;
use charming::component::Axis;
use charming::{Chart, ImageRenderer, ImageFormat};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::path::Path;

struct ChartShape {
    rel_id: String,
    x_emu: f32,
    y_emu: f32,
    cx_emu: f32,
    cy_emu: f32,
}

/// Finds every `<p:graphicFrame>` shape whose graphicData is a chart
/// reference (`<c:chart r:id="...">`), with its `<p:xfrm>` position/size.
/// (`graphicFrame` uses `p:xfrm` directly, unlike `p:pic`'s `p:spPr>a:xfrm`.)
fn chart_shapes(slide_xml: &str) -> Vec<ChartShape> {
    let mut reader = Reader::from_str(slide_xml);
    reader.config_mut().trim_text(true);
    let mut shapes = Vec::new();
    let mut in_frame = false;
    let mut rel_id: Option<String> = None;
    let mut off: Option<(f32, f32)> = None;
    let mut ext: Option<(f32, f32)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"p:graphicFrame" => {
                in_frame = true;
                rel_id = None;
                off = None;
                ext = None;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"p:graphicFrame" => {
                if let (Some(rid), Some((x, y)), Some((cx, cy))) = (rel_id.take(), off, ext) {
                    shapes.push(ChartShape { rel_id: rid, x_emu: x, y_emu: y, cx_emu: cx, cy_emu: cy });
                }
                in_frame = false;
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"c:chart" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:id" {
                        rel_id = Some(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"a:off" => {
                off = read_xy(&e);
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"a:ext" => {
                ext = read_cxcy(&e);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    shapes
}

/// Extracts (category, value) pairs from a `<c:barChart>`'s first `<c:ser>`.
/// Only single-series bar charts are supported in v1 — anything else
/// (pie, line, multi-series, or an unrecognized chart element) returns
/// `None` and the slide keeps `pptx2html-core`'s existing placeholder.
fn bar_chart_series(chart_xml: &str) -> Option<(Vec<String>, Vec<f64>)> {
    let mut reader = Reader::from_str(chart_xml);
    reader.config_mut().trim_text(true);
    let mut categories = Vec::new();
    let mut values = Vec::new();
    let mut in_bar_chart = false;
    let mut in_cat = false;
    let mut in_val = false;
    let mut current_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"c:barChart" => in_bar_chart = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:barChart" => in_bar_chart = false,
            Ok(Event::Start(e)) if in_bar_chart && e.name().as_ref() == b"c:cat" => in_cat = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:cat" => in_cat = false,
            Ok(Event::Start(e)) if in_bar_chart && e.name().as_ref() == b"c:val" => in_val = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:val" => in_val = false,
            Ok(Event::Start(e)) if e.name().as_ref() == b"c:v" => current_text.clear(),
            Ok(Event::Text(t)) => current_text.push_str(&t.unescape().unwrap_or_default()),
            Ok(Event::End(e)) if e.name().as_ref() == b"c:v" => {
                if in_cat {
                    categories.push(current_text.clone());
                } else if in_val {
                    if let Ok(v) = current_text.parse::<f64>() {
                        values.push(v);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    if categories.is_empty() || categories.len() != values.len() {
        return None;
    }
    Some((categories, values))
}

fn render_bar_chart_png(categories: Vec<String>, values: Vec<f64>, width_px: u32, height_px: u32) -> Option<Vec<u8>> {
    let chart = Chart::new()
        .x_axis(Axis::new().data(categories))
        .y_axis(Axis::new())
        .series(Bar::new().data(values));

    let mut renderer = ImageRenderer::new(width_px, height_px);
    renderer.render_format(ImageFormat::Png, &chart).ok()
}

pub fn extract_chart_overlays(
    path: &Path,
    canvas_width_px: f32,
    canvas_height_px: f32,
) -> Result<Vec<Vec<crate::deck::Overlay>>, PipelineError> {
    use crate::deck::{Overlay, OverlayContent};

    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PipelineError::PptxConversionFailed(format!("not a valid pptx zip: {e}")))?;

    use crate::pipeline::video_overlay::{read_zip_entry_string, rel_target, slide_rel_ids, slide_size_emu};

    let presentation_xml = read_zip_entry_string(&mut archive, "ppt/presentation.xml")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing ppt/presentation.xml".into()))?;
    let presentation_rels = read_zip_entry_string(&mut archive, "ppt/_rels/presentation.xml.rels")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing presentation.xml.rels".into()))?;
    let (slide_w_emu, slide_h_emu) = slide_size_emu(&presentation_xml)
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing p:sldSz".into()))?;
    let px_per_emu_x = canvas_width_px / slide_w_emu;
    let px_per_emu_y = canvas_height_px / slide_h_emu;

    let mut all_overlays = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let Some(slide_target) = rel_target(&presentation_rels, &rel_id) else {
            all_overlays.push(Vec::new());
            continue;
        };
        let slide_file_name = slide_target.rsplit('/').next().unwrap_or(&slide_target).to_string();
        let slide_path = format!("ppt/slides/{slide_file_name}");
        let slide_rels_path = format!("ppt/slides/_rels/{slide_file_name}.rels");

        let (Some(slide_xml), Some(slide_rels)) = (
            read_zip_entry_string(&mut archive, &slide_path),
            read_zip_entry_string(&mut archive, &slide_rels_path),
        ) else {
            all_overlays.push(Vec::new());
            continue;
        };

        let mut slide_overlays = Vec::new();
        for shape in chart_shapes(&slide_xml) {
            let Some(chart_target) = rel_target(&slide_rels, &shape.rel_id) else { continue };
            let chart_file_name = chart_target.rsplit('/').next().unwrap_or(&chart_target);
            let chart_path = format!("ppt/charts/{chart_file_name}");
            let Some(chart_xml) = read_zip_entry_string(&mut archive, &chart_path) else { continue };

            let Some((categories, values)) = bar_chart_series(&chart_xml) else { continue };
            let width_px = (shape.cx_emu * px_per_emu_x) as u32;
            let height_px = (shape.cy_emu * px_per_emu_y) as u32;
            let Some(png_bytes) = render_bar_chart_png(categories, values, width_px.max(1), height_px.max(1)) else { continue };

            slide_overlays.push(Overlay {
                x_px: shape.x_emu * px_per_emu_x,
                y_px: shape.y_emu * px_per_emu_y,
                width_px: width_px as f32,
                height_px: height_px as f32,
                content: OverlayContent::Chart {
                    base64_png: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png_bytes),
                },
            });
        }
        all_overlays.push(slide_overlays);
    }

    Ok(all_overlays)
}
```

- [ ] **Step 5: Wire the module and merge chart overlays into `render_pptx`**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod chart_overlay;
```

```rust
// src-tauri/src/pipeline/pptx.rs (modify render_pptx again)
let chart_overlays = crate::pipeline::chart_overlay::extract_chart_overlays(
    path,
    info.width_px as f32,
    info.height_px as f32,
)
.unwrap_or_else(|_| vec![Vec::new(); info.slide_count as usize]);

// ... inside the per-slide loop, replace the `overlays:` line with:
overlays: video_overlays
    .get(i)
    .cloned()
    .unwrap_or_default()
    .into_iter()
    .chain(chart_overlays.get(i).cloned().unwrap_or_default())
    .collect(),
```

Same degrade-gracefully rule as Task 7: a chart-overlay extraction failure means no chart overlays for that file, not a failed file open.

- [ ] **Step 6: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::chart_overlay::tests pipeline::pptx::tests pipeline::video_overlay::tests`
Expected: PASS. If `charming`'s actual installed API doesn't match `Axis::new().data(categories)` / `Bar::new().data(values)` exactly (see Step 1's note), adjust the builder calls in `render_bar_chart_png` to match — the chart-shape/data-extraction code above does not depend on `charming`'s exact API and should not need changes.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/pipeline/chart_overlay.rs src-tauri/src/pipeline/video_overlay.rs src-tauri/src/pipeline/pptx.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: redraw common charts via charming instead of pptx2html-core's inert placeholder"
```

---

## Task 9: Keynote autoexport and pipeline orchestration

**Files:**
- Create: `src-tauri/src/pipeline/keynote.rs`
- Test: `src-tauri/src/pipeline/keynote.rs` (inline, `is_keynote_installed` only — export itself is manual, see Task 17)
- Modify: `src-tauri/src/pipeline/mod.rs` (add `pub fn convert`)

**Interfaces:**
- Consumes: `pipeline::PipelineError`, `pipeline::pdf::render_pdf`, `pipeline::pptx::render_pptx`.
- Produces: `pub fn is_keynote_installed() -> bool`, `pub fn export_key_to_pptx(path: &Path) -> Result<PathBuf, PipelineError>`, `pub fn convert(path: &Path) -> Result<Deck, PipelineError>`.

- [ ] **Step 1: Write the failing test for `is_keynote_installed`**

```rust
// src-tauri/src/pipeline/keynote.rs
use crate::pipeline::PipelineError;
use std::path::{Path, PathBuf};
use std::process::Command;

const KEYNOTE_APP_PATH: &str = "/Applications/Keynote.app";

/// ponytail: checks for the app bundle at its default install path rather
/// than querying LaunchServices — upgrade to `mdfind kMDItemCFBundleIdentifier
/// == 'com.apple.iWork.Keynote'` if speakers turn out to install it elsewhere.
pub fn is_keynote_installed() -> bool {
    is_app_installed_at(Path::new(KEYNOTE_APP_PATH))
}

/// Split out from `is_keynote_installed` purely so the true/false branches
/// can be exercised deterministically in a test, without depending on
/// whether Keynote happens to be installed on the machine running it.
fn is_app_installed_at(path: &Path) -> bool {
    path.exists()
}

pub fn export_key_to_pptx(_path: &Path) -> Result<PathBuf, PipelineError> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_true_for_a_path_that_exists() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-keynote-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        assert!(is_app_installed_at(&dir));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reports_false_for_a_path_that_does_not_exist() {
        let missing = std::env::temp_dir().join("presenter-kit-definitely-does-not-exist-12345");
        assert!(!is_app_installed_at(&missing));
    }
}
```

- [ ] **Step 2: Run the tests**

Run: `cd src-tauri && cargo test pipeline::keynote::tests`
Expected: PASS. These exercise the real `Path::exists()` check against a directory this test controls (created and known-missing), not against whether Keynote happens to be installed on the machine running the suite — the actual "is Keynote there" behavior against a real install is exercised manually in Task 17.

- [ ] **Step 3: Implement `export_key_to_pptx`**

```rust
/// Escapes a path for embedding inside an AppleScript double-quoted string
/// literal — without this, a filename containing `"` breaks out of the
/// literal and its remaining characters run as arbitrary AppleScript.
fn escape_applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn export_key_to_pptx(path: &Path) -> Result<PathBuf, PipelineError> {
    if !is_keynote_installed() {
        return Err(PipelineError::KeynoteNotInstalled);
    }

    let out_dir = std::env::temp_dir().join("presenter-kit-keynote-export");
    std::fs::create_dir_all(&out_dir)?;
    let out_path = out_dir.join(format!(
        "{}.pptx",
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("presentation")
    ));

    let script = format!(
        r#"
        set inputPath to POSIX file "{}"
        set outputPath to POSIX file "{}"
        tell application "Keynote"
            set theDoc to open inputPath
            export theDoc to outputPath as Microsoft PowerPoint
            close theDoc saving no
        end tell
        "#,
        escape_applescript_string(&path.display().to_string()),
        escape_applescript_string(&out_path.display().to_string())
    );

    let output = Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| PipelineError::KeynoteExportFailed(e.to_string()))?;

    if !output.status.success() {
        return Err(PipelineError::KeynoteExportFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    if !out_path.exists() {
        return Err(PipelineError::KeynoteExportFailed(
            "osascript reported success but no pptx was written".into(),
        ));
    }

    Ok(out_path)
}
```

- [ ] **Step 4: Wire the pipeline orchestrator**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod keynote;

use crate::deck::Deck;

pub fn convert(path: &std::path::Path) -> Result<Deck, PipelineError> {
    let slides = match detect_format(path)? {
        Format::Pdf => pdf::render_pdf(path)?,
        Format::Pptx => pptx::render_pptx(path)?,
        Format::Key => {
            let exported = keynote::export_key_to_pptx(path)?;
            pptx::render_pptx(&exported)?
        }
    };
    Ok(Deck { slides })
}
```

`mod pipeline;` in `src-tauri/src/lib.rs` is already present from Task 3 — no change needed here.

- [ ] **Step 5: Run the full pipeline test suite to verify nothing broke**

Run: `cd src-tauri && cargo test pipeline::`
Expected: all tests across Tasks 3-9 PASS.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/pipeline/keynote.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: add Keynote AppleScript autoexport and wire pipeline dispatch"
```

---

## Task 10: Presentation state machine and Tauri commands

**Files:**
- Create: `src-tauri/src/presentation.rs`
- Test: `src-tauri/src/presentation.rs` (inline)
- Create: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs` (register commands, managed state — see Task 3's note on why `lib.rs`, not `main.rs`)

**Interfaces:**
- Consumes: `deck::Deck` (Task 4), `pipeline::convert` (Task 9).
- Produces: `pub struct PresentationState { .. }` with `pub fn new(deck: Deck) -> Self`, `pub fn next(&mut self) -> bool`, `pub fn prev(&mut self) -> bool`, `pub fn go_to(&mut self, index: usize) -> bool`, `pub fn current_index(&self) -> usize`, `pub fn slide_count(&self) -> usize`; Tauri commands `open_presentation`, `next_slide`, `prev_slide`, `go_to_slide`; event `"slide-changed"` with payload `SlideChangedPayload { current: Slide, next: Option<Slide>, current_index: usize, slide_count: usize }` emitted to both windows on every transition.

- [ ] **Step 1: Write the failing tests for the state machine**

```rust
// src-tauri/src/presentation.rs
use crate::deck::{Deck, Slide, SlideContent};

pub struct PresentationState {
    deck: Deck,
    current: usize,
    started_at: std::time::Instant,
}

impl PresentationState {
    pub fn new(_deck: Deck) -> Self {
        unimplemented!()
    }

    pub fn current_index(&self) -> usize {
        unimplemented!()
    }

    pub fn slide_count(&self) -> usize {
        unimplemented!()
    }

    pub fn next(&mut self) -> bool {
        unimplemented!()
    }

    pub fn prev(&mut self) -> bool {
        unimplemented!()
    }

    pub fn go_to(&mut self, _index: usize) -> bool {
        unimplemented!()
    }

    pub fn current_slide(&self) -> &Slide {
        unimplemented!()
    }

    pub fn next_slide(&self) -> Option<&Slide> {
        unimplemented!()
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let state = PresentationState::new(deck_of(3));
        assert_eq!(state.current_index(), 0);
        assert_eq!(state.slide_count(), 3);
    }

    #[test]
    fn next_advances_and_returns_true_until_the_last_slide() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(state.next());
        assert_eq!(state.current_index(), 1);
        assert!(state.next());
        assert_eq!(state.current_index(), 2);
        assert!(!state.next(), "next() past the last slide should return false");
        assert_eq!(state.current_index(), 2, "index must not move past the last slide");
    }

    #[test]
    fn prev_retreats_and_returns_false_at_the_first_slide() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(!state.prev(), "prev() at the first slide should return false");
        assert_eq!(state.current_index(), 0);
        state.next();
        assert!(state.prev());
        assert_eq!(state.current_index(), 0);
    }

    #[test]
    fn go_to_clamps_to_valid_range() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(state.go_to(2));
        assert_eq!(state.current_index(), 2);
        assert!(!state.go_to(5), "out-of-range index should be rejected");
        assert_eq!(state.current_index(), 2, "index must not change on rejected go_to");
    }

    #[test]
    fn next_slide_is_none_on_the_last_slide() {
        let mut state = PresentationState::new(deck_of(2));
        assert!(state.next_slide().is_some());
        state.next();
        assert!(state.next_slide().is_none());
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd src-tauri && cargo test presentation::tests`
Expected: FAIL (`unimplemented!()`).

- [ ] **Step 3: Implement `PresentationState`**

```rust
impl PresentationState {
    pub fn new(deck: Deck) -> Self {
        Self { deck, current: 0, started_at: std::time::Instant::now() }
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
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd src-tauri && cargo test presentation::tests`
Expected: PASS.

- [ ] **Step 5: Add Tauri commands that wrap the state machine**

```rust
// src-tauri/src/commands.rs
use crate::deck::Slide;
use crate::pipeline;
use crate::presentation::PresentationState;
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

#[derive(Serialize, Clone)]
pub struct SlideChangedPayload {
    pub current: Slide,
    pub next: Option<Slide>,
    pub current_index: usize,
    pub slide_count: usize,
    pub elapsed_seconds: u64,
}

pub type SharedPresentation = Mutex<Option<PresentationState>>;

fn payload(state: &PresentationState) -> SlideChangedPayload {
    SlideChangedPayload {
        current: state.current_slide().clone(),
        next: state.next_slide().cloned(),
        current_index: state.current_index(),
        slide_count: state.slide_count(),
        elapsed_seconds: state.elapsed_seconds(),
    }
}

fn emit_slide_changed(app: &AppHandle, payload: &SlideChangedPayload) -> Result<(), String> {
    app.emit("slide-changed", payload).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_presentation(
    path: String,
    app: AppHandle,
    state: State<SharedPresentation>,
) -> Result<SlideChangedPayload, String> {
    let deck = pipeline::convert(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
    let new_state = PresentationState::new(deck);
    let p = payload(&new_state);
    *state.lock().unwrap() = Some(new_state);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn next_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.next();
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn prev_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.prev();
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn go_to_slide(index: usize, app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.go_to(index);
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}
```

Note: `Slide` and `SlideChangedPayload` must derive `Clone` — add `#[derive(Debug, Clone, Serialize)]` to `Slide`, `SlideContent`, and `Deck` in `src-tauri/src/deck.rs` if not already present from Task 4 (it already is).

- [ ] **Step 6: Register commands and managed state in `lib.rs`**

`mod deck;` and `mod pipeline;` are already present from Tasks 3-4 — add `mod commands;`/`mod presentation;` alongside them, and extend the existing `tauri::Builder` chain (don't replace the whole `run()` function — the scaffold's `greet` command/`tauri_plugin_opener` plugin can stay, this just adds to `.invoke_handler()` and adds `.manage()`):

```rust
// src-tauri/src/lib.rs
mod commands;
mod deck;
mod pipeline;
mod presentation;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(commands::SharedPresentation::default())
        .invoke_handler(tauri::generate_handler![
            commands::open_presentation,
            commands::next_slide,
            commands::prev_slide,
            commands::go_to_slide,
        ])
        .run(tauri::generate_context!())
        .expect("error while running presenter-kit");
}
```

- [ ] **Step 7: Run the full backend test suite and build**

Run: `cd src-tauri && cargo test && cargo build`
Expected: all tests PASS, build succeeds.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/src/presentation.rs src-tauri/src/commands.rs src-tauri/src/lib.rs src-tauri/src/deck.rs
git commit -m "feat: add presentation state machine and Tauri navigation commands"
```

---

## Task 11: Monitor role assignment and window placement

**Files:**
- Create: `src-tauri/src/windows.rs`
- Test: `src-tauri/src/windows.rs` (inline — pure `choose_roles` logic only)
- Modify: `src-tauri/src/lib.rs` (call `windows::setup(&app)` in `.setup()`)

**Interfaces:**
- Consumes: nothing from earlier tasks (standalone module), used by Task 10's commands only indirectly (windows exist before `open_presentation` is called).
- Produces: `pub struct MonitorInfo { pub name: String, pub x: i32, pub y: i32, pub width: u32, pub height: u32 }`, `pub enum WindowPlan { DualScreen { speaker: MonitorInfo, audience: MonitorInfo }, SingleScreen { screen: MonitorInfo } }`, `pub fn choose_roles(monitors: &[MonitorInfo]) -> WindowPlan`, `pub fn apply_plan(app: &tauri::AppHandle, plan: &WindowPlan) -> tauri::Result<()>`.

- [ ] **Step 1: Write the failing tests for `choose_roles`**

```rust
// src-tauri/src/windows.rs
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowPlan {
    DualScreen { speaker: MonitorInfo, audience: MonitorInfo },
    SingleScreen { screen: MonitorInfo },
}

/// ponytail: identifies the built-in display by matching "built-in" in the
/// monitor name (macOS names the internal panel "Built-in Retina Display" /
/// "Built-in Liquid Retina XDR Display"). If more than one non-built-in
/// monitor is connected, the first one found becomes the audience screen —
/// upgrade path is a manual screen picker (already noted as a future idea
/// in the spec) if speakers regularly run 3+ monitors.
pub fn choose_roles(monitors: &[MonitorInfo]) -> WindowPlan {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        MonitorInfo { name: name.into(), x, y, width: w, height: h }
    }

    #[test]
    fn single_monitor_is_rehearsal_mode() {
        let m = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let plan = choose_roles(&[m.clone()]);
        assert_eq!(plan, WindowPlan::SingleScreen { screen: m });
    }

    #[test]
    fn builtin_plus_external_assigns_roles_correctly() {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[builtin.clone(), external.clone()]);
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
    }

    #[test]
    fn order_of_monitors_in_the_list_does_not_matter() {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[external.clone(), builtin.clone()]);
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
    }

    #[test]
    fn two_external_monitors_with_no_builtin_falls_back_to_single_screen() {
        // e.g. a Mac mini/Studio driving two external displays.
        let a = monitor("DELL U2720Q", 0, 0, 3840, 2160);
        let b = monitor("LG UltraFine", 3840, 0, 2560, 1440);
        let plan = choose_roles(&[a.clone(), b]);
        assert_eq!(plan, WindowPlan::SingleScreen { screen: a });
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd src-tauri && cargo test windows::tests`
Expected: FAIL (`unimplemented!()`).

- [ ] **Step 3: Implement `choose_roles`**

```rust
pub fn choose_roles(monitors: &[MonitorInfo]) -> WindowPlan {
    if monitors.len() < 2 {
        let screen = monitors.first().cloned().expect("at least one monitor must exist");
        return WindowPlan::SingleScreen { screen };
    }

    let builtin = monitors.iter().find(|m| m.name.to_lowercase().contains("built-in"));

    match builtin {
        Some(speaker) => {
            let audience = monitors
                .iter()
                .find(|m| *m != speaker)
                .expect("dual-monitor branch guarantees a second monitor");
            WindowPlan::DualScreen { speaker: speaker.clone(), audience: audience.clone() }
        }
        None => WindowPlan::SingleScreen { screen: monitors[0].clone() },
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd src-tauri && cargo test windows::tests`
Expected: PASS.

- [ ] **Step 5: Implement `apply_plan` to actually position and show the Tauri windows**

```rust
use tauri::{AppHandle, PhysicalPosition, PhysicalSize, Manager};

// `MonitorInfo` stores raw values from Tauri's `Monitor::position()`/`size()`,
// which are physical pixels. Positioning windows with the matching Physical*
// types (instead of Logical*) matters on Retina displays, where physical and
// logical pixels differ by the scale factor — mixing them would misplace or
// mis-size windows on any HiDPI screen, which is most Macs.
pub fn apply_plan(app: &AppHandle, plan: &WindowPlan) -> tauri::Result<()> {
    let speaker = app.get_webview_window("speaker").expect("speaker window must exist");
    let audience = app.get_webview_window("audience").expect("audience window must exist");

    match plan {
        WindowPlan::DualScreen { speaker: speaker_monitor, audience: audience_monitor } => {
            speaker.set_position(PhysicalPosition::new(speaker_monitor.x, speaker_monitor.y))?;
            speaker.set_size(PhysicalSize::new(speaker_monitor.width, speaker_monitor.height))?;
            speaker.show()?;

            audience.set_position(PhysicalPosition::new(audience_monitor.x, audience_monitor.y))?;
            audience.set_fullscreen(true)?;
            audience.show()?;
        }
        WindowPlan::SingleScreen { screen } => {
            // Rehearsal mode: both views on the one available screen, side by
            // side rather than overlapping, neither fullscreen.
            speaker.set_position(PhysicalPosition::new(screen.x, screen.y))?;
            speaker.set_size(PhysicalSize::new(screen.width / 2, screen.height))?;
            speaker.show()?;

            audience.set_position(PhysicalPosition::new(screen.x + (screen.width / 2) as i32, screen.y))?;
            audience.set_size(PhysicalSize::new(screen.width / 2, screen.height))?;
            audience.set_fullscreen(false)?;
            audience.show()?;
        }
    }
    Ok(())
}

fn current_monitors(app: &AppHandle) -> tauri::Result<Vec<MonitorInfo>> {
    let window = app.get_webview_window("speaker").expect("speaker window must exist");
    Ok(window
        .available_monitors()?
        .into_iter()
        .map(|m| MonitorInfo {
            name: m.name().cloned().unwrap_or_default(),
            x: m.position().x,
            y: m.position().y,
            width: m.size().width,
            height: m.size().height,
        })
        .collect())
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let monitors = current_monitors(app)?;
    let plan = choose_roles(&monitors);
    apply_plan(app, &plan)
}
```

- [ ] **Step 6: Call `windows::setup` on app startup**

```rust
// src-tauri/src/lib.rs
mod windows;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(commands::SharedPresentation::default())
        .invoke_handler(tauri::generate_handler![
            commands::open_presentation,
            commands::next_slide,
            commands::prev_slide,
            commands::go_to_slide,
        ])
        .setup(|app| {
            windows::setup(&app.handle().clone())?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running presenter-kit");
}
```

- [ ] **Step 7: Run the full test suite and launch manually**

Run: `cd src-tauri && cargo test`
Expected: PASS.

Run: `npm run tauri dev`
Expected: with only the built-in display connected, both windows appear side by side on it (rehearsal mode). Connecting an external display and relaunching should be verified manually in Task 17 — this step only confirms today's single-screen dev machine behaves correctly.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/src/windows.rs src-tauri/src/lib.rs
git commit -m "feat: assign audience/speaker windows to monitors by built-in heuristic"
```

---

## Task 12: Live hot-plug re-layout

**Files:**
- Modify: `src-tauri/src/windows.rs`
- Modify: `src-tauri/Cargo.toml` (add `tokio` as a direct dependency)

**Interfaces:**
- Consumes: `windows::{choose_roles, apply_plan, current_monitors}` (Task 11).
- Produces: `pub fn watch_for_display_changes(app: AppHandle)` — spawned once at startup, runs for the app's lifetime.

`tokio::time::sleep` below needs `tokio` as a direct dependency, not just the transitive copy Tauri pulls in — add:

```toml
# src-tauri/Cargo.toml (add)
[dependencies]
tokio = { version = "1", features = ["time"] }
```

- [ ] **Step 1: Implement the polling loop**

```rust
// src-tauri/src/windows.rs (add)
use std::time::Duration;

/// ponytail: polls every second instead of subscribing to macOS's
/// NSApplicationDidChangeScreenParametersNotification via objc2 — a ~1s
/// worst-case delay reacting to a projector cable drop is imperceptible
/// during a talk, and this avoids hand-written AppKit FFI. Upgrade to a
/// native notification subscription if 1s ever proves too slow in practice.
pub fn watch_for_display_changes(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_monitors = current_monitors(&app).unwrap_or_default();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let monitors = match current_monitors(&app) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if monitors != last_monitors {
                let plan = choose_roles(&monitors);
                let _ = apply_plan(&app, &plan);
                last_monitors = monitors;
            }
        }
    });
}
```

`MonitorInfo` and `WindowPlan` already derive `PartialEq` (Task 11), so `Vec<MonitorInfo>` comparison and the `Ord`-free equality check above work without further changes.

- [ ] **Step 2: Start the watcher from `setup`**

```rust
// src-tauri/src/windows.rs (modify setup)
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let monitors = current_monitors(app)?;
    let plan = choose_roles(&monitors);
    apply_plan(app, &plan)?;
    watch_for_display_changes(app.clone());
    Ok(())
}
```

- [ ] **Step 3: Build and manually verify with a real external display**

Run: `npm run tauri dev`
Expected: with an external display connected, unplugging and replugging it within ~2-3 seconds causes the audience window to reappear fullscreen on the reconnected display without restarting the app. Record this as a manual QA item in Task 17 rather than re-verifying here every time.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/windows.rs
git commit -m "feat: re-layout windows automatically when displays are hot-plugged"
```

---

## Task 13: Shared slide renderer and audience window

**Files:**
- Create: `src/shared/render-slide.ts`
- Create: `src/shared/types.ts`
- Test: `src/shared/render-slide.test.ts`
- Modify: `src/audience.html`
- Create: `src/audience.ts`
- Modify: `package.json` (add `vitest`, `jsdom`)
- Modify: `vite.config.ts` (add `test` config)

**Interfaces:**
- Consumes: `SlideChangedPayload` shape from Task 10 (`{ current, next, current_index, slide_count, elapsed_seconds }`, where `current`/`next` are `{ content: { kind: "Image", base64_png } | { kind: "Html", markup }, notes, is_probably_notes_export, overlays }`, and each overlay is `{ x_px, y_px, width_px, height_px, content: { kind: "Video", mime, base64_data } | { kind: "Chart", base64_png } }` from Task 4/7/8).
- Produces: `export function renderSlideInto(container: HTMLElement, slide: SlideLike | null): void`.

- [ ] **Step 1: Define the shared TS types matching the Rust payload**

```typescript
// src/shared/types.ts
export type SlideContent =
  | { kind: "Image"; base64_png: string }
  | { kind: "Html"; markup: string };

export type OverlayContent =
  | { kind: "Video"; mime: string; base64_data: string }
  | { kind: "Chart"; base64_png: string };

export interface Overlay {
  x_px: number;
  y_px: number;
  width_px: number;
  height_px: number;
  content: OverlayContent;
}

export interface SlideLike {
  content: SlideContent;
  notes: string | null;
  is_probably_notes_export: boolean;
  overlays: Overlay[];
}

export interface SlideChangedPayload {
  current: SlideLike;
  next: SlideLike | null;
  current_index: number;
  slide_count: number;
  elapsed_seconds: number;
}
```

- [ ] **Step 2: Write the failing test for the shared renderer**

```typescript
// src/shared/render-slide.test.ts
import { describe, expect, it } from "vitest";
import { renderSlideInto } from "./render-slide";
import type { SlideLike } from "./types";

describe("renderSlideInto", () => {
  it("renders an Image slide as an <img> with a data URI", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Image", base64_png: "AAAA" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.src).toBe("data:image/png;base64,AAAA");
  });

  it("renders an Html slide by setting sandboxed HTML content", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>hello</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    expect(container.innerHTML).toContain("<p>hello</p>");
  });

  it("clears the container when given null", () => {
    const container = document.createElement("div");
    container.innerHTML = "<p>stale</p>";

    renderSlideInto(container, null);

    expect(container.innerHTML).toBe("");
  });

  it("reveals elements an entrance animation left hidden, waiting for a click that never comes", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: {
        kind: "Html",
        markup: '<p style="opacity: 0">bullet one</p><p style="display: none">bullet two</p>',
      },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    const paragraphs = container.querySelectorAll("p");
    expect(paragraphs[0].style.opacity).toBe("1");
    expect(paragraphs[1].style.display).toBe("");
  });

  it("composites a Video overlay as an absolutely-positioned <video> on top of the slide", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>slide text</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [
        {
          x_px: 10,
          y_px: 20,
          width_px: 300,
          height_px: 150,
          content: { kind: "Video", mime: "video/mp4", base64_data: "AAAA" },
        },
      ],
    };

    renderSlideInto(container, slide);

    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    expect(video?.style.position).toBe("absolute");
    expect(video?.style.left).toBe("10px");
    expect(video?.style.top).toBe("20px");
    expect(video?.style.width).toBe("300px");
    expect(video?.style.height).toBe("150px");
    const source = video?.querySelector("source");
    expect(source?.src).toBe("data:video/mp4;base64,AAAA");
  });

  it("composites a Chart overlay as an absolutely-positioned <img> on top of the slide", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>slide text</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [
        {
          x_px: 5,
          y_px: 5,
          width_px: 200,
          height_px: 100,
          content: { kind: "Chart", base64_png: "BBBB" },
        },
      ],
    };

    renderSlideInto(container, slide);

    const images = container.querySelectorAll("img");
    expect(images.length).toBe(1);
    expect(images[0].src).toBe("data:image/png;base64,BBBB");
    expect(images[0].style.position).toBe("absolute");
  });
});
```

- [ ] **Step 3: Add Vitest and jsdom, wire the test config**

```json
// package.json (add to devDependencies)
"vitest": "^2.1.0",
"jsdom": "^25.0.0"
```

```typescript
// vite.config.ts (add to the existing config object)
export default defineConfig({
  // ...existing tauri config...
  test: {
    environment: "jsdom",
  },
});
```

```json
// package.json (add to scripts)
"test": "vitest run"
```

- [ ] **Step 4: Run the test to verify it fails**

Run: `npm run test`
Expected: FAIL — `src/shared/render-slide.ts` does not exist yet.

- [ ] **Step 5: Implement `renderSlideInto`**

```typescript
// src/shared/render-slide.ts
import type { Overlay, SlideLike } from "./types";

export function renderSlideInto(container: HTMLElement, slide: SlideLike | null): void {
  container.innerHTML = "";
  if (!slide) return;

  if (slide.content.kind === "Image") {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${slide.content.base64_png}`;
    img.style.width = "100%";
    img.style.height = "100%";
    img.style.objectFit = "contain";
    container.appendChild(img);
  } else {
    // pptx2html-core output is self-contained HTML for one slide; build-step
    // click handling inside it is intentionally not wired to app navigation
    // (see spec: "Билд-анимации внутри слайда"). Since nothing in this app
    // ever dispatches a click into slide markup, elements whose entrance
    // animation is gated on an on-click trigger would otherwise stay in
    // their pre-click (often hidden) state forever. Force them visible.
    container.innerHTML = slide.content.markup;
    revealClickGatedElements(container);
  }

  // Overlays (Task 7/8) composite real video and redrawn charts on top of
  // pptx2html-core's static layout at the pixel position their source shape
  // occupied — the container needs `position: relative` as the positioning
  // context for the overlay's `position: absolute`.
  if (slide.overlays.length > 0) {
    container.style.position = "relative";
    for (const overlay of slide.overlays) {
      container.appendChild(renderOverlay(overlay));
    }
  }
}

function renderOverlay(overlay: Overlay): HTMLElement {
  let el: HTMLElement;

  if (overlay.content.kind === "Video") {
    const video = document.createElement("video");
    video.controls = true;
    const source = document.createElement("source");
    source.src = `data:${overlay.content.mime};base64,${overlay.content.base64_data}`;
    source.type = overlay.content.mime;
    video.appendChild(source);
    el = video;
  } else {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${overlay.content.base64_png}`;
    el = img;
  }

  el.style.position = "absolute";
  el.style.left = `${overlay.x_px}px`;
  el.style.top = `${overlay.y_px}px`;
  el.style.width = `${overlay.width_px}px`;
  el.style.height = `${overlay.height_px}px`;
  return el;
}

/**
 * ponytail: a generic sweep clearing the inline hidden-state styles
 * PowerPoint entrance animations commonly use (opacity:0, visibility:hidden,
 * display:none), rather than depending on pptx2html-core's internal class
 * names, which aren't part of its public API. If Task 1's spike finds a
 * hidden-state pattern this sweep misses, extend the selector list here.
 */
function revealClickGatedElements(container: HTMLElement): void {
  container.querySelectorAll<HTMLElement>('[style*="opacity"], [style*="visibility"], [style*="display"]').forEach((el) => {
    if (el.style.opacity === "0") el.style.opacity = "1";
    if (el.style.visibility === "hidden") el.style.visibility = "visible";
    if (el.style.display === "none") el.style.display = "";
  });
}
```

- [ ] **Step 6: Run the test to verify it passes**

Run: `npm run test`
Expected: PASS.

- [ ] **Step 7: Wire the audience window**

```html
<!-- src/audience.html -->
<!doctype html>
<html>
  <head><meta charset="utf-8" /><title>Audience</title></head>
  <body style="margin:0;background:black;overflow:hidden;">
    <div id="stage" style="width:100vw;height:100vh;"></div>
    <script type="module" src="/audience.ts"></script>
  </body>
</html>
```

```typescript
// src/audience.ts
import { listen } from "@tauri-apps/api/event";
import { renderSlideInto } from "./shared/render-slide";
import type { SlideChangedPayload } from "./shared/types";

const stage = document.getElementById("stage")!;

listen<SlideChangedPayload>("slide-changed", (event) => {
  renderSlideInto(stage, event.payload.current);
});
```

- [ ] **Step 8: Add the Tauri JS event API dependency and build**

```json
// package.json (add to dependencies, if the scaffold from Task 2 didn't already include it)
"@tauri-apps/api": "^2.0.0"
```

Run: `npm install && npm run tauri build -- --debug`
Expected: build succeeds.

- [ ] **Step 9: Commit**

```bash
git add src/shared src/audience.html src/audience.ts package.json vite.config.ts
git commit -m "feat: add shared slide renderer and wire the audience window"
```

---

## Task 14: Speaker window — next slide, notes, timer, thumbnails, keyboard navigation

**Files:**
- Create: `src/shared/keymap.ts`
- Test: `src/shared/keymap.test.ts`
- Modify: `src/speaker.html`
- Create: `src/speaker.ts`

**Interfaces:**
- Consumes: `renderSlideInto` (Task 13), `SlideChangedPayload`/`SlideLike` (Task 13), Tauri commands `next_slide`/`prev_slide`/`go_to_slide` (Task 10).
- Produces: `export type NavAction = "next" | "prev"`, `export function keyToAction(key: string): NavAction | null`.

- [ ] **Step 1: Write the failing test for the keymap**

```typescript
// src/shared/keymap.test.ts
import { describe, expect, it } from "vitest";
import { keyToAction } from "./keymap";

describe("keyToAction", () => {
  it.each(["ArrowRight", "ArrowDown", "PageDown", " "])(
    "maps %s to next",
    (key) => expect(keyToAction(key)).toBe("next")
  );

  it.each(["ArrowLeft", "ArrowUp", "PageUp"])(
    "maps %s to prev",
    (key) => expect(keyToAction(key)).toBe("prev")
  );

  it("returns null for keys that are not navigation keys", () => {
    expect(keyToAction("a")).toBeNull();
    expect(keyToAction("Escape")).toBeNull();
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npm run test`
Expected: FAIL — `src/shared/keymap.ts` does not exist.

- [ ] **Step 3: Implement `keyToAction`**

```typescript
// src/shared/keymap.ts
export type NavAction = "next" | "prev";

const NEXT_KEYS = new Set(["ArrowRight", "ArrowDown", "PageDown", " "]);
const PREV_KEYS = new Set(["ArrowLeft", "ArrowUp", "PageUp"]);

export function keyToAction(key: string): NavAction | null {
  if (NEXT_KEYS.has(key)) return "next";
  if (PREV_KEYS.has(key)) return "prev";
  return null;
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npm run test`
Expected: PASS.

- [ ] **Step 5: Build the speaker window markup**

Visual design: a dark "control-room" console — the speaker screen is used backstage in low light and needs to be scannable at a glance, not a bright web-page look. Layout is three zones: a header (filename, slide counter, timer, open button), a body split into a next-slide preview column and a notes column, and a horizontally-scrolling thumbnail rail pinned to the bottom.

```html
<!-- src/speaker.html -->
<!doctype html>
<html>
  <head>
    <meta charset="utf-8" />
    <title>Speaker</title>
    <style>
      * { box-sizing: border-box; }
      html, body { margin: 0; height: 100%; }
      body {
        display: flex;
        flex-direction: column;
        font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif;
        background: #101318;
        color: #eef1f5;
        overflow: hidden;
        -webkit-font-smoothing: antialiased;
      }

      .header {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: 14px 22px;
        border-bottom: 1px solid #262c36;
        flex-shrink: 0;
      }
      .header-info { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
      #filename { font-size: 13.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
      #slide-counter { font-size: 12px; color: #7d8695; }

      .timer-group { display: flex; align-items: center; gap: 10px; }
      .timer-dot {
        width: 8px; height: 8px; border-radius: 50%;
        background: #35c7c2; box-shadow: 0 0 0 4px rgba(53,199,194,0.18);
      }
      #timer { font-size: 26px; font-weight: 650; font-variant-numeric: tabular-nums; letter-spacing: 0.01em; }

      #open-button {
        display: flex; align-items: center; gap: 8px;
        background: transparent; border: 1px solid #333a46; color: #c7ccd4;
        font-size: 13px; font-weight: 550; padding: 8px 14px; border-radius: 9px;
        cursor: pointer; font-family: inherit;
      }
      #open-button:hover { border-color: #465067; color: #eef1f5; }

      #error-banner {
        display: none;
        padding: 9px 22px;
        font-size: 12.5px;
        color: #ff9e9e;
        background: rgba(255,107,107,0.08);
        border-bottom: 1px solid #262c36;
      }

      .body { display: flex; gap: 20px; padding: 20px 22px; flex: 1; min-height: 0; }

      .next-col { width: 340px; flex-shrink: 0; display: flex; flex-direction: column; gap: 10px; min-height: 0; }
      .section-label {
        font-size: 11px; font-weight: 700; letter-spacing: 0.08em;
        text-transform: uppercase; color: #7d8695;
      }
      #next-slide {
        position: relative; border-radius: 14px; overflow: hidden;
        border: 1px solid #262c36; aspect-ratio: 16/9; background: #161a21;
      }
      #next-slide img, #next-slide > * { width: 100%; height: 100%; }

      .notes-col { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 10px; min-height: 0; }
      #notes {
        flex: 1; min-height: 0; overflow-y: auto;
        border: 1px solid #262c36; border-radius: 14px; background: #161a21;
        padding: 22px 24px; font-size: 17px; line-height: 1.65; color: #e3e7ec;
        white-space: pre-line;
      }

      #thumbnails {
        display: flex; gap: 10px; padding: 14px 22px;
        border-top: 1px solid #262c36; overflow-x: auto; flex-shrink: 0;
      }
      .thumb {
        width: 118px; height: 66px; flex-shrink: 0; border-radius: 9px;
        overflow: hidden; position: relative; background: #1c222b;
        border: 1px solid #262c36; cursor: pointer;
      }
      .thumb-active { outline: 2px solid #35c7c2; outline-offset: 2px; }
      .thumb img, .thumb > * { width: 100%; height: 100%; }
    </style>
  </head>
  <body>
    <div class="header">
      <div class="header-info">
        <div id="filename">Презентация не открыта</div>
        <div id="slide-counter"></div>
      </div>
      <div class="timer-group">
        <span class="timer-dot"></span>
        <span id="timer">00:00</span>
      </div>
      <button id="open-button" type="button">
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>
        Открыть…
      </button>
    </div>
    <div id="error-banner"></div>
    <div class="body">
      <div class="next-col">
        <div class="section-label">Следующий слайд</div>
        <div id="next-slide"></div>
      </div>
      <div class="notes-col">
        <div class="section-label">Тезисы</div>
        <div id="notes"></div>
      </div>
    </div>
    <div id="thumbnails"></div>
    <script type="module" src="/speaker.ts"></script>
  </body>
</html>
```

`#open-button` and `#error-banner` are built here so the layout is complete from the start; Task 16 wires the button's click handler and the banner's error-message text — this task only needs them to exist with the right ids and starting state (banner hidden via `display: none` in the stylesheet above).

- [ ] **Step 6: Implement the speaker window logic**

```typescript
// src/speaker.ts
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./shared/render-slide";
import { keyToAction } from "./shared/keymap";
import type { SlideChangedPayload, SlideLike } from "./shared/types";

const nextSlideEl = document.getElementById("next-slide")!;
const notesEl = document.getElementById("notes")!;
const timerEl = document.getElementById("timer")!;
const thumbnailsEl = document.getElementById("thumbnails")!;
const slideCounterEl = document.getElementById("slide-counter")!;

let thumbnails: SlideLike[] = [];

function formatElapsed(totalSeconds: number): string {
  const minutes = Math.floor(totalSeconds / 60).toString().padStart(2, "0");
  const seconds = (totalSeconds % 60).toString().padStart(2, "0");
  return `${minutes}:${seconds}`;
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

listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, elapsed_seconds } = event.payload;
  renderSlideInto(nextSlideEl, next);
  notesEl.textContent = current.notes ?? "";
  timerEl.textContent = formatElapsed(elapsed_seconds);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
});

window.addEventListener("keydown", (e) => {
  const action = keyToAction(e.key);
  if (!action) return;
  e.preventDefault();
  void invoke(action === "next" ? "next_slide" : "prev_slide");
});
```

Thumbnails need the full deck, which `slide-changed` doesn't carry (it only carries `current`/`next` to keep the event payload small). Add a one-time `get_deck_summary` command:

```rust
// src-tauri/src/commands.rs (add)
#[tauri::command]
pub fn get_deck_summary(state: State<SharedPresentation>) -> Result<Vec<Slide>, String> {
    let guard = state.lock().unwrap();
    let s = guard.as_ref().ok_or("no presentation open")?;
    Ok(s.deck_slides().to_vec())
}
```

```rust
// src-tauri/src/presentation.rs (add to impl PresentationState)
pub fn deck_slides(&self) -> &[Slide] {
    &self.deck.slides
}
```

```rust
// src-tauri/src/lib.rs (add to invoke_handler list)
commands::get_deck_summary,
```

```typescript
// src/speaker.ts (add near the top; exported so Task 16's open-file flow can
// call it once a presentation has actually been opened — this task only
// defines it, since there is nothing to load thumbnails for until Task 16
// wires up opening a file)
export async function loadThumbnails(): Promise<void> {
  thumbnails = await invoke<SlideLike[]>("get_deck_summary");
}
```

- [ ] **Step 7: Run frontend tests and build**

Run: `npm run test && npm run tauri build -- --debug`
Expected: PASS / build succeeds.

- [ ] **Step 8: Commit**

```bash
git add src/shared/keymap.ts src/shared/keymap.test.ts src/speaker.html src/speaker.ts src-tauri/src/commands.rs src-tauri/src/presentation.rs src-tauri/src/lib.rs
git commit -m "feat: build speaker window with next slide, notes, timer, thumbnails, keyboard nav"
```

---

## Task 15: PDF notes-export blocking confirmation

**Files:**
- Modify: `src-tauri/src/commands.rs`
- Modify: `src/audience.ts`
- Create: `src/notes-export-guard.ts`
- Test: `src/notes-export-guard.test.ts`

**Interfaces:**
- Consumes: `Slide.is_probably_notes_export` (Task 4), `renderSlideInto` (Task 13).
- Produces: `export function needsConfirmation(slides: SlideLike[]): boolean`, wired into the audience window so it shows a blocking overlay instead of the stage when true, until the user confirms.

- [ ] **Step 1: Write the failing test for the pure detection function**

```typescript
// src/notes-export-guard.test.ts
import { describe, expect, it } from "vitest";
import { needsConfirmation } from "./notes-export-guard";
import type { SlideLike } from "./shared/types";

function slide(isNotesExport: boolean): SlideLike {
  return {
    content: { kind: "Image", base64_png: "AAAA" },
    notes: null,
    is_probably_notes_export: isNotesExport,
    overlays: [],
  };
}

describe("needsConfirmation", () => {
  it("is false when no slide looks like a notes export", () => {
    expect(needsConfirmation([slide(false), slide(false)])).toBe(false);
  });

  it("is true when any slide looks like a notes export", () => {
    expect(needsConfirmation([slide(false), slide(true)])).toBe(true);
  });

  it("is false for an empty deck", () => {
    expect(needsConfirmation([])).toBe(false);
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npm run test`
Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `needsConfirmation`**

```typescript
// src/notes-export-guard.ts
import type { SlideLike } from "./shared/types";

export function needsConfirmation(slides: SlideLike[]): boolean {
  return slides.some((s) => s.is_probably_notes_export);
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npm run test`
Expected: PASS.

- [ ] **Step 5: Wire the blocking overlay into the audience window**

Visual design: the slide renders as normal underneath, blurred and dimmed while the dialog is up (so the audience sees motion/depth rather than a hard cut to black), with a centered warning card — not a plain browser-default alert.

```html
<!-- src/audience.html (replace body) -->
<body style="margin:0;background:#000;overflow:hidden;font-family:-apple-system,BlinkMacSystemFont,'SF Pro Display',system-ui,sans-serif;">
  <div id="stage" style="width:100vw;height:100vh;transition:filter 0.2s ease;"></div>

  <div id="notes-export-overlay" style="display:none;position:fixed;inset:0;background:rgba(4,7,10,0.55);align-items:center;justify-content:center;">
    <div style="width:460px;background:#15191f;border:1px solid #2b323d;border-radius:20px;padding:34px 34px 28px;box-shadow:0 30px 70px rgba(0,0,0,0.55);text-align:center;">
      <div style="width:52px;height:52px;margin:0 auto 20px;border-radius:14px;background:rgba(240,177,63,0.12);display:flex;align-items:center;justify-content:center;">
        <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#f0b13f" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/></svg>
      </div>
      <div style="font-size:18px;font-weight:650;color:#f2f4f7;margin-bottom:10px;">Похоже на PDF с заметками докладчика</div>
      <div style="font-size:14px;line-height:1.55;color:#9aa1ad;margin-bottom:26px;">
        Эта страница выглядит как экспорт «со страницами заметок» — на ней могут быть видны ваши тезисы. Показать её на проекторе всё равно?
      </div>
      <button id="notes-export-confirm" style="width:100%;background:#35c7c2;border:1px solid #35c7c2;color:#08211f;font-size:13.5px;font-weight:650;padding:11px 0;border-radius:10px;cursor:pointer;font-family:inherit;">Показать всё равно</button>
    </div>
  </div>

  <script type="module" src="/audience.ts"></script>
</body>
```

```typescript
// src/audience.ts (replace body)
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./shared/render-slide";
import { needsConfirmation } from "./notes-export-guard";
import type { SlideChangedPayload, SlideLike } from "./shared/types";

const stage = document.getElementById("stage")!;
const overlay = document.getElementById("notes-export-overlay")!;
const confirmButton = document.getElementById("notes-export-confirm")!;

let confirmed = false;
let pendingSlide: SlideLike | null = null;

confirmButton.addEventListener("click", () => {
  confirmed = true;
  overlay.style.display = "none";
  stage.style.filter = "";
  if (pendingSlide) {
    renderSlideInto(stage, pendingSlide);
    pendingSlide = null;
  }
});

function showSlide(slide: SlideLike): void {
  // Gate synchronously on the per-slide flag already in the payload — no
  // await between deciding to withhold a render and actually withholding
  // it. An async gate here (e.g. checking the whole deck via IPC first)
  // would render the flagged slide onto the projector for however long
  // that round-trip takes, before the blur/overlay catches up — exactly
  // the leak this feature exists to prevent.
  if (slide.is_probably_notes_export && !confirmed) {
    pendingSlide = slide;
    stage.style.filter = "blur(6px) brightness(0.55)";
    overlay.style.display = "flex";
    return; // stage keeps showing whatever was already there, now blurred —
             // never the flagged slide itself, until confirmed.
  }

  // The deck can advance past a flagged, still-unconfirmed slide (e.g. the
  // docent presses "next" instead of confirming). Without clearing the
  // overlay/blur/pendingSlide here, they'd stay stuck over every later
  // slide, and a later confirm-click would render the stale pendingSlide
  // instead of whatever is actually current.
  pendingSlide = null;
  overlay.style.display = "none";
  stage.style.filter = "";
  renderSlideInto(stage, slide);
}

listen<SlideChangedPayload>("slide-changed", (event) => {
  showSlide(event.payload.current);
});
```

The confirmation is asked once per deck in practice — a docent confirming once flips `confirmed` for the whole session, so re-asking on every portrait page in the same file would be noise once they've already said "yes, show it." `needsConfirmation` (Step 1-4 above) stays a pure, unit-tested helper over a full slide list; it isn't in this hot path (which only needs the single flagged slide's own `is_probably_notes_export`), but Task 16 can use it at file-open time to warn the user up front that a deck contains likely notes-export pages, before they ever reach one during the talk.

- [ ] **Step 6: Run frontend tests and build**

Run: `npm run test && npm run tauri build -- --debug`
Expected: PASS / build succeeds.

- [ ] **Step 7: Commit**

```bash
git add src/notes-export-guard.ts src/notes-export-guard.test.ts src/audience.html src/audience.ts
git commit -m "feat: block the audience screen behind a confirmation for likely notes-export PDFs"
```

---

## Task 16: File open flow and error surfacing

**Files:**
- Create: `src/open-presentation.ts`
- Test: `src/open-presentation.test.ts`
- Modify: `src/speaker.ts`

**Interfaces:**
- Consumes: Tauri commands `open_presentation` (Task 10), `loadThumbnails` (Task 14), the `#open-button`/`#error-banner`/`#filename` elements already built by Task 14's `speaker.html`.
- Produces: `export function pipelineErrorToUserMessage(rawError: string): string`, `export function openPresentationFlow(onError: (message: string) => void): Promise<{ filename: string } | null>`, wired to the existing "Open…" button.

- [ ] **Step 1: Write the failing test for the error-message mapping**

```typescript
// src/open-presentation.test.ts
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
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npm run test`
Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `pipelineErrorToUserMessage` and the open flow**

```typescript
// src/open-presentation.ts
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

export async function openPresentationFlow(onError: (message: string) => void): Promise<boolean> {
  const path = await open({
    multiple: false,
    filters: [{ name: "Presentations", extensions: ["pdf", "pptx", "pptm", "key"] }],
  });
  if (!path || Array.isArray(path)) return false;

  try {
    await invoke("open_presentation", { path });
    return true;
  } catch (e) {
    onError(pipelineErrorToUserMessage(String(e)));
    return false;
  }
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npm run test`
Expected: PASS.

- [ ] **Step 5: Add the dialog plugin dependency**

```bash
npm run tauri add dialog
```

This registers the `@tauri-apps/plugin-dialog` JS package and the matching Rust plugin/permissions in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`.

- [ ] **Step 6: Wire the "Open…" button and error banner already built in Task 14**

`#open-button` and `#error-banner` already exist in `src/speaker.html` (Task 14, with their real styling) — this step only wires behavior, it does not add markup. Also track and display the opened file's name, which the header currently shows as a static placeholder.

```typescript
// src/speaker.ts (add; loadThumbnails() is already defined in this same file
// from Task 14 Step 6, so only openPresentationFlow needs a new import)
import { openPresentationFlow } from "./open-presentation";

const errorBanner = document.getElementById("error-banner")!;
const openButton = document.getElementById("open-button")!;
const filenameEl = document.getElementById("filename")!;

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

`openPresentationFlow`'s return value needs to carry the filename back (Step 3's version only returned `boolean`) — update it:

```typescript
// src/open-presentation.ts (revise openPresentationFlow's return type)
export async function openPresentationFlow(
  onError: (message: string) => void
): Promise<{ filename: string } | null> {
  const path = await open({
    multiple: false,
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
```

This is the only place `loadThumbnails()` is called — thumbnails load right after a successful open, and there is nothing to load before a file is opened.

- [ ] **Step 7: Run frontend tests and build**

Run: `npm run test && npm run tauri build -- --debug`
Expected: PASS / build succeeds.

- [ ] **Step 8: Commit**

```bash
git add src/open-presentation.ts src/open-presentation.test.ts src/speaker.ts src-tauri/Cargo.toml src-tauri/tauri.conf.json package.json
git commit -m "feat: add file-open flow with dialog plugin and mapped error messages"
```

---

## Task 17: Manual QA pass

No new code. This is the checklist the spec explicitly calls out as needing real hardware rather than automated tests. Run through it on an actual MacBook with a real external display/projector and a real Keynote install, and record the outcome of each row (pass/fail + note) in this file before considering the plan done.

**Files:**
- Modify: this plan file (append results under each row once run)

- [ ] **Step 1: Dual-monitor startup**

Connect an external display before launching the built `.app` (not `tauri dev`, to match the real distribution artifact). Confirm: audience window appears fullscreen on the external display, speaker window appears on the built-in display, no window flashes at the wrong position first.

- [ ] **Step 2: Single-monitor rehearsal mode**

Launch with only the built-in display connected. Confirm: both windows appear side by side on the one screen, neither fullscreen, and both are usable (readable text, clickable thumbnails).

- [ ] **Step 3: Hot-plug during a live show**

With a presentation open and mid-show, physically unplug the external display cable and reconnect it. Confirm: within a few seconds, the audience window reappears fullscreen on the external display without restarting the app or losing the current slide index.

- [ ] **Step 4: Real Keynote autoexport**

With Keynote actually installed, open a real `.key` file end to end. Confirm: the one-time Automation permission prompt appears and, once granted, the file converts and displays correctly. Then rename/move Keynote temporarily (or test on a machine without it) and confirm opening a `.key` file gives the "Keynote не установлен" message from Task 16 instead of crashing.

- [ ] **Step 5: Real pptx files from the Task 1 spike fixtures**

Open each fixture gathered in Task 1 through the actual app (not the spike binary) and confirm the transition/layout behavior observed in the spike still holds through the full pipeline (notes extraction, thumbnail grid, keyboard navigation all working together, not just the raw HTML in a browser tab). Since the spike found no real-world GIF fixture, separately create or find at least one pptx with an embedded (non-video) animated GIF and confirm it actually animates on both the audience and speaker windows through `pptx2html-core`'s normal image-embedding path — this was the one gap Tasks 7/8 did not build a compensating overlay for, on the assumption that it already works; if it doesn't animate, that assumption was wrong and needs a Task 7-style overlay for GIFs too (extract the GIF bytes and composite as a real `<img>` overlay, the same pattern already used for video).

- [ ] **Step 6: Video and chart overlays on real files**

Using a real pptx with embedded video (e.g. the `EmbeddedVideo.pptx`-style fixture from the Task 1 spike, or any real deck with a video pasted in) and a real pptx with a chart (e.g. `nasa-sewp-eastcoast.pptx` from the spike), confirm: the video overlay is positioned correctly over the slide and actually plays with controls, and the chart overlay shows a real redrawn bar chart (for a compatible single-series bar chart) positioned correctly, or the original inert placeholder for chart types Task 8 doesn't cover (pie, line, multi-series) — check that the placeholder and the overlay don't visually double up in the same spot.

- [ ] **Step 7: PDF notes-export confirmation**

Export a real "notes pages" PDF from PowerPoint or Keynote and open it. Confirm the blocking overlay appears on the audience window before anything shows, and that confirming once does not re-prompt for the rest of that deck. Then open an ordinary landscape PDF and confirm no overlay appears at all.

- [ ] **Step 8: Keyboard navigation with a real presentation remote**

If a physical presentation clicker is available, use it instead of the keyboard directly to advance/retreat slides, confirming it does in fact emulate arrow/PageUp-Down keys as assumed in the spec.

- [ ] **Step 9: Record results and commit**

Fill in pass/fail and notes for each step above directly in this file, then:

```bash
git add docs/superpowers/plans/2026-08-24-presenter-view.md
git commit -m "docs: record manual QA pass results for presenter-view v1"
```

If any step fails, treat it as a bug against the relevant earlier task rather than closing this plan — fix it, re-run the failed step, and only then commit the results.
