use super::super::archive::Archive;
use super::super::schema;
use super::super::slide_tree::{BuildChunk, SlideNode};
use prost::Message;
use std::collections::HashSet;

/// Resolves a `build_ref` (the identifier of a `KN.BuildArchive` message,
/// as referenced by `SlideArchive.builds` / `BuildChunkArchive.build`) to
/// the single `drawable_ref` it reveals.
///
/// Ground truth, not a heuristic: `KN.BuildArchive` (defined in
/// `KNArchives.proto`, already vendored — confirmed byte-identical against
/// upstream `dunhamsteve/iwork`) is:
/// ```proto
/// message BuildArchive {
///   required .TSP.Reference drawable = 1;
///   required string delivery = 2;
///   required double duration = 3;
///   required .KN.BuildAttributesArchive attributes = 4;
/// }
/// ```
/// i.e. each build step's archive carries exactly one `drawable` reference.
/// `TSD.BuildArchive` does not exist upstream — the plan's premise that the
/// mapping lived there was wrong; it's a `KN` message, in the same file
/// `BuildChunkArchive` already comes from.
///
/// Lookup mirrors `slide_tree::resolve_note_text`'s established pattern:
/// find the message by identifier and attempt to decode it as the expected
/// type, ignoring `message_type` (its exact numeric id was not looked up —
/// unnecessary, since `RawMessage` identifiers are unique across the
/// archive and a decode failure/mismatch already yields `None`).
fn resolve_build_drawable(archive: &Archive, build_ref: u64) -> Option<u64> {
    archive
        .messages
        .iter()
        .find(|m| m.identifier == build_ref)
        .and_then(|m| schema::kn::BuildArchive::decode(m.payload.as_slice()).ok())
        .map(|b| b.drawable.identifier)
}

