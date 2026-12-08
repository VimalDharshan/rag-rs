//! `rag-rs graph ...`: build and inspect the optional knowledge graph (feature `graph`).

use super::{build_chunker, build_embedder, build_provider};
use anyhow::{Context, Result};
use rag_core::Settings;
use rag_graph::{ChunkGraph, Extractor, Neo4jStore};
use rag_ingest::{SourceKind, load_chunks, scan};
use std::collections::BTreeSet;
use std::path::Path;

/// Bump when the extraction prompt or validation changes, so old graphs are rebuilt.
const EXTRACTION_VERSION: &str = "v1";

pub async fn connect(settings: &Settings) -> Result<Neo4jStore> {
    Neo4jStore::connect(
        &settings.neo4j_uri,
        &settings.neo4j_user,
        settings.neo4j_password.expose(),
    )
    .await
    .with_context(|| format!("connecting to Neo4j at {}", settings.neo4j_uri))
}

pub async fn build(
    settings: &Settings,
    root: &Path,
    pdf_acl: Vec<String>,
    limit: Option<usize>,
    force: bool,
    prune: bool,
) -> Result<()> {
    let default_acl = if pdf_acl.is_empty() {
        vec!["public".to_owned()]
    } else {
        pdf_acl.clone()
    };
    let store = connect(settings).await?;
    let embedder = build_embedder(settings).await?;
    let chunker = build_chunker(settings, &embedder)?;
    let mut extractor = Extractor::new(build_provider(settings)?);
    extractor.batch_size = settings.graph_batch_size;
    extractor.concurrency = settings.graph_concurrency;

    let (mut built, mut skipped, mut failed_docs) = (0usize, 0usize, 0usize);
    let mut totals = rag_graph::ExtractStats::default();
    let mut seen = BTreeSet::new();

    for (path, source) in scan(root)? {
        if rag_ingest::acl::is_rule_file(&path) {
            continue;
        }
        let Some(kind) = SourceKind::from_path(&path) else {
            continue;
        };
        seen.insert(source.clone());
        let loaded =
            load_chunks(root, &path, &source, kind, &default_acl, &pdf_acl, &chunker).await;
        let (chunks, content_hash, acl) = match loaded {
            Err(rag_ingest::IngestError::Pdf { reason, .. }) => {
                eprintln!("skipping {source}: {reason}");
                continue;
            }
            other => other?,
        };
        let mut h = blake3::Hasher::new();
        for part in [
            content_hash.as_str(),
            chunker.description(),
            &acl.join(","),
            EXTRACTION_VERSION,
        ] {
            h.update(part.as_bytes());
            h.update(b"\0");
        }
        let hash = h.finalize().to_hex().to_string();

        if !force && store.doc_hash(&source).await?.as_deref() == Some(hash.as_str()) {
            skipped += 1;
            continue;
        }
        if limit.is_some_and(|l| built >= l) {
            continue;
        }

        let texts: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        let (graphs, stats) = extractor.extract(&texts).await;
        eprintln!(
            "{source}: {} chunks, {} entities, {} relations, {} rejected{}",
            stats.chunks,
            stats.entities,
            stats.relations,
            stats.rejected.total(),
            if stats.failed_batches > 0 {
                format!(", {} FAILED batches", stats.failed_batches)
            } else {
                String::new()
            }
        );
        // A document with failed batches is stored under a hash that never matches, so the
        // next run extracts it again.
        let stored_hash = if stats.failed_batches > 0 {
            failed_docs += 1;
            format!("incomplete-{hash}")
        } else {
            hash
        };
        let pairs: Vec<(rag_core::Chunk, ChunkGraph)> = chunks.into_iter().zip(graphs).collect();
        store
            .replace_document(&source, &stored_hash, &pairs)
            .await?;
        built += 1;
        merge(&mut totals, &stats);
    }

    let mut removed = 0;
    if prune {
        for source in store.sources().await? {
            if !seen.contains(&source) {
                store.remove_document(&source).await?;
                removed += 1;
            }
        }
    }

    let (chunks, entities, relations) = store.counts().await?;
    println!(
        "documents built {built}, unchanged {skipped}, incomplete {failed_docs}, removed {removed}"
    );
    println!(
        "this run: {} entities and {} relations accepted, {} items rejected, {} failed batches, \
         {} prompt tokens, {} completion tokens",
        totals.entities,
        totals.relations,
        totals.rejected.total(),
        totals.failed_batches,
        totals.usage.prompt_tokens,
        totals.usage.completion_tokens
    );
    println!("rejections: {:?}", totals.rejected);
    println!("graph now holds {chunks} chunks, {entities} entities, {relations} relations");
    Ok(())
}

fn merge(into: &mut rag_graph::ExtractStats, s: &rag_graph::ExtractStats) {
    into.batches += s.batches;
    into.failed_batches += s.failed_batches;
    into.chunks += s.chunks;
    into.entities += s.entities;
    into.relations += s.relations;
    into.rejected.add(&s.rejected);
    into.usage.prompt_tokens += s.usage.prompt_tokens;
    into.usage.completion_tokens += s.usage.completion_tokens;
}

pub async fn status(settings: &Settings) -> Result<()> {
    let store = connect(settings).await?;
    let (chunks, entities, relations) = store.counts().await?;
    println!("documents:  {}", store.sources().await?.len());
    println!("chunks:     {chunks}");
    println!("entities:   {entities}");
    println!("relations:  {relations}");
    Ok(())
}

pub async fn reset(settings: &Settings) -> Result<()> {
    connect(settings).await?.reset().await?;
    println!("graph cleared");
    Ok(())
}
