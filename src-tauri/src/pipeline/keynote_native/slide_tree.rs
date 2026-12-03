use super::archive::Archive;
use crate::pipeline::keynote_native::schema;
use crate::pipeline::PipelineError;
use prost::Message;

/// `message_type` ids per `dunhamsteve/iwork`'s `index/keynote.go`:
/// `KN.ShowArchive` (2), `KN.SlideNodeArchive` (4), `KN.SlideArchive` (5).
const SHOW_MESSAGE_TYPE: u32 = 2;
const SLIDE_NODE_MESSAGE_TYPE: u32 = 4;
const SLIDE_ARCHIVE_MESSAGE_TYPE: u32 = 5;
/// Keynote 14's standalone build chunk, referenced from
/// `SlideArchive.build_chunk_refs`. Seen in real files, not in upstream's
/// registry: same field layout as `KN.BuildChunkArchive`, without `index`.
const BUILD_CHUNK_MESSAGE_TYPE: u32 = 153;

/// A `.key` holds far more `KN.SlideArchive`s than the deck has slides: every
/// master/layout slide of the theme is one too. Only the slide tree hanging
/// off `KN.ShowArchive` says which slides are the deck, and in what order.
const MAX_TREE_DEPTH: u32 = 64;

pub struct SlideNode {
    /// `KN.SlideStyleArchive`: carries the background fill.
    pub style_ref: u64,
    pub drawable_refs: Vec<u64>,
    pub note_ref: Option<u64>,
    /// `SlideArchive.builds` is deliberately not carried here: every build
    /// reference that matters also appears as a `BuildChunk.build_ref`, with
    /// the ordering index the renderer actually needs attached to it.
    pub build_chunks: Vec<BuildChunk>,
}

pub struct BuildChunk {
    pub build_ref: u64,
    pub index: u32,
}

/// The deck's visible slides in presentation order: a pre-order walk of the
/// slide tree in `KN.ShowArchive.slideTree`, skipping slides marked
/// hidden ("skipped" in Keynote's UI), the same ones Keynote skips when playing.
pub fn slides(archive: &Archive) -> Result<Vec<SlideNode>, PipelineError> {
    let unrecognized = |reason: String| PipelineError::KeynoteSchemaUnrecognized(reason);
    let find = |id: u64, message_type: u32| {
        archive
            .messages
            .iter()
            .find(|m| m.identifier == id && m.message_type == message_type)
    };

    let show = archive
        .messages
        .iter()
        .find(|m| m.message_type == SHOW_MESSAGE_TYPE)
        .ok_or_else(|| unrecognized("no KN.ShowArchive in .key package".into()))?;
    let show = schema::kn::ShowArchive::decode(show.payload.as_slice())
        .map_err(|e| unrecognized(format!("bad ShowArchive: {e}")))?;
    // Newer Keynote lists the slide nodes flat; older files hang them off a root node.
    let tree = show.slide_tree;
    let top: Vec<u64> = if tree.slides.is_empty() {
        let root = tree
            .root_slide_node
            .ok_or_else(|| unrecognized("KN.ShowArchive has no slide tree".into()))?;
        vec![root.identifier]
    } else {
        tree.slides.iter().map(|r| r.identifier).collect()
    };

    let mut nodes = Vec::new();
    let mut stack: Vec<(u64, u32)> = top.iter().rev().map(|id| (*id, 0)).collect();
    while let Some((node_id, depth)) = stack.pop() {
        if depth > MAX_TREE_DEPTH {
            return Err(unrecognized(format!("slide tree deeper than {MAX_TREE_DEPTH} levels")));
        }
        let node = find(node_id, SLIDE_NODE_MESSAGE_TYPE)
            .ok_or_else(|| unrecognized(format!("slide tree node {node_id} not found")))?;
        let node = schema::kn::SlideNodeArchive::decode(node.payload.as_slice())
            .map_err(|e| unrecognized(format!("bad SlideNodeArchive: {e}")))?;

        if let (Some(slide), false) = (&node.slide, node.is_hidden) {
            let message = find(slide.identifier, SLIDE_ARCHIVE_MESSAGE_TYPE).ok_or_else(|| {
                unrecognized(format!("slide {} not found", slide.identifier))
            })?;
            nodes.push(slide_node(archive, &message.payload)?);
        }
        // Reversed so the stack pops children in their stored order.
        stack.extend(node.children.iter().rev().map(|c| (c.identifier, depth + 1)));
    }
    Ok(nodes)
}

