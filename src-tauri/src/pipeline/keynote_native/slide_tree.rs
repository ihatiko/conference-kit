use super::archive::Archive;
use crate::pipeline::keynote_native::schema;
use crate::pipeline::PipelineError;
use prost::Message;

/// `KN.SlideArchive`'s `message_type` id, per `dunhamsteve/iwork`'s
/// `index/keynote.go` (`case 5: &KN.SlideArchive{}`) and cross-checked
/// against Apple's own protobuf registry bundled with
/// `psobot/keynote-parser` (`protos/versions/14.5/registry.json`, id `5` ->
/// `"KN.SlideArchive"`). Note: id `6` maps to the identical class name in
/// both sources — Keynote apparently reuses the `SlideArchive` wire shape
/// for master/layout slides under a second id. `5` is used here because it
/// immediately follows `SlideNodeArchive` (id `4`, the slide-tree node
/// wrapper) in the registry's id space, consistent with `5` being the
/// regular presentation slide payload referenced by that tree.
const SLIDE_ARCHIVE_MESSAGE_TYPE: u32 = 5;

pub struct SlideNode {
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

/// Collects every `KN.SlideArchive` message in `archive`, in the order they
/// appear, extracting the `TSP.Reference` identifiers each one holds.
/// Non-`SlideArchive` messages are skipped, not errored on.
pub fn slides(archive: &Archive) -> Result<Vec<SlideNode>, PipelineError> {
    let mut nodes = Vec::new();
    for message in &archive.messages {
        if message.message_type != SLIDE_ARCHIVE_MESSAGE_TYPE {
            continue;
        }
        let parsed = schema::kn::SlideArchive::decode(message.payload.as_slice())
            .map_err(|e| PipelineError::KeynoteSchemaUnrecognized(format!("bad SlideArchive: {e}")))?;

        nodes.push(SlideNode {
            drawable_refs: parsed.drawables.iter().map(|r| r.identifier).collect(),
            note_ref: parsed.note.map(|r| r.identifier),
            build_chunks: parsed
                .build_chunks
                .iter()
                .map(|c| BuildChunk {
                    build_ref: c.build.identifier,
                    index: c.index,
                })
                .collect(),
        });
    }
    Ok(nodes)
}

/// Notes are stored as a `TSWP.StorageArchive` (its `text` field, a list of
/// paragraph strings) under `note_ref`'s identifier. Returns `None` when
/// there is no note reference, no message with that identifier, the message
/// isn't a well-formed `StorageArchive`, or it has no text.
pub fn resolve_note_text(archive: &Archive, note_ref: Option<u64>) -> Option<String> {
    let note_ref = note_ref?;
    let storage = archive
        .messages
        .iter()
        .find(|m| m.identifier == note_ref)
        .and_then(|m| schema::tswp::StorageArchive::decode(m.payload.as_slice()).ok())?;
    if storage.text.is_empty() {
        None
    } else {
        Some(storage.text.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::keynote_native::archive::RawMessage;

    fn slide_archive_message(drawable_ids: &[u64], note_id: Option<u64>) -> RawMessage {
        let archive = schema::kn::SlideArchive {
            drawables: drawable_ids
                .iter()
                .map(|id| schema::tsp::Reference {
                    identifier: *id,
                    ..Default::default()
                })
                .collect(),
            note: note_id.map(|id| schema::tsp::Reference {
                identifier: id,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut payload = Vec::new();
        archive.encode(&mut payload).unwrap();
        RawMessage {
            identifier: 1,
            message_type: SLIDE_ARCHIVE_MESSAGE_TYPE,
            payload,
        }
    }

    #[test]
    fn slides_extracts_drawable_refs_and_note_ref_from_slide_archive_messages() {
        let archive = Archive {
            messages: vec![slide_archive_message(&[10, 11], Some(20))],
        };

        let nodes = slides(&archive).expect("slides should parse a well-formed SlideArchive");

        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].drawable_refs, vec![10, 11]);
        assert_eq!(nodes[0].note_ref, Some(20));
    }

    #[test]
    fn slides_ignores_messages_that_are_not_slide_archives() {
        let archive = Archive {
            messages: vec![RawMessage {
                identifier: 1,
                message_type: 999999,
                payload: vec![],
            }],
        };

        let nodes = slides(&archive).expect("non-slide messages must be skipped, not error");

        assert!(nodes.is_empty());
    }

    #[test]
    fn slides_extracts_build_chunks_with_their_ordering_index() {
        let inner = schema::kn::SlideArchive {
            builds: vec![schema::tsp::Reference {
                identifier: 30,
                ..Default::default()
            }],
            build_chunks: vec![schema::kn::BuildChunkArchive {
                build: schema::tsp::Reference {
                    identifier: 30,
                    ..Default::default()
                },
                index: 0,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut payload = Vec::new();
        inner.encode(&mut payload).unwrap();
        let archive = Archive {
            messages: vec![RawMessage {
                identifier: 1,
                message_type: SLIDE_ARCHIVE_MESSAGE_TYPE,
                payload,
            }],
        };

        let nodes = slides(&archive).expect("slides should parse a well-formed SlideArchive");

        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].build_chunks.len(), 1);
        assert_eq!(nodes[0].build_chunks[0].build_ref, 30);
        assert_eq!(nodes[0].build_chunks[0].index, 0);
    }

    #[test]
    fn resolve_note_text_finds_the_storage_archive_by_identifier() {
        let storage = schema::tswp::StorageArchive {
            text: vec!["тезисы".to_string()],
            ..Default::default()
        };
        let mut payload = Vec::new();
        storage.encode(&mut payload).unwrap();
        let archive = Archive {
            messages: vec![RawMessage {
                identifier: 20,
                message_type: 0,
                payload,
            }],
        };

        assert_eq!(
            resolve_note_text(&archive, Some(20)),
            Some("тезисы".to_string())
        );
    }

    #[test]
    fn resolve_note_text_is_none_when_there_is_no_note_ref() {
        let archive = Archive { messages: vec![] };
        assert_eq!(resolve_note_text(&archive, None), None);
    }

    #[test]
    fn resolve_note_text_is_none_when_identifier_is_not_found() {
        let archive = Archive {
            messages: vec![RawMessage {
                identifier: 99,
                message_type: 0,
                payload: vec![],
            }],
        };

        assert_eq!(resolve_note_text(&archive, Some(20)), None);
    }
}
