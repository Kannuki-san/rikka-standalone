use rikka_mime::Family;
use rikka_symbols::MaterialSymbol;

/// The symbol that stands for a file without a picture of its own.
#[must_use]
pub fn file_symbol(family: Family) -> MaterialSymbol {
    match family {
        Family::Folder => MaterialSymbol::FOLDER,
        Family::Image => MaterialSymbol::IMAGE,
        Family::Audio => MaterialSymbol::AUDIO_FILE,
        Family::Video => MaterialSymbol::MOVIE,
        Family::Document => MaterialSymbol::DESCRIPTION,
        Family::Text => MaterialSymbol::DRAFT,
        Family::Archive => MaterialSymbol::FOLDER_ZIP,
        Family::Program => MaterialSymbol::TERMINAL,
        Family::Font => MaterialSymbol::FONT_DOWNLOAD,
        Family::Other => MaterialSymbol::INSERT_DRIVE_FILE,
    }
}