fn slide_node(archive: &Archive, payload: &[u8]) -> Result<SlideNode, PipelineError> {
    let parsed = schema::kn::SlideArchive::decode(payload)
        .map_err(|e| PipelineError::KeynoteSchemaUnrecognized(format!("bad SlideArchive: {e}")))?;
    let build_chunks = if parsed.build_chunks.is_empty() {
        standalone_build_chunks(archive, &parsed.build_chunk_refs)?
    } else {
        parsed
            .build_chunks
            .iter()
            .map(|c| BuildChunk { build_ref: c.build.identifier, index: c.index })
            .collect()
    };
    Ok(SlideNode {
        style_ref: parsed.style.identifier,
        drawable_refs: parsed.drawables.iter().map(|r| r.identifier).collect(),
        note_ref: parsed.note.map(|r| r.identifier),
        build_chunks,
    })
}

/// Keynote 14's chunks carry no `index`: their order is the play order, and
/// an `automatic` chunk plays without a click, as part of the step before
/// it. Automatic chunks before the first click play as the slide opens, so
/// they are left out — their drawables then show from the first frame.
fn standalone_build_chunks(
    archive: &Archive,
    refs: &[schema::tsp::Reference],
) -> Result<Vec<BuildChunk>, PipelineError> {
    let mut chunks = Vec::with_capacity(refs.len());
    let mut step = 0;
    for chunk_ref in refs {
        let message = archive
            .messages
            .iter()
            .find(|m| m.identifier == chunk_ref.identifier && m.message_type == BUILD_CHUNK_MESSAGE_TYPE)
            .ok_or_else(|| {
                PipelineError::KeynoteSchemaUnrecognized(format!(
                    "build chunk {} not found",
                    chunk_ref.identifier
                ))
            })?;
        let chunk = schema::kn::BuildChunkArchive::decode(message.payload.as_slice()).map_err(|e| {
            PipelineError::KeynoteSchemaUnrecognized(format!("bad build chunk: {e}"))
        })?;
        if chunk.automatic != Some(true) {
            step += 1;
        } else if step == 0 {
            continue;
        }
        chunks.push(BuildChunk { build_ref: chunk.build.identifier, index: step });
    }
    Ok(chunks)
}

/// `KN.NoteArchive` (15) and `TSWP.StorageArchive` (2001), per
/// `dunhamsteve/iwork`'s `index/keynote.go` and `index/common.go`.
const NOTE_MESSAGE_TYPE: u32 = 15;
const STORAGE_MESSAGE_TYPE: u32 = 2001;

/// `note_ref` points at a `KN.NoteArchive`, whose `containedStorage` is the
/// `TSWP.StorageArchive` holding the text. `None` when any link is missing
/// or the text is empty.
pub fn resolve_note_text(archive: &Archive, note_ref: Option<u64>) -> Option<String> {
    let payload = |id: u64, message_type: u32| {
        archive
            .messages
            .iter()
            .find(|m| m.identifier == id && m.message_type == message_type)
            .map(|m| m.payload.as_slice())
    };
    let note = schema::kn::NoteArchive::decode(payload(note_ref?, NOTE_MESSAGE_TYPE)?).ok()?;
    let storage = schema::tswp::StorageArchive::decode(payload(
        note.contained_storage.identifier,
        STORAGE_MESSAGE_TYPE,
    )?)
    .ok()?;
    let text = storage.text.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "team testing standard: every test returns Result, even one with no fallible step")]
mod tests {
    use super::*;
    use crate::pipeline::keynote_native::archive::RawMessage;

    fn reference(identifier: u64) -> schema::tsp::Reference {
        schema::tsp::Reference { identifier, ..Default::default() }
    }

    fn message<T: Message>(identifier: u64, message_type: u32, body: &T) -> RawMessage {
        RawMessage { identifier, message_type, payload: body.encode_to_vec() }
    }

