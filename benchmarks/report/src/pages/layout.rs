use super::{Chart, Page, group};

pub(super) const LAYOUT: Page = Page {
    suite: "layout",
    title: "Flexbox layout",
    about: "Rikka's layout solver against the engines behind Dioxus and React Native. Every engine \
        gets the same tree with the same styles, and a test checks that they place every box alike.",
    charts: &[
        Chart {
            key: "build",
            title: "Build and lay out",
            about: "Make the whole tree and lay it out once.",
            groups: &[
                group("build/stack-with-flex", "10 flexible boxes"),
                group("build/align-stretch", "10 stretched boxes"),
                group("build/nested-flex", "10 × 10 flexible boxes"),
                group("build/huge-nested", "11,111 nested boxes"),
                group("build/list", "10,000 list rows"),
                group("build/tiles", "2,000 wrapping tiles"),
                group("build/deep", "200 levels deep"),
            ],
        },
        Chart {
            key: "resize",
            title: "Resize the root",
            about: "Change the width of the outermost box and lay out again. No width repeats within \
                64 changes, so results kept for an earlier width do not help. The 11,111 nested \
                boxes and the 200 levels do not depend on that width: there the chart shows how \
                quickly an engine finds out that nothing inside moves.",
            groups: &[
                group("resize/stack-with-flex", "10 flexible boxes"),
                group("resize/align-stretch", "10 stretched boxes"),
                group("resize/nested-flex", "10 × 10 flexible boxes"),
                group("resize/huge-nested", "11,111 nested boxes"),
                group("resize/list", "10,000 list rows"),
                group("resize/tiles", "2,000 wrapping tiles"),
                group("resize/deep", "200 levels deep"),
            ],
        },
        Chart {
            key: "edit-leaf",
            title: "Edit one leaf",
            about: "Change the content size of the leaf in the middle and lay out again, also \
                without repeating a size.",
            groups: &[
                group("edit-leaf/stack-with-flex", "10 flexible boxes"),
                group("edit-leaf/align-stretch", "10 stretched boxes"),
                group("edit-leaf/nested-flex", "10 × 10 flexible boxes"),
                group("edit-leaf/huge-nested", "11,111 nested boxes"),
                group("edit-leaf/list", "10,000 list rows"),
                group("edit-leaf/tiles", "2,000 wrapping tiles"),
                group("edit-leaf/deep", "200 levels deep"),
            ],
        },
    ],
};
