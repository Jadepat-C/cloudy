//! `cloudy worker`: opens other people's files with other people's code (ffmpeg, libvips, poppler, tesseract), so it
//! runs apart from the server. It has no data folder, database or secrets: it is handed one file's address, and
//! answers with what it made.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64ct::{Base64, Encoding};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::{io::AsyncWriteExt, process::Command};

use crate::kinds::{Kind, kind};

/// Largest file that is copied in to be worked on. Video is read where it is.
const MAX_DOWNLOAD: u64 = 300 << 20;
/// Characters of text kept per file.
pub const MAX_TEXT: usize = 1_000_000;
const MAX_PDF_PAGES: u32 = 1000;
const MAX_OCR_PAGES: u32 = 50;
/// Real video containers only.
const CONTAINERS: &str = "mov,matroska,webm,avi,mpeg,mpegts,flv,asf";

#[derive(Serialize, Deserialize)]
pub struct Job {
    /// Where to read the file; supports ranges.
    pub url: String,
    pub ext: String,
    /// "thumb" or "text"
    pub what: String,
    /// for OCR, e.g. "eng+tha"
    pub languages: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Made {
    /// WebP, base64
    pub thumb: Option<String>,
    pub preview: Option<String>,
    /// "YYYY:MM:DD HH:MM:SS"
    pub taken: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub text: Option<String>,
    /// some of the text was read from pictures of it
    pub ocr: bool,
}

async fn run(program: &str, args: &[&str], seconds: u64) -> anyhow::Result<Vec<u8>> {
    let child = Command::new(program)
        .args(args)
        // only the loaders that are safe on unknown files
        .env("VIPS_BLOCK_UNTRUSTED", "1")
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(seconds), child).await.map_err(|_| anyhow::anyhow!("{program} took too long"))??;
    anyhow::ensure!(out.status.success(), "{program}: {}", String::from_utf8_lossy(&out.stderr).chars().take(300).collect::<String>());
    Ok(out.stdout)
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap_or_default()
}

async fn download(url: &str, to: &Path) -> anyhow::Result<()> {
    let response = reqwest::get(url).await?.error_for_status()?;
    let mut file = tokio::fs::File::create(to).await?;
    let mut stream = response.bytes_stream();
    let mut got = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        got += chunk.len() as u64;
        anyhow::ensure!(got <= MAX_DOWNLOAD, "too large to work on");
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}

/// Small and large WebP of a picture, without its metadata (which may hold where it was taken).
async fn pictures(source: &Path, dir: &Path, made: &mut Made) -> anyhow::Result<()> {
    for (size, quality, preview) in [("320x320>", 75, false), ("2048x2048>", 82, true)] {
        let out = dir.join(if preview { "preview.webp" } else { "thumb.webp" });
        run("vipsthumbnail", &[s(source), "--size", size, "-o", &format!("{}[Q={quality},strip]", s(&out))], 90).await?;
        let bytes = Base64::encode_string(&tokio::fs::read(&out).await?);
        if preview { made.preview = Some(bytes) } else { made.thumb = Some(bytes) }
    }
    Ok(())
}

async fn header(file: &Path, field: &str) -> Option<String> {
    let out = run("vipsheader", &["-f", field, s(file)], 30).await.ok()?;
    Some(String::from_utf8_lossy(&out).trim().to_string()).filter(|v| !v.is_empty())
}

async fn details(file: &Path, made: &mut Made) {
    made.width = header(file, "width").await.and_then(|v| v.parse().ok());
    made.height = header(file, "height").await.and_then(|v| v.parse().ok());
    made.taken = header(file, "exif-ifd2-DateTimeOriginal").await.map(|v| v.chars().take(19).collect());
}