/// For each build step — the cumulative set of `drawable_ref`s visible at
/// that point (frame N contains everything from frame N-1 plus whatever
/// step N reveals; a real Keynote build-in never hides something already
/// shown earlier in the same pass).
///
/// Resolving which `drawable_ref` a `BuildChunk` reveals requires looking
/// its `build_ref` up in the archive as a `KN.BuildArchive` message (see
/// `resolve_build_drawable` above) — `SlideNode`'s own fields (extracted by
/// Task 3) don't carry that mapping, only the `TSP.Reference` identifiers.
/// So, like `slide_tree::resolve_note_text`, this takes the `Archive`
/// alongside the node rather than only the node, deviating from the
/// brief's originally sketched `fn frames(node) -> ...` signature.
///
/// `BuildChunk`s that share an `index` (multiple shapes animating in on the
/// same build step) are folded into a single frame for that step, not one
/// frame each.
#[allow(dead_code)] // not wired into the conversion pipeline yet (Task 13)
pub fn frames(archive: &Archive, node: &SlideNode) -> Vec<HashSet<u64>> {
    if node.build_chunks.is_empty() {
        return vec![node.drawable_refs.iter().copied().collect()];
    }

    let mut sorted_chunks: Vec<&BuildChunk> = node.build_chunks.iter().collect();
    sorted_chunks.sort_by_key(|c| c.index);

    // Any drawable resolvable from *some* build step is build-revealed, not
    // present from the start.
    let build_drawables: HashSet<u64> = sorted_chunks
        .iter()
        .filter_map(|c| resolve_build_drawable(archive, c.build_ref))
        .collect();

    let mut cumulative: HashSet<u64> = node
        .drawable_refs
        .iter()
        .copied()
        .filter(|d| !build_drawables.contains(d))
        .collect();
    let mut result = vec![cumulative.clone()];

    let mut i = 0;
    while i < sorted_chunks.len() {
        let index = sorted_chunks[i].index;
        while i < sorted_chunks.len() && sorted_chunks[i].index == index {
            if let Some(drawable) = resolve_build_drawable(archive, sorted_chunks[i].build_ref) {
                cumulative.insert(drawable);
            }
            i += 1;
        }
        result.push(cumulative.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::keynote_native::archive::RawMessage;

    /// `message_type` is irrelevant to lookup (see `resolve_build_drawable`
    /// doc comment), so tests use an arbitrary constant for it.
    const BUILD_ARCHIVE_MESSAGE_TYPE: u32 = 999;

    fn build_archive_message(identifier: u64, drawable_ref: u64) -> RawMessage {
        let archive = schema::kn::BuildArchive {
            drawable: schema::tsp::Reference {
                identifier: drawable_ref,
                ..Default::default()
            },
            delivery: String::new(),
            duration: 0.0,
            attributes: schema::kn::BuildAttributesArchive::default(),
        };
        let mut payload = Vec::new();
        archive.encode(&mut payload).unwrap();
        RawMessage {
            identifier,
            message_type: BUILD_ARCHIVE_MESSAGE_TYPE,
            payload,
        }
    }

    #[test]
    fn frames_returns_one_frame_with_every_drawable_when_there_are_no_builds() {
        let archive = Archive { messages: vec![] };
        let node = SlideNode {
            drawable_refs: vec![1, 2, 3],
            note_ref: None,
            build_refs: vec![],
            build_chunks: vec![],
        };

        let result = frames(&archive, &node);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0], HashSet::from([1, 2, 3]));
    }

    #[test]
    fn frames_accumulates_drawables_across_build_steps_in_index_order() {
        let archive = Archive {
            messages: vec![
                // build_ref 10 reveals drawable 2, build_ref 11 reveals drawable 3.
                build_archive_message(10, 2),
                build_archive_message(11, 3),
            ],
        };
        let node = SlideNode {
            drawable_refs: vec![1, 2, 3], // 1 = static background, always visible
            note_ref: None,
            build_refs: vec![10, 11],
            build_chunks: vec![
                BuildChunk { build_ref: 11, index: 1 }, // out of order on purpose
                BuildChunk { build_ref: 10, index: 0 },
            ],
        };

        let result = frames(&archive, &node);

        assert_eq!(result.len(), 3, "1 static frame + 2 build steps");
        assert!(result[0].contains(&1) && !result[0].contains(&2) && !result[0].contains(&3));
        assert!(result[1].contains(&1) && result[1].contains(&2) && !result[1].contains(&3));
        assert!(result[2].contains(&1) && result[2].contains(&2) && result[2].contains(&3));
    }

    #[test]
    fn frames_folds_multiple_build_chunks_sharing_an_index_into_one_frame() {
        // Two shapes animating in together on the same step share `index`.
        let archive = Archive {
            messages: vec![build_archive_message(10, 2), build_archive_message(11, 3)],
        };
        let node = SlideNode {
            drawable_refs: vec![1, 2, 3],
            note_ref: None,
            build_refs: vec![10, 11],
            build_chunks: vec![
                BuildChunk { build_ref: 10, index: 0 },
                BuildChunk { build_ref: 11, index: 0 },
            ],
        };

        let result = frames(&archive, &node);

        assert_eq!(result.len(), 2, "1 static frame + 1 combined build step");
        assert_eq!(result[0], HashSet::from([1]));
        assert_eq!(result[1], HashSet::from([1, 2, 3]));
    }

    #[test]
    fn frames_still_emits_a_frame_for_a_step_whose_build_ref_cannot_be_resolved() {
        // Archive missing the BuildArchive message entirely — decode fails,
        // step contributes nothing new, but the frame is still produced.
        let archive = Archive { messages: vec![] };
        let node = SlideNode {
            drawable_refs: vec![1],
            note_ref: None,
            build_refs: vec![10],
            build_chunks: vec![BuildChunk { build_ref: 10, index: 0 }],
        };

        let result = frames(&archive, &node);

        assert_eq!(result.len(), 2);
        assert_eq!(result[0], HashSet::from([1]));
        assert_eq!(result[1], HashSet::from([1]));
    }
}
