# Presenter Kit Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a macOS Tauri app that opens a PDF/PPTX/PPTM/KEY presentation and drives two windows — a fullscreen audience view on the external display and a speaker view (next slide, notes, timer, thumbnail grid) on the built-in display.

**Architecture:** Rust core (Tauri) owns the conversion pipeline, presentation state, and window/monitor management; a thin HTML/TS UI layer renders whatever the core emits (a base64 PNG for PDF slides, or a self-contained HTML fragment for PPTX slides) into an identical `<div>` in both windows.

**Tech Stack:** Rust, Tauri v2, `pdfium-render` (static-linked Pdfium), `pptx2html-core` (git dependency, crate `pptx2html-core` from `kim62210/pptx2html-turbo` tag `v2.0.1`), `quick-xml` + `zip` for notes extraction, TypeScript (no framework — vanilla DOM) for the two windows, Vitest for frontend unit tests.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-08-24-presenter-view-design.md` (rev. commit `06d459c`).
- Supported formats in v1: `.pdf`, `.pptx`, `.pptm`, `.key`. No `.odp`, no LibreOffice anywhere in the codebase.
- No fallback conversion path for `.pptx`/`.pptm` — a `pptx2html-core` failure is a terminal error surfaced to the user, not retried through another converter.
- Navigation is keyboard-only (arrows, PageUp/PageDown, space). No network/remote-control code in v1.
- Build-animations inside a single slide are not implemented — a slide's elements render fully visible immediately; `pptx2html-core`'s in-slide click/timing JS is not wired into our navigation.
- Distribution is direct (`.dmg`, Developer ID notarized), not Mac App Store — this is what makes the Keynote AppleScript automation viable; do not add Mac App Store sandboxing entitlements.
- Timer is a simple count-up from zero starting at the first slide shown — no duration input, no countdown mode.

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

For every `<fixture>.html` produced, open it in Safari/Chrome and manually check: does the layout resemble the original slide, does the GIF animate, does the embedded video have a visible player, are diagnostics/unresolved-element counts reported by the tool actually matching visible glitches (missing shapes, wrong colors)? Also open the browser dev tools and inspect any slide that had a click-to-reveal bullet animation in the original file **before clicking anything** — note whether the bullet element is already visible or hidden (`opacity: 0`, `visibility: hidden`, `display: none`, or something else) in that pre-click state. Task 11 needs this: it force-reveals elements left hidden by an unclicked entrance animation, and the exact inline-style pattern it clears must match what you observe here.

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

Both windows start hidden (`visible: false`) — Task 9 shows them once monitor roles are decided, instead of them flashing at their default position first.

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

- [ ] **Step 4: Vendor a static Pdfium library for macOS**

Download the static `arm64`/`x86_64` macOS Pdfium build from `https://github.com/bblanchon/pdfium-binaries/releases` (the `pdfium-mac-*` artifact) and place the extracted `lib/libpdfium.a` and `include/` under `vendor/pdfium/<arch>/`. Document the exact release version used:

```markdown
<!-- vendor/pdfium/README.md -->
# Vendored Pdfium

Static library from https://github.com/bblanchon/pdfium-binaries/releases,
release `<fill in exact tag used>`, artifacts `pdfium-mac-arm64.tgz` and
`pdfium-mac-x64.tgz`. Extracted `lib/libpdfium.a` into `arm64/` and `x64/`
respectively. Re-vendor by re-downloading the same release for both
architectures if Pdfium needs to be upgraded.
```

- [ ] **Step 5: Wire the static lib path into the build**

```rust
// src-tauri/build.rs
fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let lib_dir = match arch.as_str() {
        "aarch64" => "vendor/pdfium/arm64",
        "x86_64" => "vendor/pdfium/x64",
        other => panic!("unsupported architecture for vendored Pdfium: {other}"),
    };
    println!("cargo:rustc-link-search=native={lib_dir}");
    tauri_build::build();
}
```

```toml
# src-tauri/Cargo.toml (relevant excerpt)
[build-dependencies]
tauri-build = { version = "2", features = [] }

[dependencies]
tauri = { version = "2", features = [] }
pdfium-render = { version = "0.9", features = ["static"] }
```

