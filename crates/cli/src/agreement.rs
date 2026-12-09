//! Compares the answer judge's verdicts with review labels on the same answers.
//!
//! The sheet (`labelling.csv`) has one answer per question, the label a reviewer gave it
//! (`supported`, `partly` or `unsupported`), a note, and whether the answer answers the question
//! (`yes`, `partly` or `no`). The judge's verdicts for the same answers (run 1 of the report) are
//! read from the answer report. Only some of the labels were checked line by line against the
//! passages, so they are called review labels.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub notes: String,
    pub answers_question: String,
}

/// Verdict words in the order of the confusion table.
const VERDICTS: [&str; 3] = ["supported", "partly", "unsupported"];

/// The judge's word for a verdict, in the label's vocabulary.
fn judge_word(verdict: &str) -> Option<&'static str> {
    match verdict.trim().to_ascii_lowercase().as_str() {
        "supported" => Some("supported"),
        "partial" => Some("partly"),
        "unsupported" => Some("unsupported"),
        _ => None,
    }
}

/// Splits CSV text into records: quoted fields may hold commas, quotes (doubled) and newlines.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut records, mut record, mut field) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, _) => field.push(c),
            (false, '"') => quoted = true,
            (false, ',') => record.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            (false, _) => field.push(c),
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

pub fn read_sheet(path: &Path) -> Result<Vec<Row>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let records = parse_csv(&text);
    let headers = records
        .first()
        .with_context(|| format!("{} is empty", path.display()))?;
    let col = |name: &str| {
        headers
            .iter()
            .position(|h| h == name)
            .with_context(|| format!("{} has no `{name}` column", path.display()))
    };
    let (id, label, notes, answers) = (
        col("id")?,
        col("label")?,
        col("notes")?,
        col("answers_question")?,
    );
    let mut rows = Vec::new();
    for record in &records[1..] {
        if record.len() <= id.max(label).max(notes).max(answers) {
            bail!("a row in {} has too few columns", path.display());
        }
        rows.push(Row {
            id: record[id].clone(),
            label: record[label].trim().to_ascii_lowercase(),
            notes: record[notes].clone(),
            answers_question: record[answers].trim().to_ascii_lowercase(),
        });
    }
    Ok(rows)
}

/// The judge's verdict for run 1 of each question, from the report's "Per question" table.
pub fn judge_run1(report: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut in_table = false;
    for line in report.lines() {
        if line.starts_with("## ") {
            in_table = line.trim() == "## Per question";
            continue;
        }
        if !in_table || !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 6 || cells[0] == "Question" || cells[0].starts_with("---") {
            continue;
        }
        if let Some(first) = cells[cells.len() - 1].split(',').next() {
            out.insert(cells[0].to_owned(), first.trim().to_owned());
        }
    }
    out
}

pub fn run(sheet: &Path, report: &Path, out: &Path) -> Result<()> {
    let rows = read_sheet(sheet)?;
    let text =
        std::fs::read_to_string(report).with_context(|| format!("reading {}", report.display()))?;
    let judged = judge_run1(&text);
    let md = to_markdown(&rows, &judged)?;
    std::fs::write(out, &md).with_context(|| format!("writing {}", out.display()))?;
    println!("{md}");
    Ok(())
}

