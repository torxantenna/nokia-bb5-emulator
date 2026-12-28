//! Files that the phone can open as a small website.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Something with files in it. Folders are separated by `/`, and paths do not begin with one.
pub trait Files {
    /// What is in this folder, the empty one being the whole; folders end with `/`.
    fn list(&self, folder: &str) -> Option<Vec<String>>;
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}

/// Files in memory, by their paths.
#[derive(Clone, Default)]
pub struct Basket(pub BTreeMap<String, Arc<[u8]>>);

impl Files for Basket {
    fn list(&self, folder: &str) -> Option<Vec<String>> {
        let inside = |path: &String| path.strip_prefix(folder).map(|rest| rest.split_inclusive('/').next().unwrap_or("").to_string());
        let mut names: Vec<String> = self.0.keys().filter_map(inside).collect();
        names.dedup();
        (folder.is_empty() || !names.is_empty()).then_some(names)
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.get(path).map(|data| data.to_vec())
    }
}

/// Files in a folder of the computer, as they are at the moment. Links are left out, as they lead elsewhere.
pub struct Folder(PathBuf);

/// The phone could not take more.
const LARGEST: u64 = 16 << 20;

impl Folder {
    pub fn open(path: &Path) -> Result<Folder, String> {
        let path = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
        if !path.is_dir() {
            return Err(format!("{} is not a folder", path.display()));
        }
        Ok(Folder(path))
    }

    /// The place of a file or folder, if it is really in here.
    fn place(&self, path: &str) -> Option<PathBuf> {
        let mut place = self.0.clone();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if part == "." || part == ".." || part.contains(['\\', ':', '\0']) {
                return None;
            }
            place.push(part);
            if place.symlink_metadata().ok()?.is_symlink() {
                return None;
            }
        }
        place.canonicalize().ok().filter(|p| p.starts_with(&self.0))
    }
}

impl Files for Folder {
    fn list(&self, folder: &str) -> Option<Vec<String>> {
        let entries = self.place(folder)?.read_dir().ok()?.flatten();
        let mut names: Vec<String> = entries
            .filter_map(|e| {
                let (name, kind) = (e.file_name().into_string().ok()?, e.file_type().ok()?);
                let shown = !name.starts_with('.') && !kind.is_symlink();
                shown.then(|| if kind.is_dir() { name + "/" } else { name })
            })
            .collect();
        names.sort();
        Some(names)
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let place = self.place(path)?;
        let about = place.metadata().ok()?;
        // Nothing hidden either, such as passwords that some programs keep in such files.
        let hidden = path.split('/').any(|p| p.starts_with('.'));
        (about.is_file() && about.len() <= LARGEST && !hidden).then(|| std::fs::read(place).ok()).flatten()
    }
}

/// What kind of thing a file is, by its name, as the phone wants to be told.
pub fn kind(path: &str) -> &'static str {
    let ending = path.rsplit_once('.').map_or(String::new(), |(_, ending)| ending.to_ascii_lowercase());
    match &ending[..] {
        "html" | "htm" => "text/html",
        "xhtml" => "application/vnd.wap.xhtml+xml",
        "wml" => "text/vnd.wap.wml",
        "css" => "text/css",
        "js" => "text/javascript",
        "txt" => "text/plain",
        "gif" => "image/gif",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "wbmp" => "image/vnd.wap.wbmp",
        "mid" | "midi" => "audio/midi",
        "mp3" => "audio/mpeg",
        "amr" => "audio/amr",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "3gp" => "video/3gpp",
        "mp4" => "video/mp4",
        "jad" => "text/vnd.sun.j2me.app-descriptor",
        "jar" => "application/java-archive",
        "vcf" => "text/x-vcard",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_folder_and_nothing_outside() {
        let base = std::env::temp_dir().join(format!("bb5-files-{}", std::process::id()));
        std::fs::create_dir_all(base.join("in/sub")).unwrap();
        for file in ["out.txt", "in/a.txt", "in/.hidden", "in/sub/b.txt"] {
            std::fs::write(base.join(file), file).unwrap();
        }
        std::os::unix::fs::symlink(base.join("out.txt"), base.join("in/link.txt")).unwrap();
        std::os::unix::fs::symlink(&base, base.join("in/up")).unwrap();
        let folder = Folder::open(&base.join("in")).unwrap();
        let (list, sub) = (folder.list(""), folder.list("sub/"));
        let good = [folder.read("a.txt"), folder.read("sub/b.txt")];
        let bad = ["../out.txt", "sub/../../out.txt", "link.txt", "up/out.txt", ".hidden", "sub", "none", "/etc/passwd"].map(|p| folder.read(p));
        let lists = [folder.list(".."), folder.list("up/"), folder.list("a.txt")];
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!((list.unwrap(), sub.unwrap()), (vec!["a.txt".into(), "sub/".to_string()], vec!["b.txt".to_string()]));
        assert_eq!(good, [Some(b"in/a.txt".to_vec()), Some(b"in/sub/b.txt".to_vec())]);
        assert!(bad.iter().all(Option::is_none) && lists.iter().all(Option::is_none));
        assert!(Folder::open(&base).is_err());
    }

    #[test]
    fn folders() {
        let basket = Basket(["a.txt", "b/c.gif", "b/d/e.jpg", "b/z.mid"].map(|n| (n.to_string(), [1].into())).into());
        assert_eq!(basket.list("").unwrap(), ["a.txt", "b/"]);
        assert_eq!(basket.list("b/").unwrap(), ["c.gif", "d/", "z.mid"]);
        assert_eq!((basket.list("x/"), Basket::default().list("")), (None, Some(vec![])));
        assert_eq!((kind("b/Z.MID"), kind("none")), ("audio/midi", "application/octet-stream"));
    }
}
