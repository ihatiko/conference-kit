use super::archive::{self, Archive, RawMessage};
use super::render::images::render_image;
use super::render::shapes::{render_shape, SvgFragment};
use super::render::svg_doc::{assemble_svg, ConversionWarning};
use super::render::text::{font_width, render_text_block, split_into_runs, Align, RunStyle, StyledRun, TextBox};
use super::render::{builds, charts, rasterize, tables};
use super::{schema, slide_tree};
use schema::tsch::generated;
use crate::deck::{Slide, SlideContent};
use crate::pipeline::chart_render;
use crate::pipeline::PipelineError;
use base64::{engine::general_purpose::STANDARD, Engine};
use prost::Message;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// `message_type` ids as published by `dunhamsteve/iwork` in
/// `index/common.go` (the shared TSD/TSWP/TSCH/TST registry that
/// `index/keynote.go` falls through to) — all of these are *confirmed*
/// against that source, not guessed:
///
/// | id    | archive                       |
/// |-------|-------------------------------|
/// | 7     | `KN.PlaceholderArchive`       |
/// | 2011  | `TSWP.ShapeInfoArchive`       |
/// | 3004  | `TSD.ShapeArchive`            |
/// | 3005  | `TSD.ImageArchive`            |
/// | 3008  | `TSD.GroupArchive`            |
/// | 5021  | `TSCH.ChartDrawableArchive`   |
/// | 6000  | `TST.TableInfoArchive`        |
/// | 11006 | `TSP.PackageMetadata`         |
///
/// `KN.ShowArchive` (id 2) comes from `index/keynote.go`, same source as
/// `slide_tree`'s `KN.SlideArchive` (id 5).
///
/// Anything not listed here reaches the "skip element, warn" path rather
/// than aborting the slide — see `render_drawable`.
mod message_type {
    /// A shape that carries text. Keynote wraps `TSD.ShapeArchive` in this
    /// whenever the shape has a text storage attached, so plain `3004`
    /// shapes are the *untexted* ones.
    pub const PLACEHOLDER: u32 = 7;
    pub const SHAPE_INFO: u32 = 2011;
    pub const SHAPE: u32 = 3004;
    pub const IMAGE: u32 = 3005;
    pub const GROUP: u32 = 3008;
    pub const CHART_DRAWABLE: u32 = 5021;
    pub const CHART_AXIS_NON_STYLE: u32 = 5027;
    pub const TABLE_INFO: u32 = 6000;
    pub const PACKAGE_METADATA: u32 = 11006;
    pub const SHOW: u32 = 2;
    /// A texted shape's style: wraps `TSD.ShapeStyleArchive` as its `super`.
    pub const TSWP_SHAPE_STYLE: u32 = 2025;
    pub const TSD_SHAPE_STYLE: u32 = 3015;
    pub const TABLE_MODEL: u32 = 6001;
    pub const TILE: u32 = 6002;
    pub const TABLE_STYLE: u32 = 6003;
    pub const CELL_STYLE: u32 = 6004;
    pub const TABLE_DATA_LIST: u32 = 6005;
    pub const HEADER_STORAGE_BUCKET: u32 = 6006;
    /// `KN.DocumentArchive`: where the deck's locale lives, for table formats.
    pub const DOCUMENT: u32 = 1;
}

/// `TSCH.ChartArchive` has no `message_type` of its own: it is a proto2
/// extension field on `TSCH.ChartDrawableArchive`
/// (`extend .TSCH.ChartDrawableArchive { optional .TSCH.ChartArchive unity = 10000; }`,
/// see `TSCHArchives.proto`). prost has no extension support, so the field's
/// bytes are lifted out of the raw payload by hand — see `extension_bytes`.
const CHART_ARCHIVE_EXTENSION_FIELD: u32 = 10000;

/// TSCH's style archives (series, axis, chart) carry their properties the
/// same way: as a `TSCH.Generated` message in extension field 10000.
const STYLE_PROPERTIES_EXTENSION_FIELD: u32 = 10000;

/// Chart raster resolution in px per slide point: the chart is embedded as
/// an image and rasterized a second time with the slide.
const CHART_SCALE: f32 = 2.0;
/// Label size when the chart's axis style names none.
const DEFAULT_CHART_LABEL_SIZE: f32 = 18.0;

/// A size a real slide can have. The raster height follows the aspect
/// ratio, so a file claiming 0.01×1000 pt would ask for a ~2-billion-pixel
/// tall image; anything outside these bounds is treated as no size at all.
fn is_slide_size(w: f32, h: f32) -> bool {
    (1.0..=100_000.0).contains(&w) && (1.0..=100_000.0).contains(&h) && (0.1..=10.0).contains(&(w / h))
}

/// Tables beyond these are not slide content, and their sizes come from the
/// file: a crafted row count would otherwise allocate gigabytes.
const MAX_TABLE_ROWS: u32 = 10_000;
const MAX_TABLE_COLUMNS: u32 = 1_000;

/// The longest side, in pixels, a chart is rasterized at; larger charts
/// render at a lower scale instead of a bigger image.
const MAX_CHART_PX: f32 = 8192.0;

/// Keynote's own default 16:9 slide canvas, used only when the deck carries
/// no readable `KN.ShowArchive`.
const DEFAULT_SLIDE_SIZE: (f32, f32) = (1024.0, 576.0);

/// Output resolution, matching `pdf.rs`'s `set_target_width(1920)`. A slide's
/// own coordinate space is Keynote layout points (~1024 wide), which would
/// look visibly soft next to a PDF-imported deck on a retina display.
const TARGET_WIDTH_PX: u32 = 1920;

/// Guards style inheritance against a corrupt file whose parents form a cycle.
const MAX_STYLE_DEPTH: usize = 32;

/// Renders every slide of a `.key` package to one PNG per build step, with
/// no dependency on Keynote.app being installed.
///
/// Errors split into two kinds, and callers must keep them apart:
/// `KeynoteSchemaUnrecognized` means the file's envelope could not be
/// parsed at all (not a zip, no `.iwa`, no slides) and the caller may fall
/// back to another route; every other error is a genuine failure of a file
/// we *did* recognize and must surface as-is.
pub fn render_keynote_native(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    render_at_width(path, TARGET_WIDTH_PX)
}

/// The width is a parameter only so tests can render postage stamps: a
/// debug-build resvg pass over a full 1920x1080 frame is slow enough, and
/// enough of a CPU hog, to matter when the whole suite runs in parallel.
fn render_at_width(path: &Path, target_width_px: u32) -> Result<Vec<Slide>, PipelineError> {
    let archive = archive::open(path)?;
    let nodes = slide_tree::slides(&archive)?;

    // Zero slides out of a file we could otherwise unpack means the slide
    // tree isn't where (or what) we think it is — that is exactly the
    // "unrecognized schema" case the Keynote.app fallback exists for, not a
    // legitimately empty deck.
    if nodes.is_empty() {
        return Err(PipelineError::KeynoteSchemaUnrecognized(
            "no KN.SlideArchive messages found in .key package".into(),
        ));
    }

    let renderer = Renderer::new(path, &archive);
    let (width, height) = renderer.slide_size;
    let px_width = target_width_px;
    let px_height = (target_width_px as f32 * height / width).round().max(1.0) as u32;

    let render_slide = |node: &slide_tree::SlideNode| -> Result<Slide, PipelineError> {
        let frame_sets = builds::frames(&archive, node);
        let mut base64_pngs = Vec::with_capacity(frame_sets.len());
        let background = renderer.background(node)?;
        for visible in &frame_sets {
            let mut fragments = vec![Ok(background.clone())];
            fragments.extend(renderer.frame_fragments(node, visible)?);
            // The SVG stays in the slide's own layout points; rasterize()
            // scales it to the output resolution.
            let (svg, _warnings) = assemble_svg(&fragments, width, height);
            let png = rasterize::rasterize(&svg, px_width, px_height)?;
            base64_pngs.push(STANDARD.encode(png));
        }
        Ok(Slide {
            content: SlideContent::ImageFrames { base64_pngs },
            notes: slide_tree::resolve_note_text(&archive, node.note_ref),
            is_probably_notes_export: false,
            overlays: Vec::new(),
        })
    };
    crate::pipeline::in_parallel(&nodes, render_slide).into_iter().collect()
}


struct Renderer<'a> {
    key_path: &'a Path,
    /// First message per identifier. One `TSP.ArchiveInfo` envelope can
    /// declare several payloads that all inherit its identifier, so the map
    /// deliberately keeps the first — the same message `.iter().find()`
    /// would have returned in `slide_tree::resolve_note_text`, just without
    /// the linear scan per lookup.
    by_id: HashMap<u64, &'a RawMessage>,
    /// `TSP.DataReference` identifier -> file name inside the package's
    /// `Data/` directory, from `TSP.PackageMetadata.datas`.
    data_files: HashMap<u64, String>,
    /// The package's zip, opened at the first picture and shared by the
    /// slides rendering in parallel.
    package: std::sync::Mutex<Option<zip::ZipArchive<std::fs::File>>>,
    slide_size: (f32, f32),
}

impl<'a> Renderer<'a> {
    fn new(key_path: &'a Path, archive: &'a Archive) -> Self {
        let mut by_id: HashMap<u64, &RawMessage> = HashMap::new();
        for message in &archive.messages {
            by_id.entry(message.identifier).or_insert(message);
        }

        let data_files = archive
            .messages
            .iter()
            .filter(|m| m.message_type == message_type::PACKAGE_METADATA)
            .filter_map(|m| schema::tsp::PackageMetadata::decode(m.payload.as_slice()).ok())
            .flat_map(|metadata| metadata.datas)
            .map(|data| {
                let name = data.file_name.unwrap_or(data.preferred_file_name);
                (data.identifier, name)
            })
            .collect();

        let slide_size = archive
            .messages
            .iter()
            .filter(|m| m.message_type == message_type::SHOW)
            .find_map(|m| schema::kn::ShowArchive::decode(m.payload.as_slice()).ok())
            .map(|show| (show.size.width, show.size.height))
            .filter(|&(w, h)| is_slide_size(w, h))
            .unwrap_or(DEFAULT_SLIDE_SIZE);

        Self { key_path, by_id, data_files, slide_size, package: std::sync::Mutex::new(None) }
    }

    fn decode<T: Message + Default>(&self, id: u64) -> Option<T> {
        T::decode(self.by_id.get(&id)?.payload.as_slice()).ok()
    }

