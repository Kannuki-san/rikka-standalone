use rikka_app::prelude::*;

use crate::command::Command;
use crate::editor::VideoEditor;
use crate::wording;
use rikka_video_playback::Readout;

const MODIFIED: &str = "• ";
const SPINNER: f32 = 14.0;

pub(crate) fn status(editor: &VideoEditor) -> impl View {
    let mut name = editor.name();
    if editor.is_modified() {
        name.insert_str(0, MODIFIED);
    }
    let format = wording::format(editor.project().format());
    let settings = button(text(format.clone()).caption().no_wrap())
        .ghost()
        .small()
        .focusless()
        .enabled(Command::ProjectSettings.enabled(editor))
        .on_press(|editor: &mut VideoEditor| Command::ProjectSettings.run(editor));
    let mut identity = Vec::new();
    if editor.is_busy() {
        identity.push(tool_item(motion::swap(
            "video-editor-busy",
            spinner().extent(Length::px(SPINNER)),
        )));
    }
    identity.push(tool_item(text(name).caption().muted().no_wrap()));
    toolbar()
        .divided()
        .gap(Space::SNUG)
        .padding(Inset::xy(Space::NORMAL, Space::TIGHT))
        .group(
            tool_group([tool_item(
                Readout::new(editor.transport().clone(), editor.project().end()).with_frames(),
            )])
            .priority(ToolPriority::Pinned),
        )
        .group(tool_group([tool_item(settings).overflow([
            Command::ProjectSettings
                .entry_named(Label::from(format), editor)
                .icon(MaterialSymbol::TUNE),
        ])]))
        .spacer()
        .group(tool_group(identity).priority(ToolPriority::Low))
        .background(palette().surface)
}
