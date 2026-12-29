use ade_tools::{BASH, EDIT, JOB, VIEW, WRITE};
use rikka_agent::Access;
use rikka_llm::json;

use crate::support::{Project, named};

#[tokio::test]
async fn tools_tell_reads_edits_and_actions_apart() {
    let project = Project::open();
    let calls = [
        (
            BASH,
            json!({ "command": "cd src && rg -n main | head" }),
            Access::Reads,
        ),
        (BASH, json!({ "command": "cat a.rs > b.rs" }), Access::Acts),
        (
            BASH,
            json!({ "command": "sed -i s/a/b/ a.rs" }),
            Access::Acts,
        ),
        (
            BASH,
            json!({ "command": "cat a.rs; cargo test" }),
            Access::Acts,
        ),
        (BASH, json!({}), Access::Acts),
        (JOB, json!({ "action": "output", "id": 1 }), Access::Reads),
        (JOB, json!({ "action": "stop", "id": 1 }), Access::Acts),
        (VIEW, json!({ "path": "a.png" }), Access::Reads),
        (EDIT, json!({ "path": "a.rs", "edits": [] }), Access::Edits),
        (
            WRITE,
            json!({ "path": "a.rs", "content": "" }),
            Access::Edits,
        ),
    ];

    for (stem, input, access) in calls {
        let function = project
            .function(&named(stem))
            .unwrap_or_else(|| panic!("{stem} is declared"));
        assert_eq!(function.access(&input), access, "{stem} {input}");
    }
}
