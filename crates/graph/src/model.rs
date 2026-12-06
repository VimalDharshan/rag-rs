//! Typed graph data and the validation that stands between model output and the database.
//!
//! The model's JSON is untrusted. Everything it returns is parsed into loose `Raw*` types first,
//! then each item is checked against the chunk it came from and either accepted into a typed
//! `ChunkGraph` or counted as rejected. One bad item never discards its neighbours.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_ENTITIES_PER_CHUNK: usize = 15;
pub const MAX_RELATIONS_PER_CHUNK: usize = 20;
const MIN_NAME_CHARS: usize = 2;
const MAX_NAME_CHARS: usize = 80;

macro_rules! closed_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }

            /// Case-insensitive parse; anything outside the list is `None`.
            pub fn parse(s: &str) -> Option<Self> {
                let s = s.trim();
                Self::ALL.iter().copied().find(|v| v.as_str().eq_ignore_ascii_case(s))
            }
        }
    };
}

closed_enum! {
    /// What kind of thing an entity is.
    EntityKind {
        Concept => "concept",
        Type => "type",
        Trait => "trait",
        Function => "function",
        Keyword => "keyword",
        Tool => "tool",
        Other => "other",
    }
}

closed_enum! {
    /// How two entities are related, from the source text's point of view.
    RelationKind {
        IsA => "is_a",
        PartOf => "part_of",
        Uses => "uses",
        Requires => "requires",
        Provides => "provides",
        Enables => "enables",
        Prevents => "prevents",
        ContrastsWith => "contrasts_with",
        RelatedTo => "related_to",
    }
}

/// An accepted entity: its display name, normalized key and kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entity {
    pub key: String,
    pub name: String,
    pub kind: EntityKind,
}

/// An accepted relation; both endpoints are keys of entities accepted for the same chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Relation {
    pub source: String,
    pub kind: RelationKind,
    pub target: String,
}

/// What was accepted for one chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChunkGraph {
    pub entities: Vec<Entity>,
    pub relations: Vec<Relation>,
}

// ---- raw model output ------------------------------------------------------------------

