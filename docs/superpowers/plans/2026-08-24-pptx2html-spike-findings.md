# pptx2html-core spike findings

Date: 2026-08-24

## Method and a real limitation up front

This spike ran headless (no macOS/browser available in this environment). Every
row below on "Visual fidelity", "GIF live?", "Video playable?" and "Pre-click
bullet state" was determined by **static inspection of the generated HTML** —
reading `<img>`/`<video>`/`<table>` markup, the embedded
`<script type="application/json" id="pptx2html-diagnostics">` and
`id="pptx2html-timing">` blocks, and comparing them against the source
`.pptx` XML (`unzip -p file.pptx ppt/slides/slideN.xml`) — **not** by opening
the files in Safari/Chrome and looking at them, as brief Step 3 originally
asked. This is a real gap versus what the brief wanted: things like exact
color rendering, font substitution quality, or whether a CSS `fade` animation
looks correct in motion cannot be confirmed this way. Everything below is
inferred from structure, and is flagged as such.

Public real-world `.pptx` files satisfying every property the brief wanted
(PowerPoint export + Google Slides export + Canva export, with GIF, video,
and transitions) could not be located without a browser or a Google/Canva
account (see the task-1-report.md for the full source-gathering trail). No
file with an embedded **GIF** was found in the sources searched — this
property is untested and is a documented gap, not a fabricated pass.

## Fixtures

