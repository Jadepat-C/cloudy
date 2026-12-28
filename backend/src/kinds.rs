//! What can be made from a file, going by its name.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Image,
    Raw,
    Video,
    Pdf,
    Office,
    Text,
}

pub const IMAGE: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "tif", "tiff", "heic", "heif", "avif"];
pub const RAW: &[&str] = &["dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2", "pef", "srw"];
pub const VIDEO: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg", "ts", "flv", "wmv", "3gp"];
pub const PDF: &[&str] = &["pdf"];
pub const OFFICE: &[&str] = &["docx", "xlsx", "pptx", "odt", "ods", "odp"];
pub const TEXT: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "conf", "log", "rs", "py", "js", "ts",
    "jsx", "tsx", "java", "c", "h", "cpp", "hpp", "cs", "go", "rb", "php", "sh", "sql", "css", "html", "htm", "svg", "tex", "srt",
];

pub fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

pub fn kind(ext: &str) -> Option<Kind> {
    // "ts" is a video stream far less often than it is TypeScript
    [(Kind::Text, TEXT), (Kind::Image, IMAGE), (Kind::Raw, RAW), (Kind::Video, VIDEO), (Kind::Pdf, PDF), (Kind::Office, OFFICE)]
        .into_iter()
        .find(|(_, list)| list.contains(&ext))
        .map(|(k, _)| k)
}

fn all(kinds: &[Kind]) -> Vec<String> {
    [IMAGE, RAW, VIDEO, PDF, OFFICE, TEXT]
        .concat()
        .into_iter()
        .filter(|e| kind(e).is_some_and(|k| kinds.contains(&k)))
        .map(String::from)
        .collect()
}

/// Extensions that get a thumbnail. Office files need the document server to draw them.
pub fn with_thumbnail(office: bool) -> Vec<String> {
    let mut out = all(&[Kind::Image, Kind::Raw, Kind::Video, Kind::Pdf]);
    if office {
        out.extend(all(&[Kind::Office]));
    }
    out
}
/// Extensions whose content is searchable.
pub fn with_text() -> Vec<String> {
    all(&[Kind::Image, Kind::Pdf, Kind::Office, Kind::Text])
}
/// Extensions shown under Photos.
pub fn pictures() -> Vec<String> {
    all(&[Kind::Image, Kind::Raw])
}
/// Extensions shown under Videos.
pub fn videos() -> Vec<String> {
    all(&[Kind::Video])
}