async fn thumbnail(job: &Job, what: Kind, dir: &Path) -> anyhow::Result<Made> {
    let mut made = Made::default();
    let input = dir.join(format!("in.{}", job.ext));
    let frame = dir.join("frame.png");
    match what {
        Kind::Image => {
            download(&job.url, &input).await?;
            pictures(&input, dir, &mut made).await?;
            details(&input, &mut made).await;
        }
        Kind::Raw => {
            download(&job.url, &input).await?;
            // the picture the camera itself put inside
            run("simple_dcraw", &["-e", s(&input)], 90).await?;
            let embedded = ["thumb.jpg", "thumb.ppm"].iter().map(|e| PathBuf::from(format!("{}.{e}", s(&input)))).find(|p| p.exists());
            let embedded = embedded.ok_or_else(|| anyhow::anyhow!("no picture inside"))?;
            pictures(&embedded, dir, &mut made).await?;
            details(&embedded, &mut made).await;
        }
        Kind::Pdf => {
            download(&job.url, &input).await?;
            let stem = dir.join("frame");
            run("pdftoppm", &["-f", "1", "-l", "1", "-singlefile", "-png", "-scale-to", "2048", s(&input), s(&stem)], 90).await?;
            pictures(&frame, dir, &mut made).await?;
        }
        Kind::Video => {
            // read over HTTP, and nothing but real video containers: a playlist in disguise could fetch anything
            let safe = ["-protocol_whitelist", "http,tcp", "-format_whitelist", CONTAINERS];
            let grab = async |at: &str| {
                let mut args = vec!["-nostdin", "-loglevel", "error", "-y"];
                args.extend(safe);
                args.extend(["-ss", at, "-i", &job.url, "-frames:v", "1", "-vf", "scale='min(2048,iw)':-2", s(&frame)]);
                run("ffmpeg", &args, 120).await
            };
            // the very first frame is often black; very short clips have nothing at one second
            if grab("1").await.is_err() || !frame.exists() {
                grab("0").await?;
            }
            pictures(&frame, dir, &mut made).await?;
            let mut args = vec!["-v", "error"];
            args.extend(safe);
            args.extend(["-show_entries", "format_tags=creation_time", "-of", "default=nw=1:nk=1", &job.url]);
            made.taken = run("ffprobe", &args, 60).await.ok().and_then(|o| {
                let t = String::from_utf8_lossy(&o).trim().to_string();
                t.get(..19).map(|t| t.replace('-', ":").replace('T', " "))
            });
        }
        _ => anyhow::bail!("no thumbnail for this kind"),
    }
    Ok(made)
}

async fn ocr(image: &Path, languages: &str) -> anyhow::Result<String> {
    Ok(String::from_utf8_lossy(&run("tesseract", &[s(image), "-", "-l", languages], 180).await?).into_owned())
}

async fn pdf_text(file: &Path, dir: &Path, languages: &str) -> anyhow::Result<(String, bool)> {
    let last = MAX_PDF_PAGES.to_string();
    let out = run("pdftotext", &["-l", &last, "-enc", "UTF-8", s(file), "-"], 180).await?;
    let out = String::from_utf8_lossy(&out);
    // one form feed after every page
    let mut pages: Vec<String> = out.split_terminator('\x0c').map(String::from).collect();
    let mut read = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(900);
    for (i, page) in pages.iter_mut().enumerate() {
        if page.chars().filter(|c| !c.is_whitespace()).count() >= 8 || read >= MAX_OCR_PAGES || tokio::time::Instant::now() > deadline {
            continue;
        }
        let n = (i + 1).to_string();
        let stem = dir.join("page");
        let image = dir.join("page.png");
        run("pdftoppm", &["-f", &n, "-l", &n, "-singlefile", "-r", "200", "-gray", "-png", s(file), s(&stem)], 90).await?;
        page.push_str(&ocr(&image, languages).await?);
        read += 1;
    }
    Ok((pages.join("\n"), read > 0))
}

/// The words in a Word, Excel, PowerPoint or OpenDocument file.
fn office_text(file: &Path) -> anyhow::Result<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(file)?)?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| {
            n.ends_with(".xml")
                && (n == "content.xml"
                    || n == "word/document.xml"
                    || n == "xl/sharedStrings.xml"
                    || n.starts_with("word/header")
                    || n.starts_with("word/footer")
                    || n.starts_with("word/footnotes")
                    || n.starts_with("xl/worksheets/sheet")
                    || n.starts_with("ppt/slides/slide")
                    || n.starts_with("ppt/notesSlides/"))
        })
        .map(|n| n.into_owned())
        .collect();
    names.sort();
    let mut text = String::new();
    for name in names {
        let mut xml = String::new();
        // a small file can unpack into an enormous one
        zip.by_name(&name)?.take(30 << 20).read_to_string(&mut xml).ok();
        // in a sheet, numbers under <v> are mostly indexes into the shared strings: only inline text counts
        let sheet = name.starts_with("xl/worksheets/");
        strip_tags(&xml, sheet, &mut text);
        text.push('\n');
        if text.len() > 4 * MAX_TEXT {
            break;
        }
    }
    Ok(text)
}

/// Text between tags. Words are often split across tags, so only the end of a paragraph, cell or string separates.
fn strip_tags(xml: &str, only_inline: bool, out: &mut String) {
    let mut wanted = !only_inline;
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        if wanted {
            unescape(&rest[..open], out);
        }
        let Some(close) = rest[open..].find('>') else { return };
        let tag = &rest[open + 1..open + close];
        if only_inline && (tag == "t" || tag.starts_with("t ")) {
            wanted = true;
        } else if only_inline && tag == "/t" {
            wanted = false;
            out.push(' ');
        }
        if matches!(tag, "/w:p" | "/a:p" | "/text:p" | "/text:h" | "/si" | "/table:table-cell") {
            out.push('\n');
        } else if tag.starts_with("w:tab") || tag.starts_with("w:br") || tag.starts_with("text:s") || tag.starts_with("text:tab") {
            out.push(' ');
        }
        rest = &rest[open + close + 1..];
    }
}

