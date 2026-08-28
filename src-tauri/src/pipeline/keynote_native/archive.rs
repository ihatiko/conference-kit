use crate::pipeline::keynote_native::schema;
use crate::pipeline::PipelineError;
use prost::Message;
use std::path::Path;

#[derive(Debug)]
pub struct RawMessage {
    pub identifier: u64,
    pub message_type: u32,
    pub payload: Vec<u8>,
}

#[derive(Debug)]
pub struct Archive {
    /// Все распарсенные сообщения из всех .iwa записей файла,
    /// в порядке появления.
    pub messages: Vec<RawMessage>,
}

/// Decodes iWork's `.iwa` Snappy framing: a sequence of 4-byte-header
/// chunks (type byte `0x00` + 3-byte little-endian compressed length),
/// each followed by that many bytes of raw Snappy-compressed data.
/// Per `dunhamsteve/iwork/index/index.go`.
fn unsnap(framed: &[u8]) -> Result<Vec<u8>, PipelineError> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < framed.len() {
        if pos + 4 > framed.len() {
            return Err(PipelineError::KeynoteSchemaUnrecognized(
                "truncated Snappy frame header".into(),
            ));
        }
        let frame_type = framed[pos];
        if frame_type != 0x00 {
            return Err(PipelineError::KeynoteSchemaUnrecognized(format!(
                "unexpected Snappy frame type byte: 0x{frame_type:02x}"
            )));
        }
        let len = framed[pos + 1] as usize
            | (framed[pos + 2] as usize) << 8
            | (framed[pos + 3] as usize) << 16;
        pos += 4;
        if pos + len > framed.len() {
            return Err(PipelineError::KeynoteSchemaUnrecognized(
                "Snappy frame length exceeds remaining data".into(),
            ));
        }
        let chunk = &framed[pos..pos + len];
        let decompressed = snap::raw::Decoder::new()
            .decompress_vec(chunk)
            .map_err(|e| {
                PipelineError::KeynoteSchemaUnrecognized(format!("Snappy decompress failed: {e}"))
            })?;
        out.extend_from_slice(&decompressed);
        pos += len;
    }
    Ok(out)
}

/// Walks a decompressed `.iwa` stream: back-to-back, varint-length-prefixed
/// `TSP.ArchiveInfo` envelopes, each declaring one or more typed message
/// payloads (`message_infos`) that immediately follow the envelope.
pub fn parse_messages(decompressed: &[u8]) -> Result<Vec<RawMessage>, PipelineError> {
    let mut messages = Vec::new();
    let mut cursor = std::io::Cursor::new(decompressed);
    while (cursor.position() as usize) < decompressed.len() {
        let envelope_len = prost::decode_length_delimiter(&mut cursor).map_err(|e| {
            PipelineError::KeynoteSchemaUnrecognized(format!("bad ArchiveInfo length prefix: {e}"))
        })?;
        let start = cursor.position() as usize;
        let end = start + envelope_len;
        if end > decompressed.len() {
            return Err(PipelineError::KeynoteSchemaUnrecognized(
                "ArchiveInfo envelope truncated".into(),
            ));
        }
        let envelope =
            schema::tsp::ArchiveInfo::decode(&decompressed[start..end]).map_err(|e| {
                PipelineError::KeynoteSchemaUnrecognized(format!("bad ArchiveInfo envelope: {e}"))
            })?;
        let identifier = envelope.identifier.unwrap_or(0);
        let mut payload_pos = end;
        for info in &envelope.message_infos {
            let len = info.length as usize;
            let payload_end = payload_pos + len;
            if payload_end > decompressed.len() {
                return Err(PipelineError::KeynoteSchemaUnrecognized(
                    "message payload truncated".into(),
                ));
            }
            messages.push(RawMessage {
                identifier,
                message_type: info.r#type,
                payload: decompressed[payload_pos..payload_end].to_vec(),
            });
            payload_pos = payload_end;
        }
        cursor.set_position(payload_pos as u64);
    }
    Ok(messages)
}

/// Opens a `.key` file: unzips it, decodes every `.iwa` entry's Snappy
/// framing, and parses the `TSP.ArchiveInfo` envelopes inside into
/// `RawMessage`s. No Keynote-specific slide-tree interpretation here —
/// that belongs to later pipeline stages.
pub fn open(path: &Path) -> Result<Archive, PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        PipelineError::KeynoteSchemaUnrecognized(format!("not a valid .key zip: {e}"))
    })?;

    let mut messages = Vec::new();
    let mut found_iwa = false;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| PipelineError::KeynoteSchemaUnrecognized(e.to_string()))?;
        if !entry.name().ends_with(".iwa") {
            continue;
        }
        found_iwa = true;
        let mut framed = Vec::new();
        std::io::copy(&mut entry, &mut framed)?;
        let decompressed = unsnap(&framed)?;
        messages.extend(parse_messages(&decompressed)?);
    }

    if !found_iwa {
        return Err(PipelineError::KeynoteSchemaUnrecognized(
            "no .iwa entries found in .key archive".into(),
        ));
    }

    Ok(Archive { messages })
}