- [ ] **Step 6: Verify the app builds and launches with two empty windows**

Run: `npm install && npm run tauri dev`
Expected: the dev build compiles (confirms the vendored static Pdfium lib links correctly) and the app launches without crashing, even though both windows stay hidden (nothing calls `.show()` yet).

- [ ] **Step 7: Commit**

```bash
git add src-tauri package.json vite.config.ts src vendor
git commit -m "chore: scaffold Tauri v2 project with vendored static Pdfium"
```

---

## Task 3: Pipeline error type and format detection

**Files:**
- Create: `src-tauri/src/pipeline/mod.rs`
- Test: `src-tauri/src/pipeline/mod.rs` (inline `#[cfg(test)]` module)
- Modify: `src-tauri/src/main.rs:1` (add `mod pipeline;`)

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
// src-tauri/src/main.rs (add near the top)
mod pipeline;
```

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/main.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: add pipeline error type and format detection"
```

---

## Task 4: PDF rendering and notes-export heuristic

**Files:**
- Create: `src-tauri/src/deck.rs`
- Create: `src-tauri/src/pipeline/pdf.rs`
- Test: `src-tauri/src/pipeline/pdf.rs` (inline)
- Modify: `src-tauri/src/main.rs` (add `mod deck;`)
- Modify: `src-tauri/Cargo.toml` (add `image`, dev-dependency `printpdf`)

**Interfaces:**
- Consumes: `pipeline::PipelineError` (Task 3).
- Produces: `pub enum SlideContent { Image { base64_png: String }, Html { markup: String } }`, `pub struct Slide { pub content: SlideContent, pub notes: Option<String>, pub is_probably_notes_export: bool }`, `pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError>`, `pub fn is_portrait(width_pts: f32, height_pts: f32) -> bool`.

- [ ] **Step 1: Define the shared `Slide`/`SlideContent` types**

```rust
// src-tauri/src/deck.rs
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum SlideContent {
    Image { base64_png: String },
    Html { markup: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct Slide {
    pub content: SlideContent,
    pub notes: Option<String>,
    pub is_probably_notes_export: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Deck {
    pub slides: Vec<Slide>,
}
```

```rust
// src-tauri/src/main.rs (add)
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

```rust
use base64::{engine::general_purpose::STANDARD, Engine};
use pdfium_render::prelude::*;

pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let pdfium = Pdfium::new(
        Pdfium::bind_to_statically_linked_library()
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?,
    );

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

- [ ] **Step 7: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::pdf::tests`
Expected: all tests PASS.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/deck.rs src-tauri/src/pipeline/pdf.rs src-tauri/src/main.rs
git commit -m "feat: render PDF pages to slides via static Pdfium, flag notes-export pages"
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
    let mut reader = Reader::from_str(notes_xml);
    reader.config_mut().trim_text(true);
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

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd src-tauri && cargo test pipeline::notes::tests`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/pipeline/notes.rs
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
        let opts = ConversionOptions {
            slide_indices: Some(vec![i]),
            ..Default::default()
        };
        let result = convert_file_with_options_metadata(path, &opts)
            .map_err(|e| PipelineError::PptxConversionFailed(format!("slide {i}: {e}")))?;

        slides.push(Slide {
            content: SlideContent::Html { markup: result.html },
            notes: notes.get(i).cloned().flatten(),
            is_probably_notes_export: false,
        });
    }

    Ok(slides)
}
```

- [ ] **Step 5: Wire the module and run tests to verify they pass**

```rust
// src-tauri/src/pipeline/mod.rs (add)
pub mod notes;
pub mod pdf;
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

## Task 7: Keynote autoexport and pipeline orchestration

**Files:**
- Create: `src-tauri/src/pipeline/keynote.rs`
- Test: `src-tauri/src/pipeline/keynote.rs` (inline, `is_keynote_installed` only — export itself is manual, see Task 15)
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
Expected: PASS. These exercise the real `Path::exists()` check against a directory this test controls (created and known-missing), not against whether Keynote happens to be installed on the machine running the suite — the actual "is Keynote there" behavior against a real install is exercised manually in Task 15.