    fn slide_with_drawable(drawable: u64) -> schema::kn::SlideArchive {
        schema::kn::SlideArchive { drawables: vec![reference(drawable)], ..Default::default() }
    }

    fn node(slide: u64, hidden: bool, children: &[u64]) -> schema::kn::SlideNodeArchive {
        schema::kn::SlideNodeArchive {
            slide: Some(reference(slide)),
            is_hidden: hidden,
            children: children.iter().map(|c| reference(*c)).collect(),
            ..Default::default()
        }
    }

    fn show(tree: schema::kn::SlideTreeArchive) -> RawMessage {
        message(1, SHOW_MESSAGE_TYPE, &schema::kn::ShowArchive { slide_tree: tree, ..Default::default() })
    }

    fn flat_tree(node_ids: &[u64]) -> schema::kn::SlideTreeArchive {
        schema::kn::SlideTreeArchive {
            slides: node_ids.iter().map(|id| reference(*id)).collect(),
            ..Default::default()
        }
    }

    fn first_drawables(nodes: &[SlideNode]) -> Vec<u64> {
        nodes.iter().map(|n| n.drawable_refs[0]).collect()
    }

    #[test]
    fn test_slides_follows_the_show_slide_list_and_ignores_theme_master_slides() -> Result<(), Box<dyn std::error::Error>> {
        let archive = Archive {
            messages: vec![
                // A master slide: a SlideArchive no slide node points at.
                message(50, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(99)),
                show(flat_tree(&[20, 21])),
                message(21, SLIDE_NODE_MESSAGE_TYPE, &node(31, false, &[])),
                message(20, SLIDE_NODE_MESSAGE_TYPE, &node(30, false, &[])),
                message(31, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(11)),
                message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(10)),
            ],
        };

        let nodes = slides(&archive)?;

