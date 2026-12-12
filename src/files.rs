use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::PCWSTR;

pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "tif", "tiff", "avif", "heic", "heif",
];

pub type File = Arc<Path>;

pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn absolute(path: PathBuf) -> File {
    std::path::absolute(&path).unwrap_or(path).into()
}

/// Explorer order, so that "img2" comes before "img10".
pub fn sort(files: &mut [File]) {
    files.sort_by_cached_key(|f| Natural(wide(f.as_os_str())));
}

#[derive(PartialEq, Eq)]
struct Natural(Vec<u16>);

impl Ord for Natural {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let r = unsafe { StrCmpLogicalW(PCWSTR(self.0.as_ptr()), PCWSTR(other.0.as_ptr())) };
        r.cmp(&0)
    }
}

impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

pub fn siblings(file: &Path) -> Vec<File> {
    let Some(entries) = file.parent().and_then(|d| std::fs::read_dir(d).ok()) else {
        return Vec::new();
    };
    let mut found: Vec<File> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .map(|e| e.path())
        .filter(|p| is_image(p))
        .map(File::from)
        .collect();
    sort(&mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_ignore_case() {
        assert!(is_image(Path::new("a.JPG")));
        assert!(is_image(Path::new("b.Heic")));
        assert!(!is_image(Path::new("c.txt")));
        assert!(!is_image(Path::new("jpg")));
    }

    #[test]
    fn numbers_sort_by_value() {
        let mut files: Vec<File> = ["img10.png", "img2.png", "img1.png"]
            .map(|n| File::from(Path::new(n)))
            .to_vec();
        sort(&mut files);
        let names: Vec<_> = files.iter().map(|f| f.to_str().unwrap()).collect();
        assert_eq!(names, ["img1.png", "img2.png", "img10.png"]);
    }
}