- [ ] **Step 3: Implement `export_key_to_pptx`**

```rust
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
        path.display(),
        out_path.display()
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

```rust
// src-tauri/src/main.rs (add)
mod pipeline; // already present from Task 3 — no change needed if already added
```

- [ ] **Step 5: Run the full pipeline test suite to verify nothing broke**

Run: `cd src-tauri && cargo test pipeline::`
Expected: all tests across Tasks 3-7 PASS.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/pipeline/keynote.rs src-tauri/src/pipeline/mod.rs
git commit -m "feat: add Keynote AppleScript autoexport and wire pipeline dispatch"
```

---

## Task 8: Presentation state machine and Tauri commands

**Files:**
- Create: `src-tauri/src/presentation.rs`
- Test: `src-tauri/src/presentation.rs` (inline)
- Create: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/main.rs` (register commands, managed state)

**Interfaces:**
- Consumes: `deck::Deck` (Task 4), `pipeline::convert` (Task 7).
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

- [ ] **Step 6: Register commands and managed state in `main.rs`**

```rust
// src-tauri/src/main.rs
mod commands;
mod deck;
mod pipeline;
mod presentation;

fn main() {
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
git add src-tauri/src/presentation.rs src-tauri/src/commands.rs src-tauri/src/main.rs src-tauri/src/deck.rs
git commit -m "feat: add presentation state machine and Tauri navigation commands"
```

---

## Task 9: Monitor role assignment and window placement

**Files:**
- Create: `src-tauri/src/windows.rs`
- Test: `src-tauri/src/windows.rs` (inline — pure `choose_roles` logic only)
- Modify: `src-tauri/src/main.rs` (call `windows::setup(&app)` in `.setup()`)

**Interfaces:**
- Consumes: nothing from earlier tasks (standalone module), used by Task 8's commands only indirectly (windows exist before `open_presentation` is called).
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
// src-tauri/src/main.rs
mod windows;

fn main() {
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
Expected: with only the built-in display connected, both windows appear side by side on it (rehearsal mode). Connecting an external display and relaunching should be verified manually in Task 15 — this step only confirms today's single-screen dev machine behaves correctly.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/src/windows.rs src-tauri/src/main.rs
git commit -m "feat: assign audience/speaker windows to monitors by built-in heuristic"
```

---

## Task 10: Live hot-plug re-layout

**Files:**
- Modify: `src-tauri/src/windows.rs`

**Interfaces:**
- Consumes: `windows::{choose_roles, apply_plan, current_monitors}` (Task 9).
- Produces: `pub fn watch_for_display_changes(app: AppHandle)` — spawned once at startup, runs for the app's lifetime.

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

`MonitorInfo` and `WindowPlan` already derive `PartialEq` (Task 9), so `Vec<MonitorInfo>` comparison and the `Ord`-free equality check above work without further changes.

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
Expected: with an external display connected, unplugging and replugging it within ~2-3 seconds causes the audience window to reappear fullscreen on the reconnected display without restarting the app. Record this as a manual QA item in Task 15 rather than re-verifying here every time.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/windows.rs
git commit -m "feat: re-layout windows automatically when displays are hot-plugged"
```

---

## Task 11: Shared slide renderer and audience window

**Files:**
- Create: `src/shared/render-slide.ts`
- Create: `src/shared/types.ts`
- Test: `src/shared/render-slide.test.ts`
- Modify: `src/audience.html`
- Create: `src/audience.ts`
- Modify: `package.json` (add `vitest`, `jsdom`)
- Modify: `vite.config.ts` (add `test` config)

**Interfaces:**
- Consumes: `SlideChangedPayload` shape from Task 8 (`{ current, next, current_index, slide_count, elapsed_seconds }`, where `current`/`next` are `{ content: { kind: "Image", base64_png } | { kind: "Html", markup }, notes, is_probably_notes_export }`).
- Produces: `export function renderSlideInto(container: HTMLElement, slide: SlideLike | null): void`.

- [ ] **Step 1: Define the shared TS types matching the Rust payload**

```typescript
// src/shared/types.ts
export type SlideContent =
  | { kind: "Image"; base64_png: string }
  | { kind: "Html"; markup: string };

export interface SlideLike {
  content: SlideContent;
  notes: string | null;
  is_probably_notes_export: boolean;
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
    };

    renderSlideInto(container, slide);

    const paragraphs = container.querySelectorAll("p");
    expect(paragraphs[0].style.opacity).toBe("1");
    expect(paragraphs[1].style.display).toBe("");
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
import type { SlideLike } from "./types";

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

## Task 12: Speaker window — next slide, notes, timer, thumbnails, keyboard navigation

**Files:**
- Create: `src/shared/keymap.ts`
- Test: `src/shared/keymap.test.ts`
- Modify: `src/speaker.html`
- Create: `src/speaker.ts`

**Interfaces:**
- Consumes: `renderSlideInto` (Task 11), `SlideChangedPayload`/`SlideLike` (Task 11), Tauri commands `next_slide`/`prev_slide`/`go_to_slide` (Task 8).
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

```html
<!-- src/speaker.html -->
<!doctype html>
<html>
  <head><meta charset="utf-8" /><title>Speaker</title></head>
  <body>
    <div id="timer">00:00</div>
    <div id="next-slide-label">Next</div>
    <div id="next-slide"></div>
    <div id="notes"></div>
    <div id="thumbnails"></div>
    <script type="module" src="/speaker.ts"></script>
  </body>
</html>
```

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
  const { current, next, current_index, elapsed_seconds } = event.payload;
  renderSlideInto(nextSlideEl, next);
  notesEl.textContent = current.notes ?? "";
  timerEl.textContent = formatElapsed(elapsed_seconds);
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
// src-tauri/src/main.rs (add to invoke_handler list)
commands::get_deck_summary,
```

```typescript
// src/speaker.ts (add near the top; exported so Task 14's open-file flow can
// call it once a presentation has actually been opened — this task only
// defines it, since there is nothing to load thumbnails for until Task 14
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
git add src/shared/keymap.ts src/shared/keymap.test.ts src/speaker.html src/speaker.ts src-tauri/src/commands.rs src-tauri/src/presentation.rs src-tauri/src/main.rs
git commit -m "feat: build speaker window with next slide, notes, timer, thumbnails, keyboard nav"
```

---

## Task 13: PDF notes-export blocking confirmation

**Files:**
- Modify: `src-tauri/src/commands.rs`
- Modify: `src/audience.ts`
- Create: `src/notes-export-guard.ts`
- Test: `src/notes-export-guard.test.ts`

**Interfaces:**
- Consumes: `Slide.is_probably_notes_export` (Task 4), `renderSlideInto` (Task 11).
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

```html
<!-- src/audience.html (replace body) -->
<body style="margin:0;background:black;overflow:hidden;">
  <div id="stage" style="width:100vw;height:100vh;"></div>
  <div id="notes-export-overlay" style="display:none;position:fixed;inset:0;background:rgba(0,0,0,0.9);color:white;
       display:flex;flex-direction:column;align-items:center;justify-content:center;font-family:sans-serif;gap:1rem;">
    <p>Этот PDF похож на экспорт с заметками докладчика.<br/>Показать всё равно?</p>
    <button id="notes-export-confirm">Показать</button>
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
  renderSlideInto(stage, pendingSlide);
});

