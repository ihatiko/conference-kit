// #[allow(dead_code)]: open()/Archive/RawMessage aren't called outside tests
// yet — a later task wires them into the conversion pipeline.
#[allow(dead_code)]
pub mod archive;

// #[allow(dead_code)]: slides()/resolve_note_text() aren't called outside
// tests yet — a later task wires them into the conversion pipeline.
#[allow(dead_code)]
pub mod slide_tree;

pub mod render;

#[allow(dead_code)]
pub mod schema {
    // Module names match prost-build output from .proto package declarations
    pub mod kn {
        include!(concat!(env!("OUT_DIR"), "/kn.rs"));
    }
    pub mod tsa {
        include!(concat!(env!("OUT_DIR"), "/tsa.rs"));
    }
    pub mod tsch {
        include!(concat!(env!("OUT_DIR"), "/tsch.rs"));
    }
    pub mod tsd {
        include!(concat!(env!("OUT_DIR"), "/tsd.rs"));
    }
    pub mod tsk {
        include!(concat!(env!("OUT_DIR"), "/tsk.rs"));
    }
    pub mod tsp {
        include!(concat!(env!("OUT_DIR"), "/tsp.rs"));
    }
    pub mod tss {
        include!(concat!(env!("OUT_DIR"), "/tss.rs"));
    }
    pub mod tswp {
        include!(concat!(env!("OUT_DIR"), "/tswp.rs"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_geometry_archive_type_is_reachable_and_has_defaults() {
        let geometry = schema::tsd::GeometryArchive::default();
        assert!(geometry.position.is_none());
        assert!(geometry.angle.is_none());
    }
}
