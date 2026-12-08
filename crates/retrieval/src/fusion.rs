use rag_core::{ChunkId, Hit};
use std::collections::HashMap;

/// Reciprocal rank fusion: each list contributes `1 / (k + rank)` per item (rank starts at 1),
/// and items are ordered by their summed contribution. Only ranks matter, so scores from
/// different retrievers (cosine, BM25) never have to be calibrated against each other.
///
/// `k = 60` is the value from the original RRF paper and a common default.
/// The output score is the fused score; ties keep the order of first appearance.
pub fn reciprocal_rank_fusion(lists: &[Vec<Hit>], k: f32) -> Vec<Hit> {
    let mut fused: HashMap<ChunkId, (f32, usize, Hit)> = HashMap::new();
    let mut seen = 0usize;
    for list in lists {
        for (i, hit) in list.iter().enumerate() {
            let contribution = 1.0 / (k + (i + 1) as f32);
            fused
                .entry(hit.chunk_id)
                .and_modify(|(score, _, _)| *score += contribution)
                .or_insert_with(|| {
                    seen += 1;
                    (contribution, seen, hit.clone())
                });
        }
    }
    let mut out: Vec<(f32, usize, Hit)> = fused.into_values().collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    out.into_iter()
        .map(|(score, _, mut hit)| {
            hit.score = score;
            hit
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rag_core::DocumentId;

    fn hit(n: u32) -> Hit {
        let doc = DocumentId::from_source("d");
        Hit {
            chunk_id: ChunkId::new(doc, n),
            doc_id: doc,
            source: "d".into(),
            title: None,
            section: None,
            page: None,
            page_end: None,
            version: None,
            modified: None,
            text: format!("c{n}"),
            score: 0.0,
        }
    }

    fn ids(hits: &[Hit]) -> Vec<String> {
        hits.iter().map(|h| h.text.clone()).collect()
    }

    #[test]
    fn items_in_both_lists_beat_items_in_one() {
        let a = vec![hit(1), hit(2), hit(3)];
        let b = vec![hit(3), hit(4), hit(1)];
        let fused = reciprocal_rank_fusion(&[a, b], 60.0);
        // c1: 1/61 + 1/63, c3: 1/63 + 1/61 -> tie, c1 appeared first. Then c2 (1/62), c4 (1/62).
        assert_eq!(ids(&fused), ["c1", "c3", "c2", "c4"]);
        assert!((fused[0].score - (1.0 / 61.0 + 1.0 / 63.0)).abs() < 1e-6);
    }

    #[test]
    fn single_list_keeps_its_order_and_empty_input_is_empty() {
        let fused = reciprocal_rank_fusion(&[vec![hit(5), hit(6)]], 60.0);
        assert_eq!(ids(&fused), ["c5", "c6"]);
        assert!(reciprocal_rank_fusion(&[], 60.0).is_empty());
        assert!(reciprocal_rank_fusion(&[vec![], vec![]], 60.0).is_empty());
    }

    #[test]
    fn rank_not_score_decides() {
        let mut a = vec![hit(1), hit(2)];
        a[0].score = 0.001;
        a[1].score = 1000.0;
        let fused = reciprocal_rank_fusion(&[a], 60.0);
        assert_eq!(ids(&fused), ["c1", "c2"]);
    }
}