async function showSlide(slide: SlideLike): Promise<void> {
  if (slide.is_probably_notes_export && !confirmed) {
    const deck = await invoke<SlideLike[]>("get_deck_summary");
    if (needsConfirmation(deck)) {
      pendingSlide = slide;
      overlay.style.display = "flex";
      return;
    }
  }
  renderSlideInto(stage, slide);
}

listen<SlideChangedPayload>("slide-changed", (event) => {
  void showSlide(event.payload.current);
});
```

The confirmation is asked once per deck (the `confirmed` flag), not once per slide, since re-asking on every portrait page in the same file would be noise once the docent has already said "yes, show it".

- [ ] **Step 6: Run frontend tests and build**

Run: `npm run test && npm run tauri build -- --debug`
Expected: PASS / build succeeds.

- [ ] **Step 7: Commit**

```bash
git add src/notes-export-guard.ts src/notes-export-guard.test.ts src/audience.html src/audience.ts
git commit -m "feat: block the audience screen behind a confirmation for likely notes-export PDFs"
```

---

## Task 14: File open flow and error surfacing

**Files:**
- Create: `src/open-presentation.ts`
- Test: `src/open-presentation.test.ts`
- Modify: `src/speaker.html`
- Modify: `src/speaker.ts`

**Interfaces:**
- Consumes: Tauri commands `open_presentation` (Task 8), `loadThumbnails` (Task 12).
- Produces: `export function pipelineErrorToUserMessage(rawError: string): string`, an "Open…" button in the speaker window wired to Tauri's file dialog.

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

- [ ] **Step 6: Wire an "Open…" button and error banner into the speaker window**

```html
<!-- src/speaker.html (add near the top of body) -->
<button id="open-button">Открыть презентацию…</button>
<div id="error-banner" style="display:none;color:red;"></div>
```

```typescript
// src/speaker.ts (add; loadThumbnails() is already defined in this same file
// from Task 12 Step 6, so only openPresentationFlow needs a new import)
import { openPresentationFlow } from "./open-presentation";

