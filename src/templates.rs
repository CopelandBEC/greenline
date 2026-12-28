//! Document templates: PDFs a new document can start from (a firm's sketch
//! pads and note sheets, say), read from a shared folder chosen in Help (F1) ▸ Settings and from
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
    out.sort_by_key(|t| (t.group.to_lowercase(), t.name.to_lowercase()));
    // A file reached two ways (folders that overlap, or a name's case) once.
    let mut seen = std::collections::HashSet::new();
    out.retain(|t| seen.insert(dunce::canonicalize(&t.path).unwrap_or_else(|_| t.path.clone())));
    out
}

/// Copies the PDF at `src` into `dir` (one's own templates) under its own name,
/// or `Name (2).pdf` and so on when another file has that name: a template
/// already there is never replaced. The same file added again is left as it is.
/// Where it's kept.
pub fn add(src: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(src)?;
    std::fs::create_dir_all(dir)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Template".into());
    let ext = src.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "pdf".into());
    for n in 1..1000 {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let to = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(mut f) => {
                use std::io::Write;
                if let Err(e) = f.write_all(&bytes) {
                    drop(f);
                    let _ = std::fs::remove_file(&to);
                    return Err(e);
                }
                return Ok(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::read(&to).is_ok_and(|b| b == bytes) {
                    return Ok(to);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "too many templates of that name"))
}

fn walk(root: &Path, d: &Path, depth: usize, out: &mut Vec<Template>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 2 && !e.file_name().to_string_lossy().starts_with('.') {
                walk(root, &p, depth + 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) && !e.file_name().to_string_lossy().starts_with('.') {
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

    #[test]
    fn a_template_of_the_same_name_is_kept_beside_not_over() {
        let root = std::env::temp_dir().join(format!("greenline-templates-add-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b, own) = (root.join("a"), root.join("b"), root.join("own"));
        for (d, body) in [(&a, "first"), (&b, "second")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("Cover.pdf"), body).unwrap();
        }
        assert_eq!(add(&a.join("Cover.pdf"), &own).unwrap(), own.join("Cover.pdf"));
        assert_eq!(add(&b.join("Cover.pdf"), &own).unwrap(), own.join("Cover (2).pdf"));
        assert_eq!(add(&a.join("Cover.pdf"), &own).unwrap(), own.join("Cover.pdf"), "the same file again: as it was");
        assert_eq!((std::fs::read_to_string(own.join("Cover.pdf")).unwrap(), std::fs::read_to_string(own.join("Cover (2).pdf")).unwrap()), ("first".into(), "second".into()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