/// Reads one entry out of a `.key` zip by its package-relative path (e.g.
/// `Data/photo.png`), inferring a MIME type from the path's extension.
/// Resolving an actual `TSP.DataReference` protobuf value into this path
/// string is the orchestration layer's job, not this function's.
#[allow(dead_code)]
pub fn resolve_data_reference(
    path: &Path,
    package_path: &str,
) -> Result<(Vec<u8>, String), PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        PipelineError::KeynoteSchemaUnrecognized(format!("not a valid .key zip: {e}"))
    })?;
    let mut entry = zip.by_name(package_path).map_err(|e| {
        PipelineError::KeynoteSchemaUnrecognized(format!(
            "data reference '{package_path}' not found: {e}"
        ))
    })?;
    let mut bytes = Vec::new();
    std::io::copy(&mut entry, &mut bytes)?;
    let mime = match Path::new(package_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
    {
        Some(ext) if ext == "png" => "image/png",
        Some(ext) if ext == "jpg" || ext == "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    };
    Ok((bytes, mime.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn unsnap_decodes_a_single_frame_back_to_the_original_bytes() {
        let original = b"hello iwa".to_vec();
        let framed = snappy_frame(&original);

        let decoded = unsnap(&framed).expect("unsnap should succeed on a well-formed frame");

        assert_eq!(decoded, original);
    }

    #[test]
    fn unsnap_concatenates_multiple_frames_in_order() {
        let mut framed = snappy_frame(b"first ");
        framed.extend(snappy_frame(b"second"));

        let decoded = unsnap(&framed).expect("unsnap should succeed on multiple frames");

        assert_eq!(decoded, b"first second");
    }

    #[test]
    fn unsnap_rejects_a_frame_whose_type_byte_is_not_zero() {
        let mut framed = snappy_frame(b"whatever");
        framed[0] = 0x01; // only type 0x00 (compressed) is used by iWork's .iwa framing

        assert!(unsnap(&framed).is_err());
    }

    #[test]
    fn unsnap_rejects_a_frame_header_truncated_before_4_bytes() {
        // Type byte plus two of the three length bytes: no panic on the
        // out-of-bounds header read, just a structural error.
        let framed = vec![0x00, 0x01, 0x00];

        assert!(unsnap(&framed).is_err());
    }

    #[test]
    fn unsnap_rejects_a_frame_whose_declared_length_exceeds_remaining_bytes() {
        let mut framed = snappy_frame(b"whatever");
        // Claim more compressed bytes follow than actually do, without
        // touching the type byte.
        framed[1] = 0xff;
        framed[2] = 0xff;
        framed[3] = 0xff;

        assert!(unsnap(&framed).is_err());
    }

    /// Encodes one `TSP.ArchiveInfo` envelope followed by the raw payload
    /// bytes its `message_infos` declares, i.e. one back-to-back record in
    /// the decompressed `.iwa` stream that `parse_messages` walks.
    fn archive_info_envelope(identifier: u64, message_type: u32, payload: &[u8]) -> Vec<u8> {
        let envelope = schema::tsp::ArchiveInfo {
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
        let mut envelope_bytes = Vec::new();
        envelope.encode(&mut envelope_bytes).unwrap();

        let mut stream = Vec::new();
        prost::encode_length_delimiter(envelope_bytes.len(), &mut stream).unwrap();
        stream.extend_from_slice(&envelope_bytes);
        stream.extend_from_slice(payload);
        stream
    }

    #[test]
    fn parse_messages_extracts_identifier_and_payload_from_one_archive_info_envelope() {
        let stream = archive_info_envelope(42, 1000, b"hello");

        let messages = parse_messages(&stream).expect("well-formed envelope must parse");

        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].identifier, 42);
        assert_eq!(messages[0].message_type, 1000);
        assert_eq!(messages[0].payload, b"hello");
    }

    #[test]
    fn parse_messages_walks_multiple_archive_info_envelopes_back_to_back() {
        let mut stream = archive_info_envelope(1, 100, b"aaa");
        stream.extend(archive_info_envelope(2, 200, b"bb"));

        let messages = parse_messages(&stream).expect("well-formed stream must parse");

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].identifier, 1);
        assert_eq!(messages[0].message_type, 100);
        assert_eq!(messages[0].payload, b"aaa");
        assert_eq!(messages[1].identifier, 2);
        assert_eq!(messages[1].message_type, 200);
        assert_eq!(messages[1].payload, b"bb");
    }

    #[test]
    fn parse_messages_rejects_a_truncated_envelope_length_prefix() {
        // A length prefix that claims more bytes than actually follow.
        let mut stream = Vec::new();
        prost::encode_length_delimiter(100, &mut stream).unwrap();
        stream.extend_from_slice(b"short");

        assert!(parse_messages(&stream).is_err());
    }

    #[test]
    fn parse_messages_rejects_a_message_payload_longer_than_the_remaining_bytes() {
        // Envelope decodes fine and declares a 5-byte payload, but only 2
        // bytes actually follow it.
        let mut stream = archive_info_envelope(1, 100, b"hello");
        stream.truncate(stream.len() - 3);

        assert!(parse_messages(&stream).is_err());
    }

    #[test]
    fn open_reads_messages_from_every_iwa_entry_in_the_zip() {
        let stream = archive_info_envelope(7, 500, b"payload");
        let iwa_bytes = snappy_frame(&stream);

        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("fixture.key");
        write_minimal_key_fixture(&key_path, &iwa_bytes);

        let archive = open(&key_path).expect("open should succeed on a well-formed .key");

        assert_eq!(archive.messages.len(), 1);
        assert_eq!(archive.messages[0].identifier, 7);
        assert_eq!(archive.messages[0].message_type, 500);
        assert_eq!(archive.messages[0].payload, b"payload");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_reads_messages_from_multiple_iwa_entries_and_skips_non_iwa_entries() {
        let stream_a = archive_info_envelope(1, 10, b"aa");
        let stream_b = archive_info_envelope(2, 20, b"bbb");

        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-multi-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("fixture.key");

        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        use std::io::Write;
        zip.start_file(
            "Index/Document.iwa",
            zip::write::FileOptions::<()>::default(),
        )
        .unwrap();
        zip.write_all(&snappy_frame(&stream_a)).unwrap();
        zip.start_file("Metadata.plist", zip::write::FileOptions::<()>::default())
            .unwrap();
        zip.write_all(b"not an iwa entry").unwrap();
        zip.start_file(
            "Index/Slide-1.iwa",
            zip::write::FileOptions::<()>::default(),
        )
        .unwrap();
        zip.write_all(&snappy_frame(&stream_b)).unwrap();
        zip.finish().unwrap();

        let archive = open(&key_path).expect("open should succeed with mixed entries");

        assert_eq!(archive.messages.len(), 2);
        let identifiers: Vec<u64> = archive.messages.iter().map(|m| m.identifier).collect();
        assert_eq!(identifiers, vec![1, 2]);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_returns_keynote_schema_unrecognized_when_zip_has_no_iwa_entries() {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-empty-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("empty.key");
        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Metadata.plist", zip::write::FileOptions::<()>::default())
            .unwrap();
        zip.finish().unwrap();

        let err = open(&key_path).unwrap_err();

        assert!(matches!(err, PipelineError::KeynoteSchemaUnrecognized(_)));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_returns_keynote_schema_unrecognized_when_path_is_not_a_zip() {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-notzip-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("notazip.key");
        std::fs::write(&key_path, b"definitely not a zip file").unwrap();

        let err = open(&key_path).unwrap_err();

        assert!(matches!(err, PipelineError::KeynoteSchemaUnrecognized(_)));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolve_data_reference_reads_bytes_and_infers_mime_from_extension() {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-data-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("fixture.key");
        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Data/photo.png", zip::write::FileOptions::<()>::default())
            .unwrap();
        use std::io::Write;
        zip.write_all(b"fake-png-bytes").unwrap();
        zip.finish().unwrap();

        let (bytes, mime) = resolve_data_reference(&key_path, "Data/photo.png").unwrap();

        assert_eq!(bytes, b"fake-png-bytes");
        assert_eq!(mime, "image/png");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolve_data_reference_infers_mime_case_insensitively() {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-data-case-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("fixture.key");
        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Data/PHOTO.PNG", zip::write::FileOptions::<()>::default())
            .unwrap();
        use std::io::Write;
        zip.write_all(b"fake-png-bytes").unwrap();
        zip.finish().unwrap();

        let (_, mime) = resolve_data_reference(&key_path, "Data/PHOTO.PNG").unwrap();

        assert_eq!(mime, "image/png");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolve_data_reference_returns_keynote_schema_unrecognized_when_path_is_missing() {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-keynote-native-data-missing-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("fixture.key");
        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Data/photo.png", zip::write::FileOptions::<()>::default())
            .unwrap();
        use std::io::Write;
        zip.write_all(b"fake-png-bytes").unwrap();
        zip.finish().unwrap();

        let err = resolve_data_reference(&key_path, "Data/missing.png").unwrap_err();

        assert!(matches!(err, PipelineError::KeynoteSchemaUnrecognized(_)));

        std::fs::remove_dir_all(&dir).ok();
    }

    fn write_minimal_key_fixture(path: &Path, iwa_bytes: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(
            "Index/MasterSlide-1.iwa",
            zip::write::FileOptions::<()>::default(),
        )
        .unwrap();
        use std::io::Write;
        zip.write_all(iwa_bytes).unwrap();
        zip.finish().unwrap();
    }
}
