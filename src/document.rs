use std::path::PathBuf;

#[derive(Clone)]
pub struct Document {
    pub path: PathBuf,
    pub size: u64,
    pub title: String,
    pub author: String,
}

impl Document {
    pub fn open(path: PathBuf) -> Result<Self, &'static str> {
        let path = path.canonicalize().map_err(|_| "File is unavailable")?;
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "epub"
                | "pdf"
                | "txt"
                | "rtf"
                | "html"
                | "htm"
                | "doc"
                | "docx"
                | "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "bmp"
        ) {
            return Err("Unsupported file type");
        }
        let metadata = path.metadata().map_err(|_| "File is unavailable")?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("Choose a nonempty regular file");
        }
        // Apply a local ceiling to keep the queue within a bounded upload size.
        if metadata.len() > 200_000_000 {
            return Err("This app accepts files up to 200 MB");
        }
        std::fs::File::open(&path).map_err(|_| "File cannot be read")?;
        let title = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            path,
            size: metadata.len(),
            title,
            author: String::new(),
        })
    }
}

pub fn dropped_paths(data: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(data)
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| url::Url::parse(line).ok())
        .filter(|url| url.host_str().is_none_or(|host| host == "localhost"))
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_accepts_local_percent_encoded_paths() {
        assert_eq!(
            dropped_paths(b"# comment\r\nfile:///tmp/a%20b.epub\r\nhttps://example.org/a.pdf\nfile://remote/tmp/a.pdf"),
            [PathBuf::from("/tmp/a b.epub")]
        );
    }
}