const errorBanner = document.getElementById("error-banner")!;
const openButton = document.getElementById("open-button")!;

openButton.addEventListener("click", () => {
  void openPresentationFlow((message) => {
    errorBanner.textContent = message;
    errorBanner.style.display = "block";
  }).then((opened) => {
    if (opened) {
      errorBanner.style.display = "none";
      void loadThumbnails();
    }
  });
});
```

This is the only place `loadThumbnails()` is called — thumbnails load right after a successful open, and there is nothing to load before a file is opened.

- [ ] **Step 7: Run frontend tests and build**

Run: `npm run test && npm run tauri build -- --debug`
Expected: PASS / build succeeds.

- [ ] **Step 8: Commit**

```bash
git add src/open-presentation.ts src/open-presentation.test.ts src/speaker.html src/speaker.ts src-tauri/Cargo.toml src-tauri/tauri.conf.json package.json
git commit -m "feat: add file-open flow with dialog plugin and mapped error messages"
```

---

## Task 15: Manual QA pass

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

With Keynote actually installed, open a real `.key` file end to end. Confirm: the one-time Automation permission prompt appears and, once granted, the file converts and displays correctly. Then rename/move Keynote temporarily (or test on a machine without it) and confirm opening a `.key` file gives the "Keynote не установлен" message from Task 14 instead of crashing.

- [ ] **Step 5: Real pptx files from the Task 1 spike fixtures**

Open each fixture gathered in Task 1 through the actual app (not the spike binary) and confirm the GIF/video/transition behavior observed in the spike still holds through the full pipeline (notes extraction, thumbnail grid, keyboard navigation all working together, not just the raw HTML in a browser tab).

- [ ] **Step 6: PDF notes-export confirmation**

Export a real "notes pages" PDF from PowerPoint or Keynote and open it. Confirm the blocking overlay appears on the audience window before anything shows, and that confirming once does not re-prompt for the rest of that deck. Then open an ordinary landscape PDF and confirm no overlay appears at all.

- [ ] **Step 7: Keyboard navigation with a real presentation remote**

If a physical presentation clicker is available, use it instead of the keyboard directly to advance/retreat slides, confirming it does in fact emulate arrow/PageUp-Down keys as assumed in the spec.

- [ ] **Step 8: Record results and commit**

Fill in pass/fail and notes for each step above directly in this file, then:

```bash
git add docs/superpowers/plans/2026-08-24-presenter-view.md
git commit -m "docs: record manual QA pass results for presenter-view v1"
```

If any step fails, treat it as a bug against the relevant earlier task rather than closing this plan — fix it, re-run the failed step, and only then commit the results.