pub fn to_markdown(rows: &[Row], judged: &BTreeMap<String, String>) -> Result<String> {
    let mut table = [[0usize; 3]; 3];
    let mut agree = 0;
    let mut disagree = Vec::new();
    for r in rows {
        let Some(label) = VERDICTS.iter().position(|v| *v == r.label) else {
            bail!(
                "{}: label `{}` is not supported, partly or unsupported",
                r.id,
                r.label
            );
        };
        let verdict = judged
            .get(&r.id)
            .with_context(|| format!("{}: no judge verdict in the report", r.id))?;
        let Some(word) = judge_word(verdict) else {
            bail!("{}: unknown judge verdict `{verdict}`", r.id);
        };
        let judge = VERDICTS.iter().position(|v| *v == word).unwrap_or(0);
        table[judge][label] += 1;
        if judge == label {
            agree += 1;
        } else {
            disagree.push((r, verdict.as_str()));
        }
    }

    let mut md = String::from("# Judge against review labels\n\n");
    let _ = writeln!(
        md,
        "The judge's verdict for run 1 of each question, against the review label given to the \
         same answer. The labels are a reviewer's reading of the answer against the passages it \
         cites; only some were checked line by line, so they are review labels, not ground \
         truth. {} answers.\n",
        rows.len()
    );
    let _ = writeln!(md, "Agreement: {agree} of {}.\n", rows.len());
    md.push_str(
        "| Judge \\ Review label | supported | partly | unsupported |\n|---|---|---|---|\n",
    );
    for (i, name) in VERDICTS.iter().enumerate() {
        let _ = writeln!(
            md,
            "| {name} | {} | {} | {} |",
            table[i][0], table[i][1], table[i][2]
        );
    }

    md.push_str("\n## Disagreements\n\n");
    if disagree.is_empty() {
        md.push_str("None.\n");
    } else {
        md.push_str("| Question | Judge | Review label | Note |\n|---|---|---|---|\n");
        for (r, verdict) in &disagree {
            let _ = writeln!(
                md,
                "| {} | {verdict} | {} | {} |",
                r.id,
                r.label,
                r.notes.replace('|', "/").replace('\n', " ")
            );
        }
    }

    let count = |value: &str| rows.iter().filter(|r| r.answers_question == value).count();
    let listed: Vec<String> = rows
        .iter()
        .filter(|r| r.label == "supported" && r.answers_question != "yes")
        .map(|r| format!("{} ({})", r.id, r.answers_question))
        .collect();
    let _ = write!(
        md,
        "\n## Grounded, but does it answer the question?\n\nAnswers that answer the question: \
         {} yes, {} partly, {} no, of {}. Of these, {} were labelled supported and still did not \
         fully answer it",
        count("yes"),
        count("partly"),
        count("no"),
        rows.len(),
        listed.len()
    );
    if listed.is_empty() {
        md.push_str(".\n");
    } else {
        let _ = writeln!(md, ": {}.", listed.join(", "));
    }
    md.push_str(
        "\nThe judge checks whether the answer is supported by its passages, not whether it \
         answers the question, so it cannot catch these.\n",
    );
    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, label: &str, answers: &str) -> Row {
        Row {
            id: id.into(),
            label: label.into(),
            notes: "n".into(),
            answers_question: answers.into(),
        }
    }

    #[test]
    fn counts_agreement_confusion_and_unanswered() {
        let rows = vec![
            row("a", "supported", "yes"),
            row("b", "supported", "no"),
            row("c", "partly", "yes"),
        ];
        let judged: BTreeMap<String, String> =
            [("a", "Supported"), ("b", "Unsupported"), ("c", "Supported")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
        let md = to_markdown(&rows, &judged).unwrap();
        assert!(md.contains("Agreement: 1 of 3."), "{md}");
        assert!(md.contains("| supported | 1 | 1 | 0 |"), "{md}");
        assert!(md.contains("| unsupported | 1 | 0 | 0 |"), "{md}");
        assert!(md.contains("| b | Unsupported | supported | n |"), "{md}");
        assert!(
            md.contains("1 were labelled supported and still did not fully answer it: b (no)."),
            "{md}"
        );
    }

    #[test]
    fn reads_quoted_fields_with_commas_quotes_and_newlines() {
        let got = parse_csv("\u{feff}a,b\r\n\"x, \"\"y\"\"\nz\",2\r\n");
        assert_eq!(got, vec![vec!["a", "b"], vec!["x, \"y\"\nz", "2"]]);
    }

    #[test]
    fn reads_the_first_judge_verdict_of_each_question() {
        let report = "## Per question\n\n| Question | Label | Runs | Citations | Share | Judge |\n|---|---|---|---|---|---|\n| rb01 | stable pass | 10 of 10 | x | y | Partial, Supported, Supported |\n\n## Agent traces\n| z | a | b | c | d | Supported |\n";
        let got = judge_run1(report);
        assert_eq!(got.get("rb01").map(String::as_str), Some("Partial"));
        assert_eq!(got.len(), 1);
    }
}