fn unescape(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok())).and_then(char::from_u32),
        };
        if let Some(c) = c {
            out.push(c);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
}

/// UTF-8, or else the old Thai Windows encoding. Binary files have no text.
fn plain_text(mut bytes: &[u8]) -> Option<String> {
    bytes = &bytes[..bytes.len().min(4 * MAX_TEXT)];
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Some(encoding_rs::UTF_16LE.decode(bytes).0.into_owned());
    }
    if bytes.contains(&0) {
        return None;
    }
    Some(match std::str::from_utf8(bytes) {
        Ok(t) => t.to_string(),
        // cut in the middle of a character
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        Err(_) => encoding_rs::WINDOWS_874.decode(bytes).0.into_owned(),
    })
}

async fn text(job: &Job, what: Kind, dir: &Path) -> anyhow::Result<Made> {
    let input = dir.join(format!("in.{}", job.ext));
    download(&job.url, &input).await?;
    let (text, read) = match what {
        Kind::Text => (plain_text(&tokio::fs::read(&input).await?).unwrap_or_default(), false),
        Kind::Office => {
            let file = input.clone();
            (tokio::task::spawn_blocking(move || office_text(&file)).await??, false)
        }
        Kind::Pdf => pdf_text(&input, dir, &job.languages).await?,
        Kind::Image => {
            let page = dir.join("page.png");
            run("vipsthumbnail", &[s(&input), "--size", "3000x3000>", "-o", s(&page)], 90).await?;
            (ocr(&page, &job.languages).await?, true)
        }
        _ => anyhow::bail!("no text in this kind"),
    };
    let text: String = crate::text::normalize(&text).chars().take(MAX_TEXT).collect();
    Ok(Made { text: Some(text), ocr: read, ..Made::default() })
}

async fn job(Json(job): Json<Job>) -> Result<Json<Made>, (StatusCode, String)> {
    // one at a time, whatever is asked
    static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = BUSY.lock().await;
    let failed = |e: anyhow::Error| (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}"));
    let dir = tempfile::tempdir().map_err(|e| failed(e.into()))?;
    let plain = !job.ext.is_empty() && job.ext.chars().all(|c| c.is_ascii_alphanumeric());
    let what = kind(&job.ext).filter(|_| plain).ok_or_else(|| failed(anyhow::anyhow!("unknown kind")))?;
    let ok_languages = job.languages.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '_');
    if !ok_languages || job.languages.is_empty() {
        return Err(failed(anyhow::anyhow!("bad OCR languages")));
    }
    let made = match job.what.as_str() {
        "thumb" => thumbnail(&job, what, dir.path()).await,
        _ => text(&job, what, dir.path()).await,
    };
    made.map(Json).map_err(failed)
}

#[derive(Serialize, Deserialize)]
pub struct Convert {
    pub url: String,
}

/// Re-encodes a video into something every browser plays, sending it out as it is made: nothing is kept here.
async fn convert(Json(c): Json<Convert>) -> Result<Response, (StatusCode, String)> {
    static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let one = BUSY.lock().await;
    let failed = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let mut child = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-protocol_whitelist", "http,tcp", "-format_whitelist", CONTAINERS, "-i", &c.url])
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-vf", "scale='min(1280,iw)':-2", "-c:v", "libx264", "-preset", "veryfast", "-crf", "24"])
        .args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    let out = child.stdout.take().ok_or_else(|| failed(std::io::Error::other("no output")))?;
    // after the last byte: a failed run must not look like a whole video
    let end = futures::stream::once(async move {
        let _one = one;
        match child.wait().await {
            Ok(s) if s.success() => Ok(Default::default()),
            other => Err(std::io::Error::other(format!("ffmpeg failed: {other:?}"))),
        }
    });
    Ok(Body::from_stream(tokio_util::io::ReaderStream::new(out).chain(end)).into_response())
}

pub async fn serve(bind: &str) -> anyhow::Result<()> {
    let app = Router::new().route("/api/health", get(|| async { "ok" })).route("/job", post(job)).route("/convert", post(convert));
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("worker listening on http://{bind}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_to_words() {
        let mut out = String::new();
        strip_tags("<w:p><w:r><w:t>Hel</w:t></w:r><w:r><w:t>lo &amp; &#3585;</w:t></w:r></w:p><w:p><w:t>two</w:t></w:p>", false, &mut out);
        assert_eq!(out, "Hello & ก\ntwo\n");
        out.clear();
        strip_tags("<c><v>7</v></c><is><t>inline</t></is>", true, &mut out);
        assert_eq!(out.trim(), "inline");
        assert_eq!(plain_text(&[0xA1, 0xD2]).unwrap(), "กา");
        assert!(plain_text(b"\x00\x01").is_none());
    }
}