        assert_eq!(first_drawables(&nodes), vec![10, 11]);
        Ok(())
    }

    #[test]
    fn test_slides_skips_hidden_slides() -> Result<(), Box<dyn std::error::Error>> {
        let archive = Archive {
            messages: vec![
                show(flat_tree(&[20, 21])),
                message(20, SLIDE_NODE_MESSAGE_TYPE, &node(30, true, &[])),
                message(21, SLIDE_NODE_MESSAGE_TYPE, &node(31, false, &[])),
                message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(10)),
                message(31, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(11)),
            ],
        };

        assert_eq!(first_drawables(&slides(&archive)?), vec![11]);
        Ok(())
    }

    #[test]
    fn test_slides_walks_an_older_root_node_tree_depth_first() -> Result<(), Box<dyn std::error::Error>> {
        let root = schema::kn::SlideNodeArchive {
            children: vec![reference(20), reference(22)],
            ..Default::default()
        };
        let archive = Archive {
            messages: vec![
                show(schema::kn::SlideTreeArchive { root_slide_node: Some(reference(19)), ..Default::default() }),
                message(19, SLIDE_NODE_MESSAGE_TYPE, &root),
                message(20, SLIDE_NODE_MESSAGE_TYPE, &node(30, false, &[21])),
                message(21, SLIDE_NODE_MESSAGE_TYPE, &node(31, false, &[])),
                message(22, SLIDE_NODE_MESSAGE_TYPE, &node(32, false, &[])),
                message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(10)),
                message(31, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(11)),
                message(32, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(12)),
            ],
        };

        assert_eq!(first_drawables(&slides(&archive)?), vec![10, 11, 12]);
        Ok(())
    }

    #[test]
    fn test_slides_is_schema_unrecognized_without_a_show_archive() -> Result<(), Box<dyn std::error::Error>> {
        let archive = Archive {
            messages: vec![message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide_with_drawable(10))],
        };

        assert!(matches!(slides(&archive), Err(PipelineError::KeynoteSchemaUnrecognized(_))));
        Ok(())
    }

    #[test]
    fn test_slides_extracts_note_ref_and_build_chunks() -> Result<(), Box<dyn std::error::Error>> {
        let slide = schema::kn::SlideArchive {
            note: Some(reference(40)),
            build_chunks: vec![schema::kn::BuildChunkArchive {
                build: reference(50),
                index: 2,
                ..Default::default()
            }],
            ..slide_with_drawable(10)
        };
        let archive = Archive {
            messages: vec![
                show(flat_tree(&[20])),
                message(20, SLIDE_NODE_MESSAGE_TYPE, &node(30, false, &[])),
                message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide),
            ],
        };

        let nodes = slides(&archive)?;

        assert_eq!(nodes[0].note_ref, Some(40));
        assert_eq!(nodes[0].build_chunks[0].build_ref, 50);
        assert_eq!(nodes[0].build_chunks[0].index, 2);
        Ok(())
    }

    #[test]
    fn test_slides_reads_keynote_14_standalone_build_chunks_in_play_order() -> Result<(), Box<dyn std::error::Error>> {
        let chunk = |build: u64, automatic: bool| schema::kn::BuildChunkArchive {
            build: reference(build),
            automatic: Some(automatic),
            ..Default::default()
        };
        let slide = schema::kn::SlideArchive {
            build_chunk_refs: vec![reference(60), reference(61), reference(62), reference(63)],
            ..slide_with_drawable(10)
        };
        let archive = Archive {
            messages: vec![
                show(flat_tree(&[20])),
                message(20, SLIDE_NODE_MESSAGE_TYPE, &node(30, false, &[])),
                message(30, SLIDE_ARCHIVE_MESSAGE_TYPE, &slide),
                // plays as the slide opens: not a step at all
                message(60, BUILD_CHUNK_MESSAGE_TYPE, &chunk(50, true)),
                message(61, BUILD_CHUNK_MESSAGE_TYPE, &chunk(51, false)),
                // plays right after the previous click, in the same step
                message(62, BUILD_CHUNK_MESSAGE_TYPE, &chunk(52, true)),
                message(63, BUILD_CHUNK_MESSAGE_TYPE, &chunk(53, false)),
            ],
        };

        let nodes = slides(&archive)?;

        let got: Vec<_> = nodes[0].build_chunks.iter().map(|c| (c.build_ref, c.index)).collect();
        assert_eq!(got, vec![(51, 1), (52, 1), (53, 2)]);
        Ok(())
    }

    #[test]
    fn test_resolve_note_text_follows_the_note_archive_to_its_storage() -> Result<(), Box<dyn std::error::Error>> {
        let note = schema::kn::NoteArchive { contained_storage: reference(21) };
        let storage = schema::tswp::StorageArchive {
            text: vec!["тезисы\nвторая строка".to_string()],
            ..Default::default()
        };
        let archive = Archive {
            messages: vec![
                message(20, NOTE_MESSAGE_TYPE, &note),
                message(21, STORAGE_MESSAGE_TYPE, &storage),
            ],
        };

        assert_eq!(resolve_note_text(&archive, Some(20)), Some("тезисы\nвторая строка".to_string()));
        Ok(())
    }

    #[test]
    fn test_resolve_note_text_is_none_for_an_empty_note() -> Result<(), Box<dyn std::error::Error>> {
        let note = schema::kn::NoteArchive { contained_storage: reference(21) };
        let archive = Archive {
            messages: vec![
                message(20, NOTE_MESSAGE_TYPE, &note),
                message(21, STORAGE_MESSAGE_TYPE, &schema::tswp::StorageArchive::default()),
            ],
        };

        assert_eq!(resolve_note_text(&archive, Some(20)), None);
        Ok(())
    }

    #[test]
    fn test_resolve_note_text_is_none_when_there_is_no_note_ref() -> Result<(), Box<dyn std::error::Error>> {
        let archive = Archive { messages: vec![] };
        assert_eq!(resolve_note_text(&archive, None), None);
        Ok(())
    }

    #[test]
    fn test_resolve_note_text_is_none_when_identifier_is_not_found() -> Result<(), Box<dyn std::error::Error>> {
        let archive = Archive {
            messages: vec![RawMessage {
                identifier: 99,
                message_type: 0,
                payload: vec![],
            }],
        };

        assert_eq!(resolve_note_text(&archive, Some(20)), None);
        Ok(())
    }
}
