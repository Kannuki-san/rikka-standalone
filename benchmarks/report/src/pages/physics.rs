use super::{Chart, Page, group};

pub(super) const PHYSICS: Page = Page {
    suite: "physics",
    title: "Rigid body physics",
    about: "The scenes of Box3D's own benchmark, described once and built the same in every \
        engine: no continuous collision, one sleep threshold, the same friction and restitution, \
        and each engine's default solver iterations. Times are for one step of 1/60 s. The engines \
        solve differently, so equal time does not mean equal accuracy.",
    charts: &[
        Chart {
            key: "one-thread",
            title: "One thread",
            about: "Every engine steps the world on a single thread.",
            groups: &[
                group("one-thread/large-pyramid", "Large pyramid"),
                group("one-thread/many-pyramids", "Many pyramids"),
                group("one-thread/joint-grid", "Joint grid"),
                group("one-thread/convex-pile", "Convex pile"),
                group("one-thread/junkyard", "Junkyard"),
                group("one-thread/spinner", "Spinner"),
                group("one-thread/large-world", "Large world"),
                group("one-thread/trees25", "Trees, 25 cm mesh"),
                group("one-thread/trees50", "Trees, 50 cm mesh"),
                group("one-thread/trees100", "Trees, 100 cm mesh"),
                group("one-thread/washer", "Washer"),
            ],
        },
        Chart {
            key: "all-cores",
            title: "One thread per core",
            about: "One thread per physical core. Bullet is left out, as it steps on one thread only.",
            groups: &[
                group("all-cores/large-pyramid", "Large pyramid"),
                group("all-cores/many-pyramids", "Many pyramids"),
                group("all-cores/joint-grid", "Joint grid"),
                group("all-cores/convex-pile", "Convex pile"),
                group("all-cores/junkyard", "Junkyard"),
                group("all-cores/spinner", "Spinner"),
                group("all-cores/large-world", "Large world"),
                group("all-cores/trees25", "Trees, 25 cm mesh"),
                group("all-cores/trees50", "Trees, 50 cm mesh"),
                group("all-cores/trees100", "Trees, 100 cm mesh"),
                group("all-cores/washer", "Washer"),
            ],
        },
    ],
};