/// The JSON shape asked of the model: one entry per chunk in the batch.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RawBatch {
    pub chunks: Vec<RawChunk>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RawChunk {
    /// The number the chunk had in the prompt (1-based).
    pub chunk: usize,
    #[serde(default)]
    pub entities: Vec<RawEntity>,
    #[serde(default)]
    pub relations: Vec<RawRelation>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RawEntity {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RawRelation {
    pub source: String,
    pub relation: String,
    pub target: String,
}

/// Why items were thrown away, summed over a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rejections {
    pub bad_name: usize,
    /// The name does not occur in the chunk's text: a likely hallucination.
    pub not_in_text: usize,
    pub unknown_kind: usize,
    pub unknown_relation: usize,
    /// A relation whose endpoint is not an accepted entity of the same chunk.
    pub dangling_relation: usize,
    pub self_relation: usize,
    pub duplicate: usize,
    pub over_limit: usize,
    /// Batch entries for chunk numbers that were not in the prompt, or repeated.
    pub bad_chunk_number: usize,
}

impl Rejections {
    pub fn total(&self) -> usize {
        self.bad_name
            + self.not_in_text
            + self.unknown_kind
            + self.unknown_relation
            + self.dangling_relation
            + self.self_relation
            + self.duplicate
            + self.over_limit
            + self.bad_chunk_number
    }

    pub fn add(&mut self, o: &Rejections) {
        self.bad_name += o.bad_name;
        self.not_in_text += o.not_in_text;
        self.unknown_kind += o.unknown_kind;
        self.unknown_relation += o.unknown_relation;
        self.dangling_relation += o.dangling_relation;
        self.self_relation += o.self_relation;
        self.duplicate += o.duplicate;
        self.over_limit += o.over_limit;
        self.bad_chunk_number += o.bad_chunk_number;
    }
}

/// Lowercases, drops backticks and surrounding punctuation, collapses whitespace. Entities are
/// merged across chunks and documents by this key.
pub fn normalize(name: &str) -> String {
    let lowered = name.replace('`', "").to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    let joined = words.join(" ");
    joined
        .trim_matches(|c: char| ".,;:!\"'()[]{}".contains(c))
        .trim()
        .to_owned()
}

/// Checks one chunk's raw output against its text.
pub fn validate(raw: RawChunk, chunk_text: &str) -> (ChunkGraph, Rejections) {
    let haystack = normalize_text(chunk_text);
    let mut rej = Rejections::default();
    let mut entities: BTreeMap<String, Entity> = BTreeMap::new();

    for e in raw.entities {
        if entities.len() >= MAX_ENTITIES_PER_CHUNK {
            rej.over_limit += 1;
            continue;
        }
        let key = normalize(&e.name);
        let chars = key.chars().count();
        if !(MIN_NAME_CHARS..=MAX_NAME_CHARS).contains(&chars)
            || key.chars().all(|c| !c.is_alphabetic())
        {
            rej.bad_name += 1;
            continue;
        }
        let Some(kind) = EntityKind::parse(&e.kind) else {
            rej.unknown_kind += 1;
            continue;
        };
        if !haystack.contains(&key) {
            rej.not_in_text += 1;
            continue;
        }
        if entities.contains_key(&key) {
            rej.duplicate += 1;
            continue;
        }
        entities.insert(
            key.clone(),
            Entity {
                key,
                name: e.name.trim().replace('`', ""),
                kind,
            },
        );
    }

    let mut relations: Vec<Relation> = Vec::new();
    for r in raw.relations {
        if relations.len() >= MAX_RELATIONS_PER_CHUNK {
            rej.over_limit += 1;
            continue;
        }
        let Some(kind) = RelationKind::parse(&r.relation) else {
            rej.unknown_relation += 1;
            continue;
        };
        let (source, target) = (normalize(&r.source), normalize(&r.target));
        if !entities.contains_key(&source) || !entities.contains_key(&target) {
            rej.dangling_relation += 1;
            continue;
        }
        if source == target {
            rej.self_relation += 1;
            continue;
        }
        let rel = Relation {
            source,
            kind,
            target,
        };
        if relations.contains(&rel) {
            rej.duplicate += 1;
            continue;
        }
        relations.push(rel);
    }

    (
        ChunkGraph {
            entities: entities.into_values().collect(),
            relations,
        },
        rej,
    )
}

fn normalize_text(text: &str) -> String {
    text.replace('`', "")
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(name: &str, kind: &str) -> RawEntity {
        RawEntity {
            name: name.into(),
            kind: kind.into(),
        }
    }

    fn rel(s: &str, r: &str, t: &str) -> RawRelation {
        RawRelation {
            source: s.into(),
            relation: r.into(),
            target: t.into(),
        }
    }

    const TEXT: &str = "A `Box<T>` owns data on the heap. The Drop trait runs cleanup when a value goes out of scope.";

    #[test]
    fn accepts_grounded_items_and_normalizes() {
        let raw = RawChunk {
            chunk: 1,
            entities: vec![
                ent("Box<T>", "type"),
                ent("Drop trait", "Trait"),
                ent("heap", "concept"),
            ],
            relations: vec![
                rel("Box<T>", "uses", "heap"),
                rel("`Drop trait`", "PART_OF", "Box<T>"),
            ],
        };
        let (g, rej) = validate(raw, TEXT);
        assert_eq!(rej.total(), 0, "{rej:?}");
        assert_eq!(g.entities.len(), 3);
        assert_eq!(
            g.entities.iter().find(|e| e.key == "box<t>").unwrap().kind,
            EntityKind::Type
        );
        // `PART_OF` is not in the closed list (`part_of` is), parse is case-insensitive.
        assert_eq!(g.relations.len(), 2);
    }

    #[test]
    fn rejects_each_kind_of_bad_item_without_losing_good_ones() {
        let raw = RawChunk {
            chunk: 1,
            entities: vec![
                ent("heap", "concept"),
                ent("Quantum Flux", "concept"),  // not in text
                ent("x", "concept"),             // too short
                ent("1234", "concept"),          // no letters
                ent("Drop trait", "spaceship"),  // unknown kind
                ent("HEAP", "concept"),          // duplicate after normalizing
                ent(&"a".repeat(81), "concept"), // too long
            ],
            relations: vec![
                rel("heap", "owns_deeply", "Drop trait"), // unknown relation
                rel("heap", "uses", "Quantum Flux"),      // dangling
                rel("heap", "uses", "heap"),              // self
            ],
        };
        let (g, rej) = validate(raw, TEXT);
        assert_eq!(g.entities.len(), 1);
        assert!(g.relations.is_empty());
        assert_eq!(rej.not_in_text, 1);
        assert_eq!(rej.bad_name, 3);
        assert_eq!(rej.unknown_kind, 1);
        assert_eq!(rej.duplicate, 1);
        assert_eq!(rej.unknown_relation, 1);
        assert_eq!(rej.dangling_relation, 1);
        assert_eq!(rej.self_relation, 1);
    }

    #[test]
    fn self_relation_and_duplicates() {
        let raw = RawChunk {
            chunk: 1,
            entities: vec![ent("heap", "concept"), ent("Box<T>", "type")],
            relations: vec![
                rel("heap", "uses", "heap"),
                rel("Box<T>", "uses", "heap"),
                rel("box<t>", "USES", "Heap"),
            ],
        };
        let (g, rej) = validate(raw, TEXT);
        assert_eq!(g.relations.len(), 1);
        assert_eq!((rej.self_relation, rej.duplicate), (1, 1));
    }

    #[test]
    fn enforces_per_chunk_limits() {
        let text: String = (0..30).map(|i| format!("term{i}x ")).collect();
        let raw = RawChunk {
            chunk: 1,
            entities: (0..30)
                .map(|i| ent(&format!("term{i}x"), "concept"))
                .collect(),
            relations: vec![],
        };
        let (g, rej) = validate(raw, &text);
        assert_eq!(g.entities.len(), MAX_ENTITIES_PER_CHUNK);
        assert_eq!(rej.over_limit, 30 - MAX_ENTITIES_PER_CHUNK);
    }

    #[test]
    fn enum_lists_round_trip() {
        for k in EntityKind::ALL {
            assert_eq!(EntityKind::parse(k.as_str()), Some(*k));
        }
        for k in RelationKind::ALL {
            assert_eq!(RelationKind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(RelationKind::parse("nope"), None);
    }

    #[test]
    fn normalize_examples() {
        assert_eq!(normalize("  The `Drop`  Trait. "), "the drop trait");
        assert_eq!(normalize("Box<T>"), "box<t>");
    }
}
