//! Document templates: PDFs a new document can start from (a firm's sketch
//! pads and note sheets, say), read from a shared folder chosen in F1 and from
//! `<data dir>/templates/`. A new document from one is a copy of it.

use std::path::{Path, PathBuf};

/// A template: the folder it's listed under (its subfolder, else empty), its name and file.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub group: String,
    pub name: String,
    pub path: PathBuf,
}

/// Where templates of one's own are kept.
pub fn own_dir() -> PathBuf {
    crate::sidecar::dir().join("templates")
}

/// The PDFs in `dirs` and their subfolders (two levels down), by folder then
/// name; a subfolder's name is its group (`11 x 17`, say).
pub fn list(dirs: &[PathBuf]) -> Vec<Template> {
    let mut out = Vec::new();
    for d in dirs {
        walk(d, d, 0, &mut out);
    }
    out.sort_by(|a, b| (a.group.to_lowercase(), a.name.to_lowercase()).cmp(&(b.group.to_lowercase(), b.name.to_lowercase())));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

fn walk(root: &Path, d: &Path, depth: usize, out: &mut Vec<Template>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 2 && !e.file_name().to_string_lossy().starts_with('.') {
                walk(root, &p, depth + 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
            let group = p.parent().and_then(|q| q.strip_prefix(root).ok()).map(|g| g.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(Template { group, name, path: p });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_listed_by_subfolder_then_name() {
        let root = std::env::temp_dir().join(format!("greenline-templates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, f) in [("11 x 17", "Pad - Grid.pdf"), ("8.5 x 11", "pad - blank.PDF"), ("8.5 x 11", "notes.txt"), ("", "Cover.pdf")] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(f), b"%PDF-1.7").unwrap();
        }
        let got: Vec<(String, String)> = list(&[root.clone(), root.join("missing")]).into_iter().map(|t| (t.group, t.name)).collect();
        assert_eq!(got, [("".into(), "Cover".into()), ("11 x 17".into(), "Pad - Grid".into()), ("8.5 x 11".into(), "pad - blank".into())]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
