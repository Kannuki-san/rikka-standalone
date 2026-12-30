use rikka_humanoid::folded_name;
use rikka_mmd::PmxPanel;

pub(crate) fn panel(name: &str) -> Option<PmxPanel> {
    let folded = folded_name(name);
    let plain = folded.trim_end_matches(['右', '左', '2', '3']);
    Some(match plain {
        "真面目" | "困る" | "にこり" | "怒り" | "上" | "下" | "前" | "寄せ" => {
            PmxPanel::Eyebrow
        }
        "まばたき"
        | "笑い"
        | "ウィンク"
        | "なごみ"
        | "はぅ"
        | "びっくり"
        | "じと目"
        | "キリッ"
        | "はちゅ目"
        | "星目"
        | "はぁと"
        | "瞳小"
        | "瞳大"
        | "恐ろしい子!"
        | "ハイライト消し"
        | "目尻_上げ"
        | "目尻_下げ"
        | "目頭_上げ"
        | "目頭_下げ"
        | "下まつ毛上げ"
        | "下まつ毛下げ" => PmxPanel::Eye,
        "あ" | "い" | "う" | "え" | "お" | "ん" | "ワ" | "えー" | "ω" | "ω□" | "∧" | "▲"
        | "はんっ!" | "にやり" | "にっこり" | "ぺろっ" | "てへぺろ" | "ほほ" | "口角上げ"
        | "口角下げ" | "口横広げ" => PmxPanel::Mouth,
        "頬染め" | "照れ" | "涙" | "がーん" | "青ざめ" => PmxPanel::Other,
        _ => return None,
    })
}
