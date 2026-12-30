use super::{Chart, Page, group};

pub(super) const APPS: Page = Page {
    suite: "ui-apps",
    title: "Whole applications",
    about: "The same two screens written once per framework and run as real programs, one at a \
        time, in a headless 1920×1080 session at 60 Hz: a grid of colored cells with labels in \
        1000×800, and a list of 10,000 rows. The kernel's own clocks give the processor time of \
        the whole process, so work on other threads counts. The lines on the bars span the runs.",
    charts: &[
        Chart {
            key: "start",
            title: "Start",
            about: "From starting the process to its first window on the screen, with the list of \
                10,000 rows, over 15 starts. The first start finds no cached shaders and is the slow \
                end of the line.",
            groups: &[group("start/startup", "First window")],
        },
        Chart {
            key: "frame",
            title: "Processor time per frame",
            about: "All threads together. A framework that drops frames spends less in total, so \
                read this beside the frame rate.",
            groups: &[
                group("frame/cells-1000-one", "1,000 cells, one changes"),
                group("frame/cells-1000-anim", "1,000 cells, all change"),
                group("frame/cells-3000-anim", "3,000 cells, all change"),
                group("frame/scroll", "Scroll 10,000 rows"),
                group("frame/hover", "Pointer over the rows"),
            ],
        },
        Chart {
            key: "rate",
            title: "Frame rate",
            about: "The display refreshes 60 times a second, so 60 is the most. Higher is better.",
            groups: &[
                group("rate/cells-1000-one", "1,000 cells, one changes"),
                group("rate/cells-1000-anim", "1,000 cells, all change"),
                group("rate/cells-3000-anim", "3,000 cells, all change"),
                group("rate/scroll", "Scroll 10,000 rows"),
            ],
        },
        Chart {
            key: "memory",
            title: "Memory",
            about: "The proportional set size, which splits shared pages among the programs that \
                share them. It includes the graphics driver, tens of megabytes in every program \
                that draws on the graphics card.",
            groups: &[
                group("memory/startup", "10,000 rows, 1 s after the start"),
                group("memory/cells-1000-idle", "1,000 cells at rest"),
            ],
        },
        Chart {
            key: "graphics-memory",
            title: "Graphics memory",
            about: "What the driver says the program holds on the graphics card. Programs it says \
                nothing about are left out.",
            groups: &[
                group("gpu-memory/startup", "10,000 rows, 1 s after the start"),
                group("gpu-memory/cells-1000-idle", "1,000 cells at rest"),
            ],
        },
    ],
};

pub(super) const FRAMES: Page = Page {
    suite: "ui-frames",
    title: "Building frames",
    about: "The operations of js-framework-benchmark on a table with 1,000 rows, inside one \
        process: from the change to the finished list of things to draw, without a graphics card. \
        BUI is missing, as it has no such list to stop at.",
    charts: &[
        Chart {
            key: "table",
            title: "Change a table",
            about: "Each change starts from a freshly made, warmed-up table.",
            groups: &[
                group("table/create-rows", "Create 1,000 rows"),
                group("table/replace-all-rows", "Replace all rows"),
                group("table/partial-update", "Update every 10th row"),
                group("table/select-row", "Select a row"),
                group("table/swap-rows", "Swap two rows"),
                group("table/remove-row", "Remove a row"),
                group("table/create-many-rows", "Create 10,000 rows"),
                group("table/append-rows", "Append 1,000 rows"),
                group("table/clear-rows", "Clear the table"),
            ],
        },
        Chart {
            key: "cells",
            title: "Animate a grid",
            about: "One frame of a grid whose cells change color, all of them or a single one.",
            groups: &[
                group("cells/100-anim", "100 cells, all change"),
                group("cells/1000-anim", "1,000 cells, all change"),
                group("cells/3000-anim", "3,000 cells, all change"),
                group("cells/100-one", "100 cells, one changes"),
                group("cells/1000-one", "1,000 cells, one changes"),
                group("cells/3000-one", "3,000 cells, one changes"),
            ],
        },
    ],
};
