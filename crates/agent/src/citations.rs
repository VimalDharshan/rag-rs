/// Finds citation markers in an answer and keeps those that point at a source that was
/// actually provided (`1..=source_count`). A marker is `[2]` or a list such as `[1, 4]`; models
/// write both. Returns the distinct valid numbers in order of first appearance, and how many
/// numbers referred to nothing.
///
/// A number the model invented never becomes a citation; it is only counted.
pub fn extract_citations(answer: &str, source_count: usize) -> (Vec<usize>, usize) {
    let (mut valid, mut invalid) = (Vec::new(), 0);
    let mut rest = answer;
    while let Some(open) = rest.find('[') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(']') else { break };
        let inner = &rest[..close];
        let is_marker = !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b',' || b == b' ')
            && inner.bytes().any(|b| b.is_ascii_digit());
        if is_marker {
            for part in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                match part.parse::<usize>() {
                    Ok(n) if (1..=source_count).contains(&n) => {
                        if !valid.contains(&n) {
                            valid.push(n);
                        }
                    }
                    _ if rag_core::mutation::off("citation_off") => {}
                    _ => invalid += 1,
                }
            }
            rest = &rest[close + 1..];
        }
    }
    (valid, invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_valid_markers_once_in_order() {
        let (v, bad) = extract_citations("A [2]. B [1][2]. C [3].", 3);
        assert_eq!(v, vec![2, 1, 3]);
        assert_eq!(bad, 0);
    }

    #[test]
    fn counts_out_of_range_and_ignores_non_markers() {
        let (v, bad) = extract_citations("x [0] y [7] z [a] w [] v [1", 3);
        assert!(v.is_empty());
        assert_eq!(bad, 2);
        let (v, _) = extract_citations("see arr[1] and é[2]", 2);
        assert_eq!(v, vec![1, 2]);
    }

    #[test]
    fn accepts_comma_separated_lists() {
        let (v, bad) = extract_citations("Rust has none [1, 4]. Also [2,3] and [4, 9].", 4);
        assert_eq!(v, vec![1, 4, 2, 3]);
        assert_eq!(bad, 1);
    }

    #[test]
    fn nested_or_unclosed_brackets_do_not_hide_markers() {
        let (v, _) = extract_citations("[see [2]] and [1", 3);
        assert_eq!(v, vec![2]);
    }

    #[test]
    fn huge_number_does_not_panic() {
        let (v, bad) = extract_citations("[99999999999999999999999]", 3);
        assert!(v.is_empty());
        assert_eq!(bad, 1);
    }
}
