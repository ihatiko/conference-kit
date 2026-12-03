//! Keynote `.key` rendered natively: archive parsing, slide tree, SVG render.

pub mod archive;
pub mod slide_tree;

pub mod render;

#[allow(clippy::module_inception, reason = "the module holds the renderer the parent is named after")]
mod keynote_native;

pub use keynote_native::render_keynote_native;

pub use iwork_schema as schema;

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
