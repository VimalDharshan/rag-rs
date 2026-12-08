//! Access groups for files that cannot declare their own, which today means PDFs.
//!
//! The first of these that exists decides, even if it lists no group:
//! 1. `<file>.pdf.acl` beside the PDF;
//! 2. a file named `.acl` in the PDF's folder, or the nearest parent up to the ingest root;
//! 3. otherwise the groups passed on the command line.
//!
//! With none of them the document has no groups and nobody can see it.

use std::path::Path;

/// True for the files that hold rules, which are not documents.
pub fn is_rule_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == ".acl" || n.to_ascii_lowercase().ends_with(".pdf.acl"))
}

/// Groups for the PDF at `path`, found under the ingest root `root`.
pub fn pdf_groups(root: &Path, path: &Path, fallback: &[String]) -> Vec<String> {
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".acl");
    if let Some(groups) = read_rule(Path::new(&sidecar)) {
        return groups;
    }
    for folder in path.ancestors().skip(1) {
        if let Some(groups) = read_rule(&folder.join(".acl")) {
            return groups;
        }
        if folder == root {
            break;
        }
    }
    fallback.to_vec()
}

/// `None` if there is no rule file. A file that exists but cannot be read grants nothing, so a
/// broken rule never widens access.
fn read_rule(file: &Path) -> Option<Vec<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Some(
            text.trim_start_matches('\u{feff}')
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .flat_map(|line| line.split(','))
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(file = %file.display(), %error, "unreadable ACL file; granting nothing");
            Some(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_beats_folder_beats_fallback_and_the_default_is_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let sub = root.join("hr/pay");
        std::fs::create_dir_all(&sub).unwrap();
        let pdf = sub.join("a.pdf");
        let flag = vec!["flag".to_string()];

        assert!(pdf_groups(root, &pdf, &[]).is_empty(), "deny by default");
        assert_eq!(pdf_groups(root, &pdf, &flag), flag);

        std::fs::write(root.join("hr/.acl"), "# comment\nhr, finance\n").unwrap();
        assert_eq!(pdf_groups(root, &pdf, &flag), vec!["hr", "finance"]);

        std::fs::write(sub.join("a.pdf.acl"), "payroll").unwrap();
        assert_eq!(pdf_groups(root, &pdf, &flag), vec!["payroll"]);

        std::fs::write(sub.join("a.pdf.acl"), "\n").unwrap();
        assert!(
            pdf_groups(root, &pdf, &flag).is_empty(),
            "an empty rule file denies, it does not fall through"
        );
    }

    #[test]
    fn rules_above_the_ingest_root_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".acl"), "outside").unwrap();
        let root = dir.path().join("docs");
        std::fs::create_dir_all(&root).unwrap();
        assert!(pdf_groups(&root, &root.join("a.pdf"), &[]).is_empty());
        assert!(is_rule_file(Path::new("x/.acl")));
        assert!(is_rule_file(Path::new("x/a.PDF.acl")));
        assert!(!is_rule_file(Path::new("x/a.pdf")));
    }
}