| File | Provenance | Slides | Conversion result | Visual fidelity (static inspection only) | GIF live? | Video playable? | Pre-click bullet state | Notes |
|------|------------|--------|--------------------|------------------|-----------|------------------|------------------------|-------|
| `nasa-sewp-eastcoast.pptx` | Real: NASA SEWP industry-day deck, sewp.nasa.gov | 17 | OK | ok | n/a — no GIF in file | n/a — no video in file | n/a — no entrance animations in source | 1 chart falls back to inert placeholder, 1 table loses its named style |
| `nasa-earthdata-custsat2022.pptx` | Real: NASA Earthdata customer-satisfaction report, earthdata.nasa.gov | 49 | OK | bad | n/a — no GIF | n/a — no video | n/a — no entrance animations in source | **All 25 charts in this file render as a generic "Chart" placeholder icon, 0 rendered as real charts** — see Diagnostics section |
| `au.asn.aes...Maloney.pptx` | Real: AES 2011 Australia conference talk (via Apache POI's real-world test corpus, see report) | 28 | OK | ok | n/a | n/a | n/a — no entrance animations in source | 10 tables lose their named style (approximate tier) |
| `ca.ubc.cs...HowWeRefactor.pptx` | Real: UBC CS academic talk (POI corpus) | 28 | OK | ok | n/a | n/a | **n/a — see below, mechanism present but never triggered** | Only file where slide-to-slide transitions actually activated (see Diagnostics) |
| `ae.ac.uaeu...GeomLec1.pptx` | Real: UAE University lecture (POI corpus) | 14 | OK | ok | n/a | n/a | n/a — timing script never emitted despite 1 entrance node in source | 1 genuinely unresolved element (only file where `unresolved_elements.len() > 0`) |
| `aascu.org_hbcu_leadershipsummit_cooper_.pptx` | Real: AASCU HBCU Leadership Summit conference talk (POI corpus) | 16 | OK | ok | n/a | n/a | n/a — timing script never emitted despite `<p:transition>` in source | Highest raw diagnostic count (2189), but dominated by benign metadata (see Diagnostics) |
| `keyframes.pptx` | Provenance uncertain — sourced from Apache POI's public test-data corpus under a name suggesting it was added to test motion/keyframe animations; may not be an organically-authored deck | 28 | OK | **bad** | n/a | n/a | n/a — timing script never emitted despite `<p:transition>` + 1 entrance node in source | **0 `<img>` tags despite 4 embedded pictures in the source file** (see Diagnostics) |
| `ArtisticEffectSample.pptx` | Real vendor sample demonstrating PowerPoint's picture "artistic effects" feature (POI corpus) | 2 | OK | **bad** | n/a | n/a | n/a — no entrance animations in source | Same 0-images bug as `keyframes.pptx`; ironic given the file's whole purpose is to show off image-filter effects |
| `EmbeddedVideo.pptx` | Synthetic/test fixture (Apache POI test-data, explicitly named and built to exercise video embedding) — **not a real-world deck**, kept only because no real-world file with video could be sourced | 1 | OK | ok | n/a — no GIF | **no** | n/a — no entrance animations in source | Video renders as a static poster `<img>`, never a `<video>` element (see Diagnostics) |

All 9/9 files converted without a hard failure (`get_info` and
`convert_file_with_metadata` both succeeded, exit code 0, `cargo run
--release -- fixtures/` produced no failure list).

## Diagnostics — what the numbers actually mean

Raw diagnostic counts per file range from 306 to 3039. Aggregated across all
9 files (9,483 diagnostics total), 8,573 (90%) carry `support_tier:
"unparsed"` and the single code `OOXML_ELEMENT_UNSUPPORTED` accounts for
8,308 (87%) of all diagnostics. Read at face value this looks alarming, so it
was broken down by `qualified_element_name`. The dominant contributors are:

- Pure metadata noise with zero rendering impact: `a16:creationId` /
  `p14:creationId` (585), `p:tags`/`p:tag`/`p:tagLst` (189), `a:spLocks` /
  `a:graphicFrameLocks` (149), `p:sldLayoutId` (32) — all vendor GUIDs, shape
  lock flags, and custom-tag metadata that PowerPoint writes but never
  displays.
- Minor style-inheritance flags: `a:buClrTx`/`a:buFontTx`/`a:uFillTx`/`a:uLnTx`
  (bullet/underline "inherit from run" flags, ~300 total), `a:tabLst` (custom
  tab stops, 82), `a:lvl1pPr`..`a:lvl9pPr` (list-level style defaults in
  master text styles, ~300 total), `a:lumMod`/`a:shade` (gradient/duotone
  color modifiers, 77). These would cause subtle bullet-color/typography
  drift, not structural loss.
- One item that stood out as an actual layout risk: **`a:chOff`/`a:chExt`
  (264 combined occurrences)** — these define the child coordinate system
  inside a grouped shape (`<a:xfrm><a:chOff>...<a:chExt>...`). If
  unsupported, shapes nested in a PowerPoint "group" could render in the
  wrong position relative to each other. This could not be confirmed or
  ruled out without a browser — **flagged as an open risk for Task 6 to
  verify visually** on any fixture with grouped shapes.

So: the diagnostic *volume* is not itself evidence of failure — most of it is
noise. The specific codes below are the real findings.

### Charts: `CHART_STRUCTURE_UNSUPPORTED`

25 of 25 charts encountered (`nasa-earthdata-custsat2022.pptx`, a bar/bubble
chart-heavy report deck) and 1 of 1 in `nasa-sewp-eastcoast.pptx` rendered as
a generic placeholder — a small bar-chart icon plus the literal text "Chart",
with no data visualized:

```
"reason": "Chart direct rendering rejected: incompatible-axes; series=2,cache_points=22; preview_relationship=none"
```

`preview_relationship=none` means the source file had no cached preview
image PowerPoint could fall back to either. In this sample, **0 of 26 real
charts rendered as an actual chart.**

### Video: `DRAWINGML_MEDIA_CODEC_UNSUPPORTED`

The one video-containing fixture converts its embedded mp4 to a static
poster frame, never a `<video>`/`<source>` element:

```html
<img class="shape-image media-fallback media-poster" data-media-kind="video"
     data-media-fallback="unsupported-codec" ... src="data:image/png;base64,...">
```
```
"reason": "kind=video;failure=unsupported-codec;fallback=poster;identity=shape-2"
```

This reads as a general codec-decoding gap, not a one-off parsing bug against
this particular file — mp4/h.264 is the overwhelmingly common export format
for embedded video in real PowerPoint files, so this is very likely to
reproduce on any real deck with embedded video, not just this one.

### Slide-master/layout background images: silently dropped, no diagnostic

`keyframes.pptx` and `ArtisticEffectSample.pptx` both produced **zero**
`<img>` tags (and zero `background-image` CSS) despite containing real
embedded pictures. Tracing the relationship files showed why: in both files,
every embedded picture is referenced only from `slideMaster*.xml.rels` /
`slideLayout*.xml.rels` (i.e., used as a master/layout background image),
and neither file has a single `<p:pic>` shape on an actual slide. Actual
slide-content pictures (`<p:pic>` shapes), confirmed via the other 7 files,
render fine as real base64 `data:image/...` `<img>` tags. **Master/layout
background images specifically appear to be dropped, and — unlike every
other gap found in this spike — no diagnostic of any kind is emitted for it.**
This is the single most concerning finding: it is not surfaced by the tool's
own diagnostics, so a consumer cannot detect it programmatically.

### Animation timing: mechanism exists, never actually triggers on real files

`PRESENTATIONML_TIMING_FALLBACK` (447 occurrences total) is emitted for
animation nodes "outside the supported subset" — e.g. `p:animMotion`
(custom motion paths), `p:animScale`, and `p:animEffect` nodes that don't
meet a specific set of requirements: *"effect requires a click/with-previous/
after-previous trigger, a resolved slide-shape target, a supported effect,
and a finite duration from 1 through 10000 ms."*

The generated HTML does implement a real pre-click-hide mechanism for
entrance animations: elements can be targeted by
`[data-pptx-shape-id="..."]`, an inline CSS rule
`.shape[data-timing-initial=hidden]{visibility:hidden;opacity:0}` exists in
every file's `<style>` block, and a per-slide JSON blob
(`<script id="pptx2html-timing">`) drives a JS `run()` function that flips
`node.style.visibility`/`opacity` on click for effects in the supported
subset.

**In this 9-file sample, this mechanism was never actually populated.**
`ca.ubc...HowWeRefactor.pptx` has 107 `presetClass="entr"` (entrance
animation) nodes in its raw slide XML, yet its emitted
`pptx2html-timing` JSON shows `"groups":[]` for all 28 slides — every one
of those 107 nodes fell into the unsupported-subset fallback instead of
becoming an executable click-to-reveal group. `ae.ac.uaeu...GeomLec1.pptx`
and `keyframes.pptx` each have 1 entrance node in source XML but no
`pptx2html-timing` script was emitted for either file at all (i.e. not even
an empty one). Only `ca.ubc...HowWeRefactor.pptx` got a timing script, and
it contained only a **slide-to-slide fade transition** (real per-slide data:
`{"kind":"fade","duration":500}`, driven by a `hashchange` listener calling
`slide.animate([{opacity:0},{opacity:1}], ...)`) — no entrance/click-reveal
data. `nasa-earthdata-custsat2022.pptx`, `aascu...cooper.pptx`, and
`keyframes.pptx` all have `<p:transition>` elements in their raw slide XML,
but none of them got a `pptx2html-timing` script emitted either, so their
authored transitions do not appear to activate in the HTML output. No
consistent rule for what causes a timing script to be emitted at all could
be determined from black-box inspection.

**Direct answer to the brief's "pre-click bullet state" question:** across
this real-world sample, no shape ever ends up in the `data-timing-initial
="hidden"` (permanently-hidden) state — nothing gets stuck invisible. But
also, no click-to-reveal build ever actually works — animated bullets in
real decks render fully visible from slide load, i.e. the animation is
silently flattened rather than either working or breaking visibly. Task 11's
force-reveal logic (targeting `[data-timing-initial="hidden"]`) is correctly
aimed at the right attribute/CSS pattern, based on what the tool's own
generated stylesheet declares — but this spike could not exercise a real
file where that attribute actually gets applied to confirm the mechanism
end-to-end. Recommend Task 11 construct or find a minimal fixture with a
single supported click-triggered `appear`/`fade` effect (short duration,
resolved target, click trigger) to verify this in practice before relying on
it.

## Decision

**NO-GO** — do not proceed to Task 6 on the current understanding without
either revisiting scope or planning explicit compensating work. Three of the
four dynamic-content properties this spike was tasked to validate are
confirmed broken or unverified on real files, plus one silent (non-diagnosed)
visual-fidelity bug:

1. **GIF**: untested — no real-world fixture with a GIF could be sourced.
2. **Video**: confirmed broken — embedded video never becomes playable,
   always falls back to a static poster image (general codec-support gap,
   not a one-off).
3. **Charts**: confirmed broken — 0 of 26 real charts encountered rendered
   as an actual chart; all became a generic inert placeholder.
4. **Click-to-reveal animation**: confirmed non-functional on every real file
   in this sample — the supported-effect subset is narrow enough that no
   real deck's entrance animations qualified, even one with 107 timing
   nodes.
5. **Silent background-image loss**: master/layout background pictures
   disappear with no diagnostic raised — the one finding in this spike that
   the tool's own diagnostics system cannot help detect.

Weighed against this: the core static-content path (running text, slide-level
pictures placed via `<p:pic>`, tables as real `<table>` markup, basic shape
layout) held up across all 9 structurally diverse real files (multiple
PowerPoint eras and vendors — 2011-era conference exports through 2022
NASA reports) with **zero crashes or hard failures**, and the diagnostics
system, once its noise is filtered, is detailed and well-structured. That
part of the rendering strategy is sound.

**Recommendation:** re-open the design conversation on PPTX rendering before
starting Task 6, rather than building presenter-view features on the current
assumption that video/GIF/chart/animation content will render faithfully.
Concretely, one of:
- Scope presenter-kit v1 to treat pptx2html-core's output as "static slide
  content only" (text/images/tables), and explicitly design a separate,
  smaller mechanism for video/chart/animation (e.g. detect and surface these
  as known-unsupported regions in the UI) rather than trusting silent
  fallback.
- Evaluate whether an upstream fix or a different rendering approach is
  needed for the media-heavy surface before committing further code to this
  dependency.
- If product accepts static-only fidelity for v1 (no working video/GIF/
  animation, charts shown as an inert placeholder) and explicitly signs off
  on the silent-background-loss risk, the static-content path evidenced here
  is enough to build on — but that must be a deliberate scope call, not an
  assumption inherited silently from this spike.

A small representative real-world fixture (`nasa-sewp-eastcoast.pptx` — the
smallest real, non-crashing NASA deck, 496 KB, images + one chart + one
table) was still committed to `src-tauri/tests/fixtures/sample.pptx` per
Step 4, since Task 6's integration test needs a fixture to exist regardless
of this decision, and per the brief's instruction to stop here rather than
scaffold further work — this file is committed for that specific future test
need only, not as a signal that Task 6 should start now.
