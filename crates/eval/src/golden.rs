use crate::EvalError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// One line of `golden_questions.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoldenQuestion {
    pub id: String,
    pub question: String,
    /// Groups the question is asked as; they decide which chunks are visible.
    pub groups: Vec<String>,
    /// Sources (ingest-relative paths) that answer the question. Any one counts as a hit. Empty
    /// for questions that must NOT be answerable by this user.
    #[serde(default)]
    pub expected_sources: Vec<String>,
    /// Multi-hop questions: every one of these documents is needed for a full answer. Scored as
    /// coverage (how many are in the top k) and "all found", separately from `expected_sources`.
    #[serde(default)]
    pub required_sources: Vec<String>,
    /// Sources that must never appear in the results (the permission leak check).
    #[serde(default)]
    pub forbidden_sources: Vec<String>,
    /// Free-form label such as `lexical` or `paraphrase`, used for a per-category breakdown.
    #[serde(default)]
    pub category: Option<String>,
}

/// Reads a JSON Lines file. Blank lines and lines starting with `#` are ignored. Question ids
/// must be unique.
pub fn load(path: &Path) -> Result<Vec<GoldenQuestion>, EvalError> {
    let display = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|source| EvalError::Io {
        path: display.clone(),
        source,
    })?;
    parse(&text, &display)
}

pub fn parse(text: &str, path: &str) -> Result<Vec<GoldenQuestion>, EvalError> {
    let mut out = Vec::new();
    let mut ids = HashSet::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |message: String| EvalError::Golden {
            path: path.to_owned(),
            line: i + 1,
            message,
        };
        let q: GoldenQuestion = serde_json::from_str(line).map_err(|e| fail(e.to_string()))?;
        if !ids.insert(q.id.clone()) {
            return Err(fail(format!("duplicate id `{}`", q.id)));
        }
        if q.groups.is_empty() {
            return Err(fail("`groups` must not be empty".into()));
        }
        out.push(q);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_skips_comments_and_defaults_optional_fields() {
        let text = "# comment\n\n{\"id\":\"q1\",\"question\":\"Why?\",\"groups\":[\"public\"],\"expected_sources\":[\"a.md\"]}\n";
        let qs = parse(text, "t").unwrap();
        assert_eq!(qs.len(), 1);
        assert!(qs[0].forbidden_sources.is_empty());
        assert_eq!(qs[0].category, None);
    }

    #[test]
    fn rejects_duplicates_empty_groups_and_bad_json_with_line_numbers() {
        let dup = "{\"id\":\"a\",\"question\":\"x\",\"groups\":[\"g\"]}\n{\"id\":\"a\",\"question\":\"y\",\"groups\":[\"g\"]}";
        assert!(matches!(
            parse(dup, "t"),
            Err(EvalError::Golden { line: 2, .. })
        ));
        let none = "{\"id\":\"a\",\"question\":\"x\",\"groups\":[]}";
        assert!(parse(none, "t").is_err());
        assert!(matches!(
            parse("{oops", "t"),
            Err(EvalError::Golden { line: 1, .. })
        ));
    }
}
