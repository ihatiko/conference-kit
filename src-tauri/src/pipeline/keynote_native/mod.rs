pub mod schema {
    // Module names match prost-build output from .proto package declarations
    pub mod kn {
        include!(concat!(env!("OUT_DIR"), "/kn.rs"));
    }
    pub mod tn {
        include!(concat!(env!("OUT_DIR"), "/tn.rs"));
    }
    pub mod tp {
        include!(concat!(env!("OUT_DIR"), "/tp.rs"));
    }
    pub mod tsa {
        include!(concat!(env!("OUT_DIR"), "/tsa.rs"));
    }
    pub mod tsce {
        include!(concat!(env!("OUT_DIR"), "/tsce.rs"));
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
    pub mod tst {
        include!(concat!(env!("OUT_DIR"), "/tst.rs"));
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
