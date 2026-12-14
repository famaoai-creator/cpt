// Match a document opening, not an HTML example embedded in prose or JSON.
fn html_start(body: &[u8]) -> bool {
    let mut body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body).trim_ascii_start();
    while let Some(comment) = body.strip_prefix(b"<!--") {
        let Some(end) = comment.windows(3).position(|w| w == b"-->") else { return false };
        body = comment[end + 3..].trim_ascii_start();
    }
    ["<html", "<!doctype html"].iter().any(|tag| {
        body.get(..tag.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(tag.as_bytes()))
            && body.get(tag.len()).is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
    })
}

/// Choose a reader from the normalized HTTP media type, final URL path,
/// then at most the first KiB of the response. Never fetch the URL here.
pub fn url_extension(content_type: &str, final_url: &str, bytes: &[u8]) -> Option<String> {
    let typed = match content_type {
        "application/pdf" => Some("pdf"),
        "text/html" | "application/xhtml+xml" => Some("html"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/vnd.ms-excel.sheet.macroenabled.12" => Some("xlsm"),
        "application/msword" => Some("doc"),
        "application/vnd.ms-powerpoint" => Some("ppt"),
        "text/csv" => Some("csv"),
        "text/tab-separated-values" => Some("tsv"),
        "application/json" => Some("json"),
        "application/yaml" | "application/x-yaml" | "text/yaml" => Some("yaml"),
        "text/plain" => Some("txt"),
        "text/markdown" => Some("md"),
        _ => None,
    };
    if let Some(ext) = typed {
        return Some(ext.to_string());
    }
    let url = final_url.split(['?', '#']).next()?;
    let path = url.split_once("://").map_or(url, |(_, rest)| rest.split_once('/').map_or("", |(_, path)| path));
    // A trailing slash denotes an empty filename. Never copy an arbitrary URL suffix.
    if let Some((_, ext)) = path.rsplit('/').next()?.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) {
        if let Some(known) = crate::EXTENSIONS.iter().find(|known| known.eq_ignore_ascii_case(ext)) {
            return Some((*known).into());
        }
    }
    // CSV exports are also commonly served with the Excel media type.
    if content_type == "application/vnd.ms-excel" {
        return Some("xls".into());
    }
    // Sniff what the server gave before giving up: a PDF or HTML page mistyped as
    // octet-stream is still read as what it is.
    let body = &bytes[..bytes.len().min(1024)];
    if body.starts_with(b"%PDF") {
        return Some("pdf".into());
    }
    // Keep legacy text encodings readable, but reject binary control bytes.
    if body.iter().any(|b| b.is_ascii_control() && !b.is_ascii_whitespace()) {
        return None;
    }
    Some(if html_start(body) { "html" } else { "txt" }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_type_then_path_then_body() {
        let url = "https://example.org/data.CSV?file=a.pdf#b.md";
        assert_eq!(url_extension("application/json", url, b"%PDF").as_deref(), Some("json"));
        assert_eq!(url_extension("", url, b"%PDF").as_deref(), Some("csv"));
        let bare = "https://example.md?path=/a.csv";
        assert_eq!(url_extension("", bare, b"%PDF-1.4").as_deref(), Some("pdf"));
        assert_eq!(url_extension("application/octet-stream", bare, b"<!DOCTYPE HTML>").as_deref(), Some("html"));
        assert_eq!(url_extension("", bare, "日本語の資料".as_bytes()).as_deref(), Some("txt"));
    }

    #[test]
    fn sniffing_preserves_text_and_respects_the_prefix_limit() {
        let url = "https://example.org/folder.pdf/";
        for text in ["see <html> here", "<htmlish>", r#"{"example":"<html>"}"#] {
            assert_eq!(url_extension("", url, text.as_bytes()).as_deref(), Some("txt"));
        }
        assert_eq!(url_extension("", url, "\u{feff} \n<HtML lang='ja'>".as_bytes()).as_deref(), Some("html"));
        assert_eq!(url_extension("", url, b"<!-- header --> <html>").as_deref(), Some("html"));
        let mut bytes = vec![b'a'; 1025];
        bytes[1024] = 0;
        assert_eq!(url_extension("", url, &bytes).as_deref(), Some("txt"));
        bytes[1023] = 0;
        assert_eq!(url_extension("", url, &bytes), None);
    }

    #[test]
    fn office_downloads_without_filenames() {
        assert_eq!(url_extension("application/vnd.ms-excel", "https://example.org/report.csv", b"a,b").as_deref(), Some("csv"));
        for (mime, ext) in [
            ("application/vnd.ms-excel.sheet.macroenabled.12", "xlsm"),
            ("application/msword", "doc"),
            ("application/vnd.ms-powerpoint", "ppt"),
            ("application/vnd.ms-excel", "xls"),
        ] {
            assert_eq!(url_extension(mime, "https://example.org/download", b"\0").as_deref(), Some(ext));
        }
    }

    #[test]
    fn unknown_binary_is_not_plain_text() {
        for body in [b"PK\x03\x04".as_slice(), b"\x89PNG\r\n\x1a\n", b"\0<html>"] {
            assert_eq!(url_extension("", "https://example.org/download", body), None);
        }
    }
}
