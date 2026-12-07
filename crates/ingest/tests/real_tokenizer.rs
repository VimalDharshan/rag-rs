//! Checks token-based chunking against the real fastembed tokenizer. Needs the model files:
//!   cargo test -p rag-ingest -- --ignored
//! The model is downloaded into `RAGRS_DATA_DIR/models` (default `./data/models`) if missing.

use rag_core::{ChunkStrategy, ChunkUnit, DocumentId};
use rag_embed::{Embedder, FastEmbedder};
use rag_ingest::Chunker;
use rag_ingest::loader::{SourceKind, load};
use std::path::Path;

#[test]
#[ignore = "needs the BGE small model (about 130 MB download on first run)"]
fn chunks_fit_the_models_token_budget() {
    let cache = std::env::var("RAGRS_DATA_DIR").unwrap_or_else(|_| "../../data".into());
    let embedder = FastEmbedder::new("BGESmallENV15", Path::new(&cache).join("models")).unwrap();
    let tokenizer = embedder.tokenizer().unwrap();
    assert_eq!(embedder.max_input_tokens(), Some(512));

    let sentence = "The quick brown fox jumps over the lazy dog while retrieval-augmented generation \
                    answers questions from indexed documents. ";
    let text = sentence.repeat(120);
    let doc = load(Path::new("t.txt"), SourceKind::PlainText, text.as_bytes()).unwrap();

    let chunker = Chunker::from_settings(
        ChunkStrategy::Structure,
        ChunkUnit::Tokens,
        128,
        16,
        Some(tokenizer.clone()),
        embedder.max_input_tokens(),
    )
    .unwrap();
    let chunks = chunker.chunk(DocumentId::from_source("t.txt"), &doc, "t.txt", &[], "h");
    assert!(
        chunks.len() > 5,
        "expected several chunks, got {}",
        chunks.len()
    );
    for c in &chunks {
        let n = tokenizer
            .encode(c.text.as_str(), false)
            .unwrap()
            .get_ids()
            .len();
        assert!(n <= 128, "chunk of {n} tokens exceeds the budget");
    }
    let sizes: Vec<usize> = chunks
        .iter()
        .map(|c| {
            tokenizer
                .encode(c.text.as_str(), false)
                .unwrap()
                .get_ids()
                .len()
        })
        .collect();
    eprintln!("chunks: {}, token sizes: {:?}", chunks.len(), sizes);

    // 130 tokens must be rejected only when it cannot fit; 510 is the largest allowed.
    // Fixed windows over the same text: every window but the last holds exactly 128 tokens.
    let windows = Chunker::window(128, 16, Some(tokenizer.clone())).unwrap();
    let pieces = windows.chunk(DocumentId::from_source("t.txt"), &doc, "t.txt", &[], "h");
    for c in &pieces[..pieces.len() - 1] {
        let n = tokenizer.encode(c.text.as_str(), false).unwrap().len();
        assert_eq!(n, 128, "window of {n} tokens");
    }

    let strategy = ChunkStrategy::Structure;
    assert!(
        Chunker::from_settings(
            strategy,
            ChunkUnit::Tokens,
            511,
            0,
            Some(tokenizer),
            Some(512)
        )
        .is_err()
    );
}
