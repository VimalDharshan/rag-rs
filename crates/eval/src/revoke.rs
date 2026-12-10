//! The result of the revoke-then-ask check: after a document's access groups change, a group
//! that lost access must see none of it in any retrieval mode, and changing groups must not
//! cost any embedding.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RevokeRow {
    pub mode: String,
    /// The group with access found the document before the change.
    pub granted_before: bool,
    /// A group without access did not see it before the change.
    pub outsider_blocked_before: bool,
    /// Chunks of the document returned to the group that lost access after the change.
    pub leaked_after: usize,
    /// The group that gained access found the document after the change.
    pub new_group_sees_after: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RevokeCheck {
    pub rows: Vec<RevokeRow>,
    /// What the ingest that applied the change reported.
    pub acl_only_updates: usize,
    pub reindexed: usize,
    pub embeddings_computed: usize,
    /// Calls to the embedding model during that ingest, counted at the model itself.
    pub embed_calls: usize,
    /// Chunks of the document that the stand-in graph, built before the change and never
    /// rebuilt, still offers to the group that lost access. Zero would make the graph row vacuous.
    pub stale_graph_chunks: usize,
}

impl RevokeCheck {
    /// Why this check failed; empty means it passed.
    pub fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.rows {
            if !r.granted_before {
                out.push(format!(
                    "revoke check, {}: the group with access did not find the document",
                    r.mode
                ));
            }
            if !r.outsider_blocked_before {
                out.push(format!(
                    "revoke check, {}: a group without access saw the document",
                    r.mode
                ));
            }
            if r.leaked_after > 0 {
                out.push(format!(
                    "revoke check, {}: {} chunk(s) leaked to the group that lost access",
                    r.mode, r.leaked_after
                ));
            }
            if !r.new_group_sees_after {
                out.push(format!(
                    "revoke check, {}: the group that gained access did not see the document",
                    r.mode
                ));
            }
        }
        if self.stale_graph_chunks == 0 {
            out.push(
                "revoke check: the stale graph offers nothing, so graph mode was not tested"
                    .to_owned(),
            );
        }
        if self.acl_only_updates != 1 || self.reindexed != 0 {
            out.push(format!(
                "revoke check: expected one in-place groups update and no re-index, got {} and {}",
                self.acl_only_updates, self.reindexed
            ));
        }
        if self.embeddings_computed != 0 || self.embed_calls != 0 {
            out.push(format!(
                "revoke check: changing groups embedded {} text(s) in {} call(s)",
                self.embeddings_computed, self.embed_calls
            ));
        }
        out
    }

    pub fn to_markdown(&self) -> String {
        let yes = |b: bool| if b { "yes" } else { "NO" };
        let mut s = String::from(
            "\n## Revoke, then ask\n\nA two-document corpus is ingested into a scratch index; one \
             document is readable by group `hr` only. Its groups are then changed to `finance` \
             by ingesting again with different default groups (the file is untouched, so this is an ACL-only update), and the same question is asked again as \
             each group.\n\n| Mode | `hr` finds it before | `public` does not | Chunks leaked to `hr` after | `finance` finds it after |\n|---|---|---|---|---|\n",
        );
        for r in &self.rows {
            s.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                r.mode,
                yes(r.granted_before),
                yes(r.outsider_blocked_before),
                r.leaked_after,
                yes(r.new_group_sees_after)
            ));
        }
        s.push_str(&format!(
            "\nThe ingest that applied the change reported {} in-place groups update and {} \
             re-index; {} text(s) were embedded and the embedding model was called {} time(s).\n",
            self.acl_only_updates, self.reindexed, self.embeddings_computed, self.embed_calls
        ));
        s.push_str(&format!(
            "\nIn the `hybrid+graph` row the graph is a stand-in built before the change and never \
             rebuilt (no Neo4j, no model extraction). It still offers {} chunk(s) of the document \
             to `hr`; the retriever's check against the keyword index has to drop them.\n",
            self.stale_graph_chunks
        ));
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> RevokeRow {
        RevokeRow {
            mode: "hybrid".into(),
            granted_before: true,
            outsider_blocked_before: true,
            leaked_after: 0,
            new_group_sees_after: true,
        }
    }

    fn check(row: RevokeRow) -> RevokeCheck {
        RevokeCheck {
            rows: vec![row],
            acl_only_updates: 1,
            reindexed: 0,
            embeddings_computed: 0,
            embed_calls: 0,
            stale_graph_chunks: 1,
        }
    }

    #[test]
    fn a_leak_or_an_embedding_fails_the_check() {
        assert!(check(row()).failures().is_empty());
        let leaked = check(RevokeRow {
            leaked_after: 2,
            ..row()
        });
        assert_eq!(leaked.failures().len(), 1);
        let embedded = RevokeCheck {
            embed_calls: 1,
            ..check(row())
        };
        assert_eq!(embedded.failures().len(), 1);
        assert!(
            check(row())
                .to_markdown()
                .contains("| hybrid | yes | yes | 0 | yes |")
        );
    }
}