    /// `decode`, but only from a message of the expected type: protobuf
    /// decodes almost any payload as almost any message.
    fn decode_as<T: Message + Default>(&self, id: u64, message_type: u32) -> Option<T> {
        let message = self.by_id.get(&id).filter(|m| m.message_type == message_type)?;
        T::decode(message.payload.as_slice()).ok()
    }

    /// Fragments for one build frame, in the slide's own z-order:
    /// `node.drawable_refs` is the authoritative back-to-front ordering, and
    /// `visible` (a `HashSet`, so unordered) only says which of them this
    /// frame shows.
    fn frame_fragments(
        &self,
        node: &slide_tree::SlideNode,
        visible: &HashSet<u64>,
    ) -> Result<Vec<Result<SvgFragment, ConversionWarning>>, PipelineError> {
        let mut fragments = Vec::new();
        for drawable_ref in node.drawable_refs.iter().filter(|id| visible.contains(id)) {
            self.render_drawable(*drawable_ref, 0, &mut fragments)?;
        }
        Ok(fragments)
    }

    /// Two different kinds of "this element did not render", deliberately
    /// kept apart:
    ///
    /// * A `ConversionWarning` pushed into `out` means **we do not support
    ///   this kind of element** — an unknown `message_type`, or a table we
    ///   have no schema for. Skipping it is the correct, honest outcome and
    ///   the rest of the slide still renders.
    /// * A returned `Err` means **we recognized the element, tried to build
    ///   it, and failed** — a malformed payload, an unreadable image, a
    ///   chart that would not draw. That is a real conversion failure and
    ///   must reach the user, not leave a silently incomplete slide behind
    ///   a line on stderr.
    ///
    /// Groups nest, so a drawable can expand into several fragments; `depth`
    /// guards against a corrupt file whose group references form a cycle.
    fn render_drawable(
        &self,
        id: u64,
        depth: u32,
        out: &mut Vec<Result<SvgFragment, ConversionWarning>>,
    ) -> Result<(), PipelineError> {
        const MAX_GROUP_DEPTH: u32 = 16;

        let Some(message) = self.by_id.get(&id) else {
            return Err(PipelineError::KeynoteRenderFailed(format!(
                "slide references drawable {id}, which is not in the archive"
            )));
        };

        match message.message_type {
            message_type::SHAPE => out.push(Ok(self.render_plain_shape(id)?)),
            message_type::SHAPE_INFO => {
                let info = self.decode::<schema::tswp::ShapeInfoArchive>(id).ok_or_else(|| {
                    PipelineError::KeynoteRenderFailed(format!(
                        "drawable {id} is not a decodable TSWP.ShapeInfoArchive"
                    ))
                })?;
                self.render_shape_with_text(id, &info, out)?
            }
            // A title or body placeholder: a text shape like any other.
            // Hidden placeholders are not in the slide's drawables at all.
            message_type::PLACEHOLDER => {
                let placeholder = self.decode::<schema::kn::PlaceholderArchive>(id).ok_or_else(|| {
                    PipelineError::KeynoteRenderFailed(format!(
                        "drawable {id} is not a decodable KN.PlaceholderArchive"
                    ))
                })?;
                self.render_shape_with_text(id, &placeholder.super_, out)?
            }
            message_type::IMAGE => out.push(Ok(self.render_image_drawable(id)?)),
            message_type::CHART_DRAWABLE => out.push(Ok(self.render_chart(id, message)?)),
            message_type::GROUP => {
                if depth >= MAX_GROUP_DEPTH {
                    return Err(PipelineError::KeynoteRenderFailed(format!(
                        "group {id} nested deeper than {MAX_GROUP_DEPTH} levels"
                    )));
                }
                let group = self.decode::<schema::tsd::GroupArchive>(id).ok_or_else(|| {
                    PipelineError::KeynoteRenderFailed(format!(
                        "drawable {id} is not a decodable TSD.GroupArchive"
                    ))
                })?;
                let children: Vec<_> = group.children.iter().filter_map(|c| self.drawable_frame(c.identifier)).collect();
                let transform = group_transform(group.super_.geometry.as_ref(), &children);
                out.push(Ok(SvgFragment(format!(r#"<g transform="{transform}">"#))));
                for child in &group.children {
                    self.render_drawable(child.identifier, depth + 1, out)?;
                }
                out.push(Ok(SvgFragment("</g>".into())));
            }
            message_type::TABLE_INFO => self.render_table(id, out)?,
            other => out.push(Err(ConversionWarning(format!(
                "drawable {id} has unhandled message_type {other}"
            )))),
        }
        Ok(())
    }

    /// The box a drawable covers once turned, (x, y, w, h); `None` for a
    /// kind with no frame of its own.
    fn drawable_frame(&self, id: u64) -> Option<(f32, f32, f32, f32)> {
        let message = self.by_id.get(&id)?;
        let geometry = match message.message_type {
            message_type::SHAPE => self.decode::<schema::tsd::ShapeArchive>(id)?.super_.geometry,
            message_type::SHAPE_INFO => self.decode::<schema::tswp::ShapeInfoArchive>(id)?.super_.super_.geometry,
            message_type::PLACEHOLDER => self.decode::<schema::kn::PlaceholderArchive>(id)?.super_.super_.super_.geometry,
            message_type::IMAGE => self.decode::<schema::tsd::ImageArchive>(id)?.super_.geometry,
            message_type::GROUP => self.decode::<schema::tsd::GroupArchive>(id)?.super_.geometry,
            message_type::CHART_DRAWABLE => self.decode::<schema::tsch::ChartDrawableArchive>(id)?.super_?.geometry,
            message_type::TABLE_INFO => self.decode::<schema::tst::TableInfoArchive>(id)?.super_.geometry,
            _ => None,
        };
        geometry.as_ref().map(turned_bounds)
    }

    fn render_plain_shape(&self, id: u64) -> Result<SvgFragment, PipelineError> {
        let shape: schema::tsd::ShapeArchive = self.decode(id).ok_or_else(|| {
            PipelineError::KeynoteRenderFailed(format!(
                "drawable {id} is not a decodable TSD.ShapeArchive"
            ))
        })?;
        self.shape_fragment(&shape)
    }

    /// A texted shape is a `TSD.ShapeArchive` plus a `TSWP.StorageArchive`,
    /// which render as two sibling fragments (background then glyphs) rather
    /// than one — the shape may be a plain fill behind the text.
    fn render_shape_with_text(
        &self,
        id: u64,
        info: &schema::tswp::ShapeInfoArchive,
        out: &mut Vec<Result<SvgFragment, ConversionWarning>>,
    ) -> Result<(), PipelineError> {
        out.push(Ok(self.shape_fragment(&info.super_)?));

        let Some(storage_ref) = info.contained_storage else { return Ok(()) };
        let storage = self
            .decode::<schema::tswp::StorageArchive>(storage_ref.identifier)
            .ok_or_else(|| {
                PipelineError::KeynoteRenderFailed(format!(
                    "text storage {} of shape {id} is not a decodable TSWP.StorageArchive",
                    storage_ref.identifier
                ))
            })?;
        if let Some(fragment) = self.text_fragment(&info.super_, &storage) {
            // A see-through shape fades its text with it.
            let opacity = info.super_.style.as_ref().and_then(|r| self.shape_style(r.identifier)?.opacity);
            out.push(Ok(match opacity.filter(|o| *o < 1.0) {
                Some(o) => SvgFragment(format!(r#"<g opacity="{o}">{}</g>"#, fragment.0)),
                None => fragment,
            }));
        }
        Ok(())
    }

    fn text_fragment(
        &self,
        shape: &schema::tsd::ShapeArchive,
        storage: &schema::tswp::StorageArchive,
    ) -> Option<SvgFragment> {
        // `StorageArchive.text` is one continuous string split into storage
        // chunks, not a list of separate paragraphs — paragraph breaks are
        // already embedded as `\n` inside the chunks. So it concatenates
        // with no separator; inserting one would shift every character
        // index in the style tables and mis-slice the styled runs.
        let text: String = storage.text.concat();
        if text.trim().is_empty() {
            return None;
        }

        let (x, y, width, height) = geometry_box(shape.super_.geometry.as_ref());
        let runs = split_into_runs(
            &text,
            storage.table_para_style.as_ref(),
            storage.table_char_style.as_ref(),
        );
        // The text sits inside the frame minus its style's padding, placed
        // vertically as the style says.
        let layout = shape.style.as_ref().and_then(|r| self.text_layout(r.identifier)).unwrap_or_default();
        let padding = layout.padding.unwrap_or_default();
        let (left, top) = (padding.left.unwrap_or(0.0), padding.top.unwrap_or(0.0));
        let area = TextBox {
            x: x + left,
            y: y + top,
            width: (width - left - padding.right.unwrap_or(0.0)).max(0.0),
            height: height - top - padding.bottom.unwrap_or(0.0),
            valign: Align::from_vertical(layout.vertical_alignment),
        };
        Some(render_text_block(&runs, |run| self.run_style(run), &area, &font_width))
    }

    /// A run's character style is its paragraph style's character
    /// properties, overridden by its own character style's — each resolved
    /// through its inheritance chain first. Alignment is the paragraph's.
    fn run_style(&self, run: &StyledRun) -> RunStyle {
        let paragraph = run.para_ref.and_then(|id| self.paragraph_style(id));
        let character = run.char_ref.and_then(|id| {
            self.inherited(id, |m| {
                let s = schema::tswp::CharacterStyleArchive::decode(m.payload.as_slice()).ok()?;
                Some((s.super_.parent.map(|r| r.identifier), s.char_properties))
            })
        });
        RunStyle {
            align: Align::from_paragraph(paragraph.as_ref().and_then(|p| p.1.as_ref()?.alignment)),
            chars: merged([paragraph.and_then(|p| p.0), character]),
        }
    }

    /// A paragraph style's character and paragraph properties, each
    /// resolved through the style's inheritance chain.
    fn paragraph_style(
        &self,
        id: u64,
    ) -> Option<(
        Option<schema::tswp::CharacterStylePropertiesArchive>,
        Option<schema::tswp::ParagraphStylePropertiesArchive>,
    )> {
        let decode = |m: &RawMessage| schema::tswp::ParagraphStyleArchive::decode(m.payload.as_slice()).ok();
        let chars = self.inherited(id, |m| {
            let s = decode(m)?;
            Some((s.super_.parent.map(|r| r.identifier), s.char_properties))
        });
        let para = self.inherited(id, |m| {
            let s = decode(m)?;
            Some((s.super_.parent.map(|r| r.identifier), s.para_properties))
        });
        (chars.is_some() || para.is_some()).then_some((chars, para))
    }

    /// Keynote styles inherit: whatever a style leaves unset comes from its
    /// nearest `TSS.StyleArchive.parent`. `step` decodes one style into its
    /// parent and its own properties; the chain is merged root-first.
    fn inherited<P: Message + Default>(
        &self,
        id: u64,
        step: impl Fn(&RawMessage) -> Option<(Option<u64>, Option<P>)>,
    ) -> Option<P> {
        merged(self.style_chain(id, step).into_iter().rev())
    }

    /// One style's properties and its ancestors', nearest first.
    fn style_chain<P>(&self, id: u64, step: impl Fn(&RawMessage) -> Option<(Option<u64>, Option<P>)>) -> Vec<Option<P>> {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next.take() {
            if chain.len() >= MAX_STYLE_DEPTH {
                break;
            }
            let Some((parent, props)) = self.by_id.get(&id).and_then(|m| step(m)) else { break };
            chain.push(props);
            next = parent;
        }
        chain
    }

    /// A text shape's frame layout — padding, vertical alignment — through
    /// its `TSWP.ShapeStyleArchive` chain. A plain `TSD` shape style has none.
    /// Padding is taken whole from the nearest style that sets it: an empty
    /// one means zero insets, not the parent's.
    fn text_layout(&self, id: u64) -> Option<schema::tswp::ShapeStylePropertiesArchive> {
        let chain = self.style_chain(id, |m| {
            if m.message_type != message_type::TSWP_SHAPE_STYLE {
                return None;
            }
            let style = schema::tswp::ShapeStyleArchive::decode(m.payload.as_slice()).ok()?;
            Some((style.super_.super_.parent.map(|r| r.identifier), style.shape_properties))
        });
        let padding = chain.iter().flatten().find_map(|p| p.padding);
        let mut layout = merged(chain.into_iter().rev())?;
        layout.padding = padding;
        Some(layout)
    }

    /// A shape's fill and stroke, whichever of the two shape style archives
    /// its style reference points at. A fill or stroke a style sets
    /// replaces the inherited one whole — an empty fill means "no fill", not
    /// "the parent's colour" — so those two are not merged field by field.
    fn shape_style(&self, id: u64) -> Option<schema::tsd::ShapeStylePropertiesArchive> {
        let chain = self.style_chain(id, |m| {
            let style = match m.message_type {
                message_type::TSWP_SHAPE_STYLE => {
                    schema::tswp::ShapeStyleArchive::decode(m.payload.as_slice()).ok()?.super_
                }
                message_type::TSD_SHAPE_STYLE => {
                    schema::tsd::ShapeStyleArchive::decode(m.payload.as_slice()).ok()?
                }
                _ => return None,
            };
            Some((style.super_.parent.map(|r| r.identifier), style.shape_properties))
        });
        let fill = chain.iter().flatten().find_map(|p| p.fill.clone());
        let stroke = chain.iter().flatten().find_map(|p| p.stroke.clone());
        let mut props = merged(chain.into_iter().rev())?;
        (props.fill, props.stroke) = (fill, stroke);
        Some(props)
    }

    /// The slide's background as a full-slide rectangle; white, Keynote's
    /// own default, when the slide style chain sets no fill.
    fn background(&self, node: &slide_tree::SlideNode) -> Result<SvgFragment, PipelineError> {
        // Nearest fill whole, as for shapes: a picture background must not
        // pick up a parent's colour.
        let fill = self
            .style_chain(node.style_ref, |m| {
                let s = schema::kn::SlideStyleArchive::decode(m.payload.as_slice()).ok()?;
                Some((s.super_.parent.map(|r| r.identifier), s.slide_properties))
            })
            .into_iter()
            .flatten()
            .find_map(|p| p.fill);
        let white = schema::tsd::FillArchive {
            color: Some(schema::tsp::Color {
                model: schema::tsp::color::ColorModel::Rgb as i32,
                r: Some(1.0),
                g: Some(1.0),
                b: Some(1.0),
                a: Some(1.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (width, height) = self.slide_size;
        let canvas = schema::tsd::GeometryArchive {
            position: Some(schema::tsp::Point { x: 0.0, y: 0.0 }),
            size: Some(schema::tsp::Size { width, height }),
            ..Default::default()
        };
        let base = render_shape(&canvas, None, Some(fill.as_ref().unwrap_or(&white)), None, None);
        let outline = format!(r#"<rect width="{width}" height="{height}"/>"#);
        let picture = self.image_fill("slide background", fill.as_ref(), Some(&canvas), &outline)?;
        Ok(SvgFragment(base.0 + &picture.map_or_else(String::new, |p| p.0)))
    }

    /// The shape's outline; an image fill's picture goes in its frame,
    /// under the outline's stroke.
    fn shape_fragment(&self, shape: &schema::tsd::ShapeArchive) -> Result<SvgFragment, PipelineError> {
        let style = shape.style.as_ref().and_then(|r| self.shape_style(r.identifier));
        let fill = style.as_ref().and_then(|s| s.fill.as_ref());
        let default_geometry = schema::tsd::GeometryArchive::default();
        let drawn = render_shape(
            shape.super_.geometry.as_ref().unwrap_or(&default_geometry),
            shape.pathsource.as_ref(),
            fill,
            style.as_ref().and_then(|s| s.stroke.as_ref()),
            style.as_ref().and_then(|s| s.opacity).filter(|o| *o < 1.0),
        );
        // the outline alone, as the picture's clip
        let outline = render_shape(
            shape.super_.geometry.as_ref().unwrap_or(&default_geometry),
            shape.pathsource.as_ref(),
            None,
            None,
            None,
        );
        let picture = self.image_fill("shape image fill", fill, shape.super_.geometry.as_ref(), &outline.0)?;
        Ok(SvgFragment(picture.map_or_else(String::new, |p| p.0) + &drawn.0))
    }

    fn render_image_drawable(&self, id: u64) -> Result<SvgFragment, PipelineError> {
        let image: schema::tsd::ImageArchive = self.decode(id).ok_or_else(|| {
            PipelineError::KeynoteRenderFailed(format!(
                "drawable {id} is not a decodable TSD.ImageArchive"
            ))
        })?;
        let data = image.data.ok_or_else(|| {
            PipelineError::KeynoteRenderFailed(format!("image {id} has no data reference"))
        })?;
        let (bytes, mime) = self.data_bytes(&format!("image {id}"), data.identifier)?;

        let (x, y, w, h) = geometry_box(image.super_.geometry.as_ref());
        let picture = render_image(&bytes, &mime, x, y, w, h, "none");
        Ok(rotated(picture, image.super_.geometry.as_ref()))
    }

    /// The bytes and MIME type of a `TSP.DataReference`'s file, for error
    /// messages named after `owner`.
    fn data_bytes(&self, owner: &str, data_id: u64) -> Result<(Vec<u8>, String), PipelineError> {
        let file_name = self.data_files.get(&data_id).ok_or_else(|| {
            PipelineError::KeynoteRenderFailed(format!(
                "{owner} references data {data_id} which TSP.PackageMetadata does not list"
            ))
        })?;
        // Propagates: a picture the deck says is there but that we cannot
        // read is a failed conversion, not an unsupported feature. Dropping
        // it would hand back a slide with a hole in it and call that success.
        //
        // Deliberately re-tagged as KeynoteRenderFailed: read_data
        // reports a missing zip entry as KeynoteSchemaUnrecognized, which is
        // right for "this is not a .key at all" but wrong here — letting it
        // through unchanged would make one unreadable image bounce the whole
        // deck into the Keynote.app fallback, the exact silent degradation
        // the native path exists to avoid.
        let failed = |e: PipelineError| PipelineError::KeynoteRenderFailed(format!("{owner} data could not be read: {e}"));
        let mut package = self.package.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if package.is_none() {
            *package = Some(archive::open_package(self.key_path).map_err(failed)?);
        }
        let zip = package.as_mut().expect("opened just above");
        archive::read_data(zip, &format!("Data/{file_name}")).map_err(failed)
    }

    /// The picture of an image fill, laid into `geometry`'s frame by the
    /// fill's technique, tinted, turned with the frame and cut to `outline`
    /// (the shape's own outline element); `None` when the fill is not a
    /// picture. Spec: docs/superpowers/specs/2026-12-04-keynote-groups-images-design.md
    fn image_fill(
        &self,
        owner: &str,
        fill: Option<&schema::tsd::FillArchive>,
        geometry: Option<&schema::tsd::GeometryArchive>,
        outline: &str,
    ) -> Result<Option<SvgFragment>, PipelineError> {
        use schema::tsd::image_fill_archive::ImageFillTechnique;
        let Some(image) = fill.and_then(|f| f.image.as_ref()) else { return Ok(None) };
        let Some(data) = &image.imagedata else { return Ok(None) };
        let (bytes, mime) = self.data_bytes(owner, data.identifier)?;
        let (x, y, w, h) = geometry_box(geometry);
        let (fw, fh) = image
            .fillsize
            .as_ref()
            .map(|s| (s.width, s.height))
            .filter(|&(fw, fh)| fw > 0.0 && fh > 0.0)
            .unwrap_or((w, h));
        static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        let technique = ImageFillTechnique::try_from(image.technique.unwrap_or(0)).unwrap_or(ImageFillTechnique::NaturalSize);
        let (defs, picture) = match technique {
            ImageFillTechnique::Stretch => (String::new(), render_image(&bytes, &mime, x, y, w, h, "none").0),
            ImageFillTechnique::ScaleToFit => (String::new(), render_image(&bytes, &mime, x, y, w, h, "xMidYMid meet").0),
            ImageFillTechnique::ScaleToFill => (String::new(), render_image(&bytes, &mime, x, y, w, h, "xMidYMid slice").0),
            ImageFillTechnique::NaturalSize => {
                let picture = render_image(&bytes, &mime, x + (w - fw) / 2.0, y + (h - fh) / 2.0, fw, fh, "none");
                (String::new(), picture.0)
            }
            ImageFillTechnique::Tile => {
                let tile = render_image(&bytes, &mime, 0.0, 0.0, fw, fh, "none");
                let pattern = format!(
                    r#"<pattern id="tile{id}" patternUnits="userSpaceOnUse" x="{x}" y="{y}" width="{fw}" height="{fh}">{}</pattern>"#,
                    tile.0
                );
                (pattern, format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="url(#tile{id})"/>"#))
            }
        };
        let tint = image.tint.as_ref().map_or_else(String::new, |color| {
            format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{}"/>"#, crate::pipeline::keynote_native::render::shapes::css_color(color))
        });
        // The outline already carries the frame's rotation; the picture
        // takes it inside the clip.
        let turned = rotated(SvgFragment(picture + &tint), geometry);
        Ok(Some(SvgFragment(format!(
            r#"<defs>{defs}<clipPath id="fill{id}">{outline}</clipPath></defs><g clip-path="url(#fill{id})">{}</g>"#,
            turned.0
        ))))
    }

    /// A table as one fill rectangle and one text block per cell. Cell
    /// values this renderer cannot show are skipped with a warning; a model
    /// that does not decode is a failed conversion.
    fn render_table(
        &self,
        id: u64,
        out: &mut Vec<Result<SvgFragment, ConversionWarning>>,
    ) -> Result<(), PipelineError> {
        let failed = |what: String| PipelineError::KeynoteRenderFailed(format!("table {id}: {what}"));
        let info = self
            .decode_as::<schema::tst::TableInfoArchive>(id, message_type::TABLE_INFO)
            .ok_or_else(|| failed("not a decodable TST.TableInfoArchive".into()))?;
        let model = self
            .decode_as::<schema::tst::TableModelArchive>(info.table_model.identifier, message_type::TABLE_MODEL)
            .ok_or_else(|| failed("model is not a decodable TST.TableModelArchive".into()))?;
        let store = &model.data_store;

        if model.number_of_rows > MAX_TABLE_ROWS || model.number_of_columns > MAX_TABLE_COLUMNS {
            return Err(failed(format!(
                "a {}×{} table is beyond what a slide can show",
                model.number_of_rows, model.number_of_columns
            )));
        }
        let (table_x, table_y, _, _) = geometry_box(info.super_.geometry.as_ref());
        let row_sizes = self.header_sizes(
            store.row_headers.buckets.iter().map(|r| r.identifier),
            model.number_of_rows,
            model.default_row_height as f32,
        );
        let column_sizes = self.header_sizes(
            [store.column_headers.identifier],
            model.number_of_columns,
            model.default_column_width as f32,
        );
        let offsets = |sizes: &[f32], origin: f32| {
            sizes.iter().scan(origin, |at, size| Some(std::mem::replace(at, *at + size))).collect::<Vec<_>>()
        };
        let (row_tops, column_lefts) = (offsets(&row_sizes, table_y), offsets(&column_sizes, table_x));

        let strings = self.data_list(store.string_table.identifier);
        let styles = self.data_list(store.style_table.identifier);
        let formats = self.data_list(store.cell_format_table.as_ref().unwrap_or(&store.format_table).identifier);
        let document = self
            .by_id
            .values()
            .find(|m| m.message_type == message_type::DOCUMENT)
            .and_then(|m| schema::kn::DocumentArchive::decode(m.payload.as_slice()).ok())
            .map(|d| d.super_.super_);
        let locale = document.as_ref().and_then(|d| d.locale_identifier.clone()).unwrap_or_else(|| "en_US".into());
        let symbols = document.and_then(|d| d.formatting_symbols).unwrap_or_default();
        let banded_fill = self
            .inherited(model.table_style.identifier, |m| {
                (m.message_type == message_type::TABLE_STYLE).then_some(())?;
                let s = schema::tst::TableStyleArchive::decode(m.payload.as_slice()).ok()?;
                Some((s.super_.parent.map(|r| r.identifier), s.table_properties))
            })
            .filter(|p| p.banded_rows == Some(true))
            .and_then(|p| p.banded_fill);

        let tile_first_row = tables::tile_first_rows(store);
        let mut cells: HashMap<(usize, usize), tables::Cell> = HashMap::new();
        for tile_ref in &store.tiles.tiles {
            let tile = self
                .decode_as::<schema::tst::Tile>(tile_ref.tile.identifier, message_type::TILE)
                .ok_or_else(|| failed(format!("tile {} is not a decodable TST.Tile", tile_ref.tile.identifier)))?;
            for row in &tile.row_infos {
                let (Some(buffer), Some(row_offsets)) = (&row.cell_storage_buffer_v5, &row.cell_offsets_v5) else {
                    out.push(Err(ConversionWarning(format!(
                        "table {id} stores cells in a pre-Keynote-14 format; the table is skipped"
                    ))));
                    return Ok(());
                };
                let row_index = tile_first_row(tile_ref.tileid) + row.tile_row_index as usize;
                for (column, cell) in tables::row_cells(row_offsets, buffer) {
                    cells.insert((row_index, column), cell);
                }
            }
        }

        let header_rows = model.number_of_header_rows.unwrap_or(0) as usize;
        let header_columns = model.number_of_header_columns.unwrap_or(0) as usize;
        let footer_start = (model.number_of_rows as usize).saturating_sub(model.number_of_footer_rows.unwrap_or(0) as usize);
        for (row, (&top, &height)) in row_tops.iter().zip(&row_sizes).enumerate() {
            for (column, (&left, &width)) in column_lefts.iter().zip(&column_sizes).enumerate() {
                let (zone_cell, zone_text) = if row < header_rows {
                    (&model.header_row_style, &model.header_row_text_style)
                } else if column < header_columns {
                    (&model.header_column_style, &model.header_column_text_style)
                } else if row >= footer_start {
                    (&model.footer_row_style, &model.footer_row_text_style)
                } else {
                    (&model.body_cell_style, &model.body_text_style)
                };
                let body = row >= header_rows && column >= header_columns && row < footer_start;
                let cell = cells.get(&(row, column));
                let own = |key: Option<u32>| key.and_then(|k| styles.get(&k)).and_then(|e| e.reference.as_ref());

                let mut cell_props = merged([
                    self.cell_style(zone_cell.identifier),
                    own(cell.and_then(|c| c.cell_style)).and_then(|r| self.cell_style(r.identifier)),
                ])
                .unwrap_or_default();
                if body && (row - header_rows) % 2 == 1 {
                    if let Some(fill) = &banded_fill {
                        cell_props.cell_fill = Some(fill.clone());
                    }
                }
                let area = schema::tsd::GeometryArchive {
                    position: Some(schema::tsp::Point { x: left, y: top }),
                    size: Some(schema::tsp::Size { width, height }),
                    ..Default::default()
                };
                out.push(Ok(render_shape(&area, None, cell_props.cell_fill.as_ref(), None, None)));

                let format = cell.and_then(|c| c.format).and_then(|k| formats.get(&k)).and_then(|e| e.format.as_ref());
                let (text, red) = match cell.map(|c| &c.value) {
                    Some(tables::CellValue::Text(key)) => {
                        (strings.get(key).and_then(|e| e.string.clone()).unwrap_or_default(), false)
                    }
                    Some(tables::CellValue::Number(value)) => tables::format_number(*value, format, &symbols),
                    Some(tables::CellValue::Date(seconds)) => (tables::format_date(*seconds, format, &symbols), false),
                    Some(tables::CellValue::Duration(seconds)) => (tables::format_duration(*seconds, format, &locale), false),
                    Some(tables::CellValue::Unsupported(kind)) => {
                        out.push(Err(ConversionWarning(format!(
                            "table {id} cell ({row}, {column}) has value type {kind}, which is not rendered"
                        ))));
                        continue;
                    }
                    Some(tables::CellValue::Empty) | None => continue,
                };
                let text_style = own(cell.and_then(|c| c.text_style)).unwrap_or(zone_text).identifier;
                let padding = cell_props.padding.unwrap_or_default();
                let (pad_left, pad_top) = (padding.left.unwrap_or(0.0), padding.top.unwrap_or(0.0));
                let text_area = TextBox {
                    x: left + pad_left,
                    y: top + pad_top,
                    width: width - pad_left - padding.right.unwrap_or(0.0),
                    height: height - pad_top - padding.bottom.unwrap_or(0.0),
                    valign: Align::from_vertical(cell_props.vertical_alignment),
                };
                // An accounting format holds its currency symbol at the cell's
                // left edge and the number at the right.
                let edge = match (cell.map(|c| &c.value), format) {
                    (Some(tables::CellValue::Number(_)), Some(format)) => tables::accounting_symbol(format, &symbols),
                    _ => None,
                };
                let cell_style = |align: Option<Align>| {
                    let mut style = self.run_style(&StyledRun { text: "", para_ref: Some(text_style), char_ref: None });
                    if let Some(align) = align {
                        style.align = align;
                    }
                    style
                };
                if let Some(symbol) = &edge {
                    out.push(Ok(render_text_block(
                        &split_into_runs(symbol, None, None),
                        |_| cell_style(Some(Align::Start)),
                        &text_area,
                        &font_width,
                    )));
                }
                let runs = split_into_runs(&text, None, None);
                out.push(Ok(render_text_block(
                    &runs,
                    |_| {
                        let mut style = cell_style(edge.as_ref().map(|_| Align::End));
                        if red {
                            style.chars.get_or_insert_default().font_color = Some(schema::tsp::Color {
                                model: schema::tsp::color::ColorModel::Rgb as i32,
                                r: Some(1.0),
                                g: Some(0.0),
                                b: Some(0.0),
                                ..Default::default()
                            });
                        }
                        style
                    },
                    &text_area,
                    &font_width,
                )));
            }
        }
        Ok(())
    }

    /// Row heights or column widths: each bucket's recorded sizes, the
    /// table default for any index without one.
    fn header_sizes(&self, buckets: impl IntoIterator<Item = u64>, count: u32, default: f32) -> Vec<f32> {
        let mut sizes = vec![default; count as usize];
        for bucket in buckets {
            let Some(bucket) = self.decode_as::<schema::tst::HeaderStorageBucket>(bucket, message_type::HEADER_STORAGE_BUCKET)
            else {
                continue;
            };
            for header in bucket.headers {
                if let Some(size) = sizes.get_mut(header.index as usize).filter(|_| header.size > 0.0) {
                    *size = header.size;
                }
            }
        }
        sizes
    }

    fn data_list(&self, id: u64) -> HashMap<u32, schema::tst::table_data_list::ListEntry> {
        self.decode_as::<schema::tst::TableDataList>(id, message_type::TABLE_DATA_LIST)
            .map(|list| list.entries.into_iter().map(|e| (e.key, e)).collect())
            .unwrap_or_default()
    }

    fn cell_style(&self, id: u64) -> Option<schema::tst::CellStylePropertiesArchive> {
        self.inherited(id, |m| {
            (m.message_type == message_type::CELL_STYLE).then_some(())?;
            let s = schema::tst::CellStyleArchive::decode(m.payload.as_slice()).ok()?;
            Some((s.super_.parent.map(|r| r.identifier), s.cell_properties))
        })
    }

    /// An axis' steps, bounds and scale live in its non-style, through
    /// that style's own inheritance chain; the axis style holds none of them.
    fn axis_non_style(&self, id: u64) -> Option<generated::ChartAxisNonStyleArchive> {
        self.inherited(id, |m| {
            (m.message_type == message_type::CHART_AXIS_NON_STYLE).then_some(())?;
            let s = schema::tsch::ChartAxisNonStyleArchive::decode(m.payload.as_slice()).ok()?;
            let props = extension_bytes(&m.payload, STYLE_PROPERTIES_EXTENSION_FIELD)
                .and_then(|b| generated::ChartAxisNonStyleArchive::decode(b).ok());
            Some((s.super_.and_then(|s| s.parent).map(|r| r.identifier), props))
        })
    }

    /// The spec's "double rasterization": the chart is drawn to a PNG by
    /// `chart_render`, then embedded into the slide SVG as an ordinary
    /// image, so it rasterizes a second time with the rest of the slide.
    fn render_chart(&self, id: u64, message: &RawMessage) -> Result<SvgFragment, PipelineError> {
        let failed = |reason: String| PipelineError::KeynoteRenderFailed(reason);

        let drawable: schema::tsch::ChartDrawableArchive = self.decode(id).ok_or_else(|| {
            failed(format!("drawable {id} is not a decodable TSCH.ChartDrawableArchive"))
        })?;
        let chart_bytes = extension_bytes(&message.payload, CHART_ARCHIVE_EXTENSION_FIELD)
            .ok_or_else(|| failed(format!("chart {id} carries no TSCH.ChartArchive extension")))?;
        let chart = schema::tsch::ChartArchive::decode(chart_bytes)
            .map_err(|e| failed(format!("chart {id} extension is not a ChartArchive: {e}")))?;
        let grid = chart
            .grid
            .as_ref()
            .ok_or_else(|| failed(format!("chart {id} has no data grid")))?;

        let (x, y, w, h) = geometry_box(drawable.super_.as_ref().and_then(|s| s.geometry.as_ref()));
        if w <= 0.0 || h <= 0.0 {
            return Err(failed(format!("chart {id} has a zero-sized frame")));
        }

        let mut spec = charts::extract_chart_spec(&chart, grid);
        let style_extension = |r: &schema::tsp::Reference| {
            extension_bytes(&self.by_id.get(&r.identifier)?.payload, STYLE_PROPERTIES_EXTENSION_FIELD)
        };
        spec.style.palette = chart
            .series_theme_styles
            .iter()
            .filter_map(|r| generated::ChartSeriesStyleArchive::decode(style_extension(r)?).ok())
            .filter_map(|style| charts::series_color(&spec.kind, &style))
            .collect();
        spec.style.bar_gaps = chart
            .chart_style
            .as_ref()
            .and_then(|r| generated::ChartStyleArchive::decode(style_extension(r)?).ok())
            .and_then(|style| charts::bar_gaps(&style));
        let label = chart
            .value_axis_styles
            .first()
            .and_then(|r| generated::ChartAxisStyleArchive::decode(style_extension(r)?).ok())
            .and_then(|style| charts::value_label_style_index(&style))
            .and_then(|i| chart.paragraph_styles.get(i))
            .and_then(|r| self.paragraph_style(r.identifier)?.0);
        let font_size = label.as_ref().and_then(|l| l.font_size).unwrap_or(DEFAULT_CHART_LABEL_SIZE);
        let family = label
            .as_ref()
            .and_then(|l| l.font_name.as_deref())
            .and_then(rasterize::font_family)
            .unwrap_or_else(|| "sans-serif".into());

        // Keynote's frame is the plot area itself; axis labels hang outside
        // it. Margins sized in label heights leave room for them, and the
        // chart renders at CHART_SCALE px per point so it stays sharp.
        let [left, top, right, bottom] = [3.0, 1.0, 1.0, 2.0].map(|lines| lines * font_size);
        let (full_w, full_h) = (w + left + right, h + top + bottom);
        let k = CHART_SCALE.min(MAX_CHART_PX / full_w.max(full_h).max(1.0));
        spec.style.label_font = Some(((font_size * k) as f64, family));
        spec.style.plot_insets = Some([left, top, right, bottom].map(|m| (m * k) as f64));
        let axis = chart.value_axis_nonstyles.first().and_then(|r| self.axis_non_style(r.identifier));
        spec.style.value_axis = Some(charts::value_axis(&axis.unwrap_or_default()));

        // Propagates as ChartRenderFailed, untouched: a chart we recognized
        // and could not draw is a real failure. Turning it into a warning
        // would report the deck as converted with the chart just missing.
        let png = chart_render::render_chart_png(&spec, (full_w * k).round() as u32, (full_h * k).round() as u32)?;
        Ok(render_image(&png, "image/png", x - left, y - top, full_w, full_h, "none"))
    }
}

/// Style inheritance over a chain ordered base-first. A TSS property is
/// atomic: whatever a later style sets replaces the earlier value whole —
/// a nested message is not merged field by field, a repeated field is not
/// appended to. Protobuf merging does both, so before each layer is
/// appended, the fields it sets are cut from what came before, by number
/// straight from the wire format; the result decodes once.
fn merged<P: Message + Default>(chain: impl IntoIterator<Item = Option<P>>) -> Option<P> {
    let mut bytes = Vec::new();
    let mut any = false;
    for props in chain.into_iter().flatten() {
        let layer = props.encode_to_vec();
        let set: Vec<u32> = wire_fields(&layer)?.into_iter().map(|(tag, _)| tag).collect();
        let kept: Vec<u8> = wire_fields(&bytes)?
            .into_iter()
            .filter(|(tag, _)| !set.contains(tag))
            .flat_map(|(_, field)| field)
            .copied()
            .collect();
        bytes = kept;
        bytes.extend(layer);
        any = true;
    }
    any.then(|| P::decode(bytes.as_slice()).ok()).flatten()
}

/// The upright box around a frame turned by its angle about its centre:
/// what a group's own frame is measured from.
fn turned_bounds(geometry: &schema::tsd::GeometryArchive) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = geometry_box(Some(geometry));
    let radians = geometry.angle.unwrap_or(0.0).to_radians();
    let (sin, cos) = (radians.sin().abs(), radians.cos().abs());
    let (tw, th) = (w * cos + h * sin, w * sin + h * cos);
    (x + (w - tw) / 2.0, y + (h - th) / 2.0, tw, th)
}

/// `fragment` turned by the frame's angle about its centre, as shapes are.
fn rotated(fragment: SvgFragment, geometry: Option<&schema::tsd::GeometryArchive>) -> SvgFragment {
    let angle = geometry.and_then(|g| g.angle).unwrap_or(0.0);
    if angle == 0.0 {
        return fragment;
    }
    let (x, y, w, h) = geometry_box(geometry);
    SvgFragment(format!(r#"<g transform="rotate({angle} {} {})">{}</g>"#, x + w / 2.0, y + h / 2.0, fragment.0))
}

/// A group's children are laid out from its top-left corner; the group
/// turns about its centre like a shape, and children whose bounds differ
/// from its frame (a group resized without them being rewritten) stretch
/// onto it.
fn group_transform(geometry: Option<&schema::tsd::GeometryArchive>, children: &[(f32, f32, f32, f32)]) -> String {
    let (x, y, w, h) = geometry_box(geometry);
    let mut transform = format!("translate({x} {y})");
    let angle = geometry.and_then(|g| g.angle).unwrap_or(0.0);
    if angle != 0.0 {
        transform.push_str(&format!(" rotate({angle} {} {})", w / 2.0, h / 2.0));
    }
    let bounds = children.iter().copied().reduce(|(ax, ay, aw, ah), (bx, by, bw, bh)| {
        let (left, top) = (ax.min(bx), ay.min(by));
        (left, top, (ax + aw).max(bx + bw) - left, (ay + ah).max(by + bh) - top)
    });
    if let Some((_, _, bw, bh)) = bounds.filter(|&(_, _, bw, bh)| bw > 0.0 && bh > 0.0 && w > 0.0 && h > 0.0) {
        let (sx, sy) = (w / bw, h / bh);
        if (sx - 1.0).abs() > 0.001 || (sy - 1.0).abs() > 0.001 {
            transform.push_str(&format!(" scale({sx} {sy})"));
        }
    }
    transform
}

/// Each top-level field of an encoded message: its number and its bytes,
/// key included.
fn wire_fields(mut buf: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    use prost::encoding::{decode_key, skip_field, DecodeContext};

    let mut fields = Vec::new();
    while !buf.is_empty() {
        let start = buf;
        let (tag, wire_type) = decode_key(&mut buf).ok()?;
        skip_field(wire_type, tag, &mut buf, DecodeContext::default()).ok()?;
        fields.push((tag, &start[..start.len() - buf.len()]));
    }
    Some(fields)
}

fn geometry_box(geometry: Option<&schema::tsd::GeometryArchive>) -> (f32, f32, f32, f32) {
    let Some(geometry) = geometry else { return (0.0, 0.0, 0.0, 0.0) };
    let (x, y) = geometry.position.as_ref().map(|p| (p.x, p.y)).unwrap_or((0.0, 0.0));
    let (w, h) = geometry.size.as_ref().map(|s| (s.width, s.height)).unwrap_or((0.0, 0.0));
    (x, y, w, h)
}

/// Returns the raw bytes of a top-level length-delimited field, by number.
/// prost drops proto2 extension fields on decode, so the only way to reach
/// `TSCH.ChartArchive` (extension 10000 on `ChartDrawableArchive`) is to walk
/// the wire format directly.
fn extension_bytes(payload: &[u8], field_number: u32) -> Option<&[u8]> {
    use prost::bytes::Buf;
    use prost::encoding::{decode_key, decode_varint, skip_field, DecodeContext, WireType};

    let mut buf = payload;
    while buf.has_remaining() {
        let (tag, wire_type) = decode_key(&mut buf).ok()?;
        if tag == field_number && wire_type == WireType::LengthDelimited {
            let len = decode_varint(&mut buf).ok()? as usize;
            return buf.get(..len);
        }
        skip_field(wire_type, tag, &mut buf, DecodeContext::default()).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Small enough that a debug-build resvg pass is instant. Nothing these
    /// tests assert depends on the output being full size — the one case
    /// that cares about output dimensions sets its own.
    const TEST_WIDTH_PX: u32 = 64;

    /// One `TSP.ArchiveInfo` envelope plus the payload its single
    /// `message_infos` entry declares — the same record shape
    /// `archive::parse_messages` walks (mirrors that module's test helper).
    fn envelope(identifier: u64, message_type: u32, payload: &[u8]) -> Vec<u8> {
        let info = schema::tsp::ArchiveInfo {
            identifier: Some(identifier),
            message_infos: vec![schema::tsp::MessageInfo {
                r#type: message_type,
                version: vec![],
                length: payload.len() as u32,
                field_infos: vec![],
                object_references: vec![],
                data_references: vec![],
            }],
        };
        let mut info_bytes = Vec::new();
        info.encode(&mut info_bytes).unwrap();

        let mut stream = Vec::new();
        prost::encode_length_delimiter(info_bytes.len(), &mut stream).unwrap();
        stream.extend_from_slice(&info_bytes);
        stream.extend_from_slice(payload);
        stream
    }

    fn snappy_frame(raw: &[u8]) -> Vec<u8> {
        let compressed = snap::raw::Encoder::new().compress_vec(raw).unwrap();
        let len = compressed.len() as u32;
        let mut frame = vec![
            0x00,
            (len & 0xff) as u8,
            ((len >> 8) & 0xff) as u8,
            ((len >> 16) & 0xff) as u8,
        ];
        frame.extend_from_slice(&compressed);
        frame
    }

    fn encoded<T: Message>(message: &T) -> Vec<u8> {
        let mut bytes = Vec::new();
        message.encode(&mut bytes).unwrap();
        bytes
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_key(path: &Path, stream: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Index/Document.iwa", zip::write::FileOptions::<()>::default())
            .unwrap();
        zip.write_all(&snappy_frame(stream)).unwrap();
        zip.finish().unwrap();
    }

    fn geometry(x: f32, y: f32, w: f32, h: f32) -> schema::tsd::GeometryArchive {
        schema::tsd::GeometryArchive {
            position: Some(schema::tsp::Point { x, y }),
            size: Some(schema::tsp::Size { width: w, height: h }),
            ..Default::default()
        }
    }

    fn shape(x: f32, y: f32, w: f32, h: f32) -> schema::tsd::ShapeArchive {
        schema::tsd::ShapeArchive {
            super_: schema::tsd::DrawableArchive {
                geometry: Some(geometry(x, y, w, h)),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A shape that actually paints something. Shapes carry no fill of their
    /// own — an unfilled shape renders as `fill="none"`, i.e. invisible — so
    /// any test asserting on pixels needs a style to point at.
    fn filled_shape(x: f32, y: f32, w: f32, h: f32, style_id: u64) -> schema::tsd::ShapeArchive {
        schema::tsd::ShapeArchive {
            style: Some(schema::tsp::Reference { identifier: style_id, ..Default::default() }),
            ..shape(x, y, w, h)
        }
    }

    fn red_shape_style() -> schema::tsd::ShapeStyleArchive {
        schema::tsd::ShapeStyleArchive {
            shape_properties: Some(schema::tsd::ShapeStylePropertiesArchive {
                fill: Some(schema::tsd::FillArchive {
                    color: Some(schema::tsp::Color {
                        model: schema::tsp::color::ColorModel::Rgb as i32,
                        r: Some(1.0),
                        g: Some(0.0),
                        b: Some(0.0),
                        a: Some(1.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn reference(identifier: u64) -> schema::tsp::Reference {
        schema::tsp::Reference { identifier, ..Default::default() }
    }

    /// A one-slide deck the way Keynote stores it: `KN.ShowArchive` (id 2)
    /// lists slide node 3, which points at the `KN.SlideArchive` (id 1).
    fn deck_with_size(slide: &schema::kn::SlideArchive, size: schema::tsp::Size) -> Vec<u8> {
        let show = schema::kn::ShowArchive {
            slide_tree: schema::kn::SlideTreeArchive { slides: vec![reference(3)], ..Default::default() },
            size,
            ..Default::default()
        };
        let node = schema::kn::SlideNodeArchive { slide: Some(reference(1)), ..Default::default() };
        let mut stream = envelope(2, message_type::SHOW, &encoded(&show));
        stream.extend(envelope(3, 4, &encoded(&node)));
        stream.extend(envelope(1, 5, &encoded(slide)));
        stream
    }

    fn deck(slide: &schema::kn::SlideArchive) -> Vec<u8> {
        deck_with_size(slide, schema::tsp::Size::default())
    }

    fn slide_with(drawable_ids: &[u64]) -> schema::kn::SlideArchive {
        schema::kn::SlideArchive {
            drawables: drawable_ids
                .iter()
                .map(|id| schema::tsp::Reference { identifier: *id, ..Default::default() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn render_keynote_native_produces_one_frame_per_slide_when_there_are_no_builds() {
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 100.0, 80.0))));

        let dir = temp_dir("nobuilds");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let slides = render_at_width(&key_path, TEST_WIDTH_PX).expect("a well-formed .key must render");

        assert_eq!(slides.len(), 1);
        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        assert_eq!(base64_pngs.len(), 1, "a slide with no builds is a single frame");
        assert!(!base64_pngs[0].is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_slide_of_unfilled_shapes_does_not_rasterize_to_a_black_rectangle() {
        // Keynote text placeholders are shapes with no fill. SVG defaults an
        // omitted `fill` to black, so getting this wrong turns every such
        // slide into a solid black card — the single most destructive way
        // this renderer can fail while still "succeeding".
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 1024.0, 576.0))));

        let dir = temp_dir("unfilled");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let slides = render_at_width(&key_path, TEST_WIDTH_PX).expect("a well-formed .key must render");

        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        let png = STANDARD.decode(&base64_pngs[0]).unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        let centre = image.get_pixel(image.width() / 2, image.height() / 2);
        assert_ne!(
            centre.0,
            [0, 0, 0, 255],
            "an unfilled shape must not paint opaque black over the slide"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_keynote_native_renders_one_frame_per_build_step() {
        let slide = schema::kn::SlideArchive {
            drawables: vec![
                schema::tsp::Reference { identifier: 10, ..Default::default() },
                schema::tsp::Reference { identifier: 11, ..Default::default() },
            ],
            builds: vec![schema::tsp::Reference { identifier: 30, ..Default::default() }],
            build_chunks: vec![schema::kn::BuildChunkArchive {
                build: schema::tsp::Reference { identifier: 30, ..Default::default() },
                index: 0,
                ..Default::default()
            }],
            ..Default::default()
        };
        let build = schema::kn::BuildArchive {
            drawable: schema::tsp::Reference { identifier: 11, ..Default::default() },
            delivery: String::new(),
            duration: 0.0,
            attributes: schema::kn::BuildAttributesArchive::default(),
        };

        let mut stream = deck(&slide);
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&filled_shape(0.0, 0.0, 50.0, 50.0, 40))));
        stream.extend(envelope(11, message_type::SHAPE, &encoded(&filled_shape(50.0, 0.0, 50.0, 50.0, 40))));
        stream.extend(envelope(30, 8, &encoded(&build)));
        stream.extend(envelope(40, 3015, &encoded(&red_shape_style())));

        let dir = temp_dir("builds");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let slides = render_at_width(&key_path, TEST_WIDTH_PX).expect("a well-formed .key must render");

        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        assert_eq!(base64_pngs.len(), 2, "one frame before the build step and one after");
        assert_ne!(
            base64_pngs[0], base64_pngs[1],
            "the build step must actually reveal a shape, not repeat the same picture"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_keynote_native_skips_an_unhandled_drawable_but_still_renders_the_slide() {
        let mut stream = deck(&slide_with(&[10, 11]));
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 100.0, 80.0))));
        stream.extend(envelope(11, 424242, b"unrecognized drawable"));

        let dir = temp_dir("unhandled");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let slides = render_at_width(&key_path, TEST_WIDTH_PX)
            .expect("an unsupported element must be skipped, not fail the whole conversion");

        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        assert_eq!(base64_pngs.len(), 1);
        assert!(!base64_pngs[0].is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_keynote_native_takes_the_output_aspect_ratio_from_the_show_archive() {
        let mut stream =
            deck_with_size(&slide_with(&[10]), schema::tsp::Size { width: 640.0, height: 480.0 });
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 10.0, 10.0))));

        let dir = temp_dir("size");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let slides = render_at_width(&key_path, TEST_WIDTH_PX).expect("a well-formed .key must render");

        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        let png = STANDARD.decode(&base64_pngs[0]).unwrap();
        let decoder =
            image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png)).unwrap();
        use image::ImageDecoder;
        // 4:3 comes from the ShowArchive's 640x480; the output is sized by
        // the requested target width, not by the slide's own point size.
        assert_eq!(decoder.dimensions(), (TEST_WIDTH_PX, TEST_WIDTH_PX * 3 / 4));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_keynote_native_renders_shape_text_from_its_contained_storage() {
        let info = schema::tswp::ShapeInfoArchive {
            super_: shape(10.0, 20.0, 200.0, 60.0),
            contained_storage: Some(schema::tsp::Reference {
                identifier: 12,
                ..Default::default()
            }),
        };
        let storage = schema::tswp::StorageArchive {
            text: vec!["Заголовок".into()],
            ..Default::default()
        };

        let archive_messages = {
            let mut stream = deck(&slide_with(&[11]));
            stream.extend(envelope(11, message_type::SHAPE_INFO, &encoded(&info)));
            stream.extend(envelope(12, 2001, &encoded(&storage)));
            stream
        };

        // Assert on the SVG the renderer builds, not on pixels: whether a
        // glyph actually paints depends on the machine's installed fonts.
        let archive = Archive {
            messages: archive::parse_messages(&archive_messages).unwrap(),
        };
        let renderer = Renderer::new(Path::new("unused.key"), &archive);
        let node = &slide_tree::slides(&archive).unwrap()[0];
        let visible: HashSet<u64> = node.drawable_refs.iter().copied().collect();

        let fragments = renderer.frame_fragments(node, &visible).expect("a well-formed slide must render");
        let (svg, warnings) = assemble_svg(&fragments, 100.0, 100.0);

        assert!(warnings.is_empty(), "a texted shape must not warn: {warnings:?}");
        assert!(svg.contains(">Заголовок<"), "text content missing from {svg}");
        assert!(svg.contains("<rect "), "the shape itself must render too: {svg}");
    }

    /// The first slide's full SVG and its warnings.
    fn first_slide_svg(stream: &[u8]) -> (String, Vec<ConversionWarning>) {
        let archive = Archive { messages: archive::parse_messages(stream).unwrap() };
        let renderer = Renderer::new(Path::new("unused.key"), &archive);
        let node = &slide_tree::slides(&archive).unwrap()[0];
        let visible: HashSet<u64> = node.drawable_refs.iter().copied().collect();
        let fragments = renderer.frame_fragments(node, &visible).expect("a well-formed slide must render");
        assemble_svg(&fragments, 100.0, 100.0)
    }

    #[test]
    fn only_a_plausible_slide_size_is_taken_from_the_file() {
        assert!(is_slide_size(1920.0, 1080.0));
        assert!(!is_slide_size(0.01, 1000.0), "would be a ~2e9 px tall raster");
        assert!(!is_slide_size(0.0, 768.0));
        assert!(!is_slide_size(f32::NAN, 768.0));
        assert!(!is_slide_size(1e9, 1e9));
    }

    #[test]
    fn a_title_placeholder_renders_its_text() {
        let placeholder = schema::kn::PlaceholderArchive {
            super_: schema::tswp::ShapeInfoArchive {
                super_: shape(10.0, 20.0, 200.0, 60.0),
                contained_storage: Some(reference(12)),
            },
            ..Default::default()
        };
        let storage = schema::tswp::StorageArchive { text: vec!["Заголовок".into()], ..Default::default() };
        let mut stream = deck(&slide_with(&[11]));
        stream.extend(envelope(11, message_type::PLACEHOLDER, &encoded(&placeholder)));
        stream.extend(envelope(12, 2001, &encoded(&storage)));

        let (svg, warnings) = first_slide_svg(&stream);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(svg.contains(">Заголовок<"), "title missing from {svg}");
    }

    #[test]
    fn an_empty_fill_in_a_shapes_own_style_overrides_the_parents_colour() {
        let unfilled = schema::tsd::ShapeStyleArchive {
            super_: schema::tss::StyleArchive { parent: Some(reference(40)), ..Default::default() },
            shape_properties: Some(schema::tsd::ShapeStylePropertiesArchive {
                fill: Some(schema::tsd::FillArchive::default()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&filled_shape(1.0, 0.0, 5.0, 5.0, 41))));
        stream.extend(envelope(40, message_type::TSD_SHAPE_STYLE, &encoded(&red_shape_style())));
        stream.extend(envelope(41, message_type::TSD_SHAPE_STYLE, &encoded(&unfilled)));

        let (svg, _) = first_slide_svg(&stream);

        assert!(svg.contains(r#"<rect x="1" y="0" width="5" height="5" fill="none""#), "{svg}");
    }

    /// A renderer over a `.key` holding one picture, `Data/p.png`, as data 7.
    fn with_picture<T>(name: &str, check: impl FnOnce(&Renderer) -> T) -> T {
        let dir = temp_dir(name);
        let path = dir.join("pic.key");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Data/p.png", zip::write::FileOptions::<()>::default()).unwrap();
        zip.write_all(b"png bytes").unwrap();
        zip.finish().unwrap();
        let metadata = schema::tsp::PackageMetadata {
            datas: vec![schema::tsp::DataInfo { identifier: 7, file_name: Some("p.png".into()), ..Default::default() }],
            ..Default::default()
        };
        let archive = Archive {
            messages: archive::parse_messages(&envelope(1, message_type::PACKAGE_METADATA, &encoded(&metadata))).unwrap(),
        };
        let result = check(&Renderer::new(&path, &archive));
        std::fs::remove_dir_all(&dir).ok();
        result
    }

    fn picture_fill(technique: schema::tsd::image_fill_archive::ImageFillTechnique) -> schema::tsd::FillArchive {
        schema::tsd::FillArchive {
            image: Some(schema::tsd::ImageFillArchive {
                imagedata: Some(schema::tsp::DataReference { identifier: 7 }),
                technique: Some(technique as i32),
                fillsize: Some(schema::tsp::Size { width: 4.0, height: 2.0 }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn an_image_fill_is_laid_out_by_its_technique_and_cut_to_the_outline() {
        use schema::tsd::image_fill_archive::ImageFillTechnique as T;
        let frame = geometry(10.0, 20.0, 40.0, 30.0);
        let fill_svg = |technique| {
            with_picture(&format!("fill-{technique:?}"), |r| {
                r.image_fill("test", Some(&picture_fill(technique)), Some(&frame), "<circle r=\"9\"/>").unwrap().unwrap().0
            })
        };

        let natural = fill_svg(T::NaturalSize);
        assert!(natural.contains(r#"<image x="28" y="34" width="4" height="2""#), "centred at its own size: {natural}");
        assert!(natural.contains(r#"<circle r="9"/></clipPath>"#) && natural.contains("clip-path=\"url(#fill"), "{natural}");
        let tiled = fill_svg(T::Tile);
        assert!(tiled.contains(r#"patternUnits="userSpaceOnUse" x="10" y="20" width="4" height="2""#), "{tiled}");
        assert!(tiled.contains(r#"<rect x="10" y="20" width="40" height="30" fill="url(#tile"#), "{tiled}");
        assert!(fill_svg(T::Stretch).contains(r#"preserveAspectRatio="none""#));
        assert!(fill_svg(T::ScaleToFit).contains(r#"preserveAspectRatio="xMidYMid meet""#));
        assert!(fill_svg(T::ScaleToFill).contains(r#"preserveAspectRatio="xMidYMid slice""#));
    }

    #[test]
    fn an_image_fill_takes_its_tint_and_the_frames_turn() {
        let mut fill = picture_fill(schema::tsd::image_fill_archive::ImageFillTechnique::Stretch);
        fill.image.as_mut().unwrap().tint = Some(schema::tsp::Color { r: Some(1.0), g: Some(0.0), b: Some(0.0), a: Some(0.5), ..Default::default() });
        let mut frame = geometry(0.0, 0.0, 20.0, 10.0);
        frame.angle = Some(30.0);

        let svg = with_picture("tint", |r| r.image_fill("test", Some(&fill), Some(&frame), "<rect/>").unwrap().unwrap().0);

        assert!(svg.contains(r#"<g transform="rotate(30 10 5)"><image"#), "{svg}");
        let tint = svg.rfind("<rect x=\"0\"").expect("a tint over the picture");
        assert!(tint > svg.find("<image").unwrap());
    }

    #[test]
    fn a_groups_children_are_offset_by_the_group_origin() {
        let group = schema::tsd::GroupArchive { super_: shape(30.0, 40.0, 10.0, 10.0).super_, children: vec![reference(11)] };
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::GROUP, &encoded(&group)));
        stream.extend(envelope(11, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 10.0, 10.0))));

        let (svg, _) = first_slide_svg(&stream);

        assert!(svg.contains(r#"<g transform="translate(30 40)"><rect x="0" y="0""#), "{svg}");
    }

    #[test]
    fn a_group_turns_about_its_centre_and_stretches_children_onto_its_frame() {
        let mut turned = shape(30.0, 40.0, 20.0, 10.0).super_;
        turned.geometry.as_mut().unwrap().angle = Some(90.0);
        let group = schema::tsd::GroupArchive { super_: turned, children: vec![reference(11)] };
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::GROUP, &encoded(&group)));
        stream.extend(envelope(11, message_type::SHAPE, &encoded(&shape(0.0, 0.0, 10.0, 5.0))));

        let (svg, _) = first_slide_svg(&stream);

        assert!(svg.contains(r#"<g transform="translate(30 40) rotate(90 10 5) scale(2 2)">"#), "{svg}");
    }

    #[test]
    fn a_turned_child_counts_with_its_turned_box_so_the_group_is_not_stretched() {
        let group = schema::tsd::GroupArchive { super_: shape(0.0, 0.0, 10.0, 20.0).super_, children: vec![reference(11)] };
        // 20×10 turned a quarter: covers 10×20, the group's own frame
        let mut child = shape(-5.0, 5.0, 20.0, 10.0);
        child.super_.geometry.as_mut().unwrap().angle = Some(90.0);
        let mut stream = deck(&slide_with(&[10]));
        stream.extend(envelope(10, message_type::GROUP, &encoded(&group)));
        stream.extend(envelope(11, message_type::SHAPE, &encoded(&child)));

        let (svg, _) = first_slide_svg(&stream);

        assert!(svg.contains(r#"<g transform="translate(0 0)">"#), "{svg}");
    }

    #[test]
    fn frame_fragments_keeps_the_slides_z_order_not_the_visible_sets_iteration_order() {
        let mut stream = deck(&slide_with(&[10, 11, 12]));
        stream.extend(envelope(10, message_type::SHAPE, &encoded(&shape(1.0, 0.0, 1.0, 1.0))));
        stream.extend(envelope(11, message_type::SHAPE, &encoded(&shape(2.0, 0.0, 1.0, 1.0))));
        stream.extend(envelope(12, message_type::SHAPE, &encoded(&shape(3.0, 0.0, 1.0, 1.0))));

        let archive = Archive { messages: archive::parse_messages(&stream).unwrap() };
        let renderer = Renderer::new(Path::new("unused.key"), &archive);
        let node = &slide_tree::slides(&archive).unwrap()[0];
        let visible: HashSet<u64> = node.drawable_refs.iter().copied().collect();

        let fragments = renderer.frame_fragments(node, &visible).expect("a well-formed slide must render");
        let (svg, _) = assemble_svg(&fragments, 10.0, 10.0);

        let first = svg.find(r#"x="1""#).unwrap();
        let second = svg.find(r#"x="2""#).unwrap();
        let third = svg.find(r#"x="3""#).unwrap();
        assert!(first < second && second < third, "drawables must paint back-to-front: {svg}");
    }

    #[test]
    fn render_keynote_native_returns_schema_unrecognized_for_a_non_key_zip() {
        let dir = temp_dir("bad");
        let bad_path = dir.join("not-a-key.key");
        std::fs::write(&bad_path, b"definitely not a zip").unwrap();

        let err = render_keynote_native(&bad_path).unwrap_err();

        assert!(matches!(err, PipelineError::KeynoteSchemaUnrecognized(_)));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_keynote_native_returns_schema_unrecognized_when_no_slides_are_found() {
        // A structurally valid .iwa carrying no KN.SlideArchive at all: the
        // envelope parsed, but the slide tree isn't where we expect it, so
        // the caller should be allowed to fall back rather than get an
        // empty deck.
        let stream = envelope(1, 999999, b"not a slide");

        let dir = temp_dir("noslides");
        let key_path = dir.join("fixture.key");
        write_key(&key_path, &stream);

        let err = render_keynote_native(&key_path).unwrap_err();

        assert!(matches!(err, PipelineError::KeynoteSchemaUnrecognized(_)));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extension_bytes_lifts_a_proto2_extension_field_prost_would_have_dropped() {
        let chart = schema::tsch::ChartArchive {
            chart_type: Some(schema::tsch::ChartType::PieChartType2D as i32),
            ..Default::default()
        };
        let chart_bytes = encoded(&chart);

        // Hand-encode `ChartDrawableArchive { super = <empty>, [10000] = chart }`.
        let mut payload = Vec::new();
        prost::encoding::encode_key(1, prost::encoding::WireType::LengthDelimited, &mut payload);
        prost::encoding::encode_varint(0, &mut payload);
        prost::encoding::encode_key(
            CHART_ARCHIVE_EXTENSION_FIELD,
            prost::encoding::WireType::LengthDelimited,
            &mut payload,
        );
        prost::encoding::encode_varint(chart_bytes.len() as u64, &mut payload);
        payload.extend_from_slice(&chart_bytes);

        let lifted = extension_bytes(&payload, CHART_ARCHIVE_EXTENSION_FIELD)
            .expect("the extension field must be found");

        assert_eq!(lifted, chart_bytes.as_slice());
        assert!(
            schema::tsch::ChartDrawableArchive::decode(payload.as_slice())
                .is_ok(),
            "the hand-encoded payload must still be a valid ChartDrawableArchive"
        );
    }

    #[test]
    fn extension_bytes_is_none_when_the_field_is_absent() {
        let payload = encoded(&shape(0.0, 0.0, 1.0, 1.0));

        assert!(extension_bytes(&payload, CHART_ARCHIVE_EXTENSION_FIELD).is_none());
    }

    #[test]
    fn merged_lets_a_child_replace_a_repeated_field_and_keeps_what_it_leaves_unset() {
        let names = |rows: &[&str], columns: &[&str]| schema::tsch::ChartGridArchive {
            row_name: rows.iter().map(|s| s.to_string()).collect(),
            column_name: columns.iter().map(|s| s.to_string()).collect(),
            grid_row: vec![],
        };

        let parent = names(&["a", "b"], &["x"]);
        let child = names(&["c"], &[]);
        let merged = merged([Some(parent), None, Some(child)]).unwrap();

        assert_eq!(merged.row_name, vec!["c"]);
        assert_eq!(merged.column_name, vec!["x"]);
    }

    #[test]
    fn merged_takes_a_nested_message_whole_from_the_child() {
        let color = |r: Option<f32>, g: Option<f32>| schema::tsp::Color { r, g, ..Default::default() };
        let fill = |c| schema::tsd::FillArchive { color: Some(c), ..Default::default() };

        let merged = merged([Some(fill(color(Some(1.0), Some(1.0)))), Some(fill(color(Some(0.5), None)))]).unwrap();

        assert_eq!(merged.color, Some(color(Some(0.5), None)));
    }

    #[test]
    fn axis_non_style_resolves_the_parent_chain() {
        let non_style = |id: u64, parent: Option<u64>, props: generated::ChartAxisNonStyleArchive| {
            let mut payload = encoded(&schema::tsch::ChartAxisNonStyleArchive {
                super_: Some(schema::tss::StyleArchive {
                    parent: parent.map(|identifier| schema::tsp::Reference { identifier, ..Default::default() }),
                    ..Default::default()
                }),
            });
            let props = encoded(&props);
            prost::encoding::encode_key(STYLE_PROPERTIES_EXTENSION_FIELD, prost::encoding::WireType::LengthDelimited, &mut payload);
            prost::encoding::encode_varint(props.len() as u64, &mut payload);
            payload.extend_from_slice(&props);
            RawMessage { identifier: id, message_type: message_type::CHART_AXIS_NON_STYLE, payload }
        };
        let number = |v: f64| Some(schema::tsch::ChartsNsNumberDoubleArchive { number_archive: Some(v) });
        let archive = Archive {
            messages: vec![
                non_style(1, Some(2), generated::ChartAxisNonStyleArchive {
                    tschchartaxisdefaultusermax: number(50.0),
                    ..Default::default()
                }),
                non_style(2, None, generated::ChartAxisNonStyleArchive {
                    tschchartaxisvaluenumberofmajorgridlines: Some(5),
                    tschchartaxisdefaultusermax: number(10.0),
                    ..Default::default()
                }),
            ],
        };
        let renderer = Renderer::new(Path::new("chart.key"), &archive);

        let props = renderer.axis_non_style(1).unwrap();

        assert_eq!(props.tschchartaxisvaluenumberofmajorgridlines, Some(5));
        assert_eq!(props.tschchartaxisdefaultusermax.and_then(|n| n.number_archive), Some(50.0));
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/keynote/{name}.key"))
    }

    /// Real files saved by Keynote 14 through AppleScript: one slide each on
    /// the "Белая" theme, which also ships a dozen master slides that must
    /// not turn into extra deck slides.
    #[test]
    fn every_committed_keynote_fixture_renders_as_one_slide() {
        for name in ["text-and-shapes", "image", "table", "chart", "two-step-build"] {
            let slides = render_at_width(&fixture(name), TEST_WIDTH_PX)
                .unwrap_or_else(|e| panic!("{name}.key should render natively: {e:?}"));
            assert_eq!(slides.len(), 1, "{name}.key");
        }
    }

    #[test]
    fn a_real_keynote_file_carries_its_presenter_notes() {
        let slides = render_at_width(&fixture("text-and-shapes"), TEST_WIDTH_PX).unwrap();

        assert_eq!(slides[0].notes.as_deref(), Some("Первая заметка\nвторая строка"));
    }

    /// Built from a pptx with two click-triggered "Appear" effects that
    /// Keynote.app imported and saved: one frame before any build, one per step.
    #[test]
    fn a_real_keynote_build_renders_one_distinct_frame_per_step() {
        let slides = render_at_width(&fixture("two-step-build"), TEST_WIDTH_PX).unwrap();

        let SlideContent::ImageFrames { base64_pngs } = &slides[0].content else {
            panic!("native Keynote slides must render as ImageFrames");
        };
        assert_eq!(base64_pngs.len(), 3);
        assert_ne!(base64_pngs[0], base64_pngs[1]);
        assert_ne!(base64_pngs[1], base64_pngs[2]);
    }

    /// Share of pixels that differ visibly (summed RGBA delta over 30, which
    /// absorbs antialiasing differences between the two rasterizers).
    fn pixel_diff_ratio(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
        let differing = a
            .pixels()
            .zip(b.pixels())
            .filter(|(pa, pb)| {
                pa.0.iter().zip(pb.0.iter()).map(|(x, y)| (*x as i32 - *y as i32).abs()).sum::<i32>() > 30
            })
            .count();
        differing as f64 / (a.width() * a.height()) as f64
    }

    fn decode_png(base64_png: &str) -> image::RgbaImage {
        image::load_from_memory(&STANDARD.decode(base64_png).unwrap()).unwrap().to_rgba8()
    }

    /// The baseline is Keynote.app's own PDF export of each fixture, which
    /// holds every slide fully built — so it is compared to the last frame.
    #[test]
    #[ignore = "needs Keynote.app; run: cargo test --lib keynote_pixel_diff -- --ignored --nocapture"]
    fn keynote_pixel_diff_native_render_matches_keynote_pdf_export() {
        const MAX_DIFF: f64 = 0.05;
        let dir = temp_dir("pixel-diff");
        let mut failures = Vec::new();
        for name in ["text-and-shapes", "image", "table", "chart", "two-step-build"] {
            let pdf_path = dir.join(format!("{name}.pdf"));
            let script = format!(
                r#"tell application "Keynote"
                    set theDoc to open POSIX file "{}"
                    export theDoc to POSIX file "{}" as PDF
                    close theDoc saving no
                end tell"#,
                fixture(name).display(),
                pdf_path.display()
            );
            let status = std::process::Command::new("osascript").arg("-e").arg(&script).status().unwrap();
            assert!(status.success(), "{name}: Keynote.app PDF export failed");

            let native = render_keynote_native(&fixture(name)).unwrap();
            let baseline = crate::pipeline::pdf::render_pdf(&pdf_path).unwrap();
            assert_eq!(native.len(), baseline.len(), "{name}: slide count");

            for (index, (native, baseline)) in native.iter().zip(&baseline).enumerate() {
                let (SlideContent::ImageFrames { base64_pngs }, SlideContent::Image { base64_png }) =
                    (&native.content, &baseline.content)
                else {
                    panic!("{name}: unexpected slide content kinds");
                };
                let ours = decode_png(base64_pngs.last().unwrap());
                let theirs = image::imageops::resize(
                    &decode_png(base64_png),
                    ours.width(),
                    ours.height(),
                    image::imageops::FilterType::Triangle,
                );
                let ratio = pixel_diff_ratio(&ours, &theirs);
                eprintln!("{name} slide {index}: {:.2}% of pixels differ", ratio * 100.0);
                if ratio > MAX_DIFF {
                    failures.push(format!("{name} slide {index}: {:.2}%", ratio * 100.0));
                }
            }
        }
        std::fs::remove_dir_all(&dir).ok();
        assert!(failures.is_empty(), "over {}% different: {failures:?}", MAX_DIFF * 100.0);
    }
}
