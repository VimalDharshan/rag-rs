use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use rag_core::{Settings, telemetry};
use rag_embed::{Embedder, FastEmbedder, HashEmbedder};
use rag_ingest::{Chunker, IngestOptions, Ingestor, Manifest};
use rag_retrieval::{KeywordWriter, QdrantStore, TantivyWriter, VectorWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "rag-rs", version, about = "Permissions-aware RAG in Rust")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Index a folder (or one file) of Markdown and text documents.
    Ingest {
        /// Folder or file to index.
        path: PathBuf,
        /// ACL group for documents without an `acl:` front matter entry. Repeatable.
        #[arg(long = "acl-group", default_value = "public")]
        acl_groups: Vec<String>,
        /// Re-index every document even if unchanged.
        #[arg(long)]
        force: bool,
        /// Remove indexed documents whose files are gone from PATH.
        #[arg(long)]
        prune: bool,
        /// Delete both indexes and the manifest before indexing.
        #[arg(long)]
        reset: bool,
    },
    /// Show what the manifest and both indexes contain.
    Status,
}

#[tokio::main]
async fn main() -> Result<()> {
    let settings = Settings::load().context("loading configuration")?;
    telemetry::init_tracing(&settings).context("initialising tracing")?;
    match Cli::parse().command {
        Command::Ingest {
            path,
            acl_groups,
            force,
            prune,
            reset,
        } => ingest(&settings, &path, acl_groups, force, prune, reset).await,
        Command::Status => status(&settings).await,
    }
}

/// `hash` selects the offline test embedder; anything else is a fastembed model name.
async fn build_embedder(settings: &Settings) -> Result<Arc<dyn Embedder>> {
    if settings.embed_model.eq_ignore_ascii_case("hash") {
        tracing::warn!("using the hash test embedder; retrieval quality will be poor");
        return Ok(Arc::new(HashEmbedder::new(384)));
    }
    let name = settings.embed_model.clone();
    let cache = settings.data_dir.join("models");
    let embedder = tokio::task::spawn_blocking(move || FastEmbedder::new(&name, cache))
        .await?
        .with_context(|| format!("loading embedding model `{}`", settings.embed_model))?;
    Ok(Arc::new(embedder))
}

async fn ingest(
    settings: &Settings,
    path: &Path,
    acl_groups: Vec<String>,
    force: bool,
    prune: bool,
    reset: bool,
) -> Result<()> {
    let embedder = build_embedder(settings).await?;
    let vector = QdrantStore::connect(&settings.qdrant_url, &settings.qdrant_collection)?;
    let mut keyword = TantivyWriter::open(&settings.data_dir.join("tantivy"))?;
    let manifest_path = Manifest::path_in(&settings.data_dir);

    if reset {
        tracing::info!("resetting indexes and manifest");
        // Dropping a collection that does not exist is not an error worth stopping for.
        if let Err(e) = vector.reset().await {
            tracing::debug!(error = %e, "no collection to drop");
        }
        keyword.clear()?;
        keyword.commit()?;
        match std::fs::remove_file(&manifest_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("removing manifest"),
        }
    }

    let chunker = Chunker::from_settings(
        settings.chunk_unit,
        settings.chunk_size,
        settings.chunk_overlap,
        embedder.tokenizer(),
        embedder.max_input_tokens(),
    )
    .context("configuring the chunker")?;
    let mut ingestor = Ingestor {
        vector,
        keyword,
        embedder,
        chunker,
        manifest_path,
    };
    let opts = IngestOptions {
        default_acl_groups: acl_groups,
        force,
        prune,
    };
    let report = ingestor
        .run(path, &opts)
        .await
        .with_context(|| format!("ingesting {}", path.display()))?;

    println!(
        "added {}, updated {}, unchanged {}, removed {}, unsupported {}, chunks written {}",
        report.added,
        report.updated,
        report.unchanged,
        report.removed,
        report.unsupported,
        report.chunks_written
    );
    if report.is_noop() {
        println!("nothing to do");
    }
    if !report.failed.is_empty() {
        for f in &report.failed {
            eprintln!("failed: {f}");
        }
        bail!("{} file(s) could not be ingested", report.failed.len());
    }
    Ok(())
}

async fn status(settings: &Settings) -> Result<()> {
    let manifest = Manifest::load(&Manifest::path_in(&settings.data_dir))?;
    let keyword = TantivyWriter::open(&settings.data_dir.join("tantivy"))?;
    println!("documents in manifest: {}", manifest.docs.len());
    println!("chunks in manifest:    {}", manifest.total_chunks());
    println!("chunks in tantivy:     {}", keyword.committed_chunks()?);
    let vector = QdrantStore::connect(&settings.qdrant_url, &settings.qdrant_collection)?;
    match vector.point_count().await {
        Ok(n) => println!("points in qdrant:      {n}"),
        Err(e) => println!("points in qdrant:      unavailable ({e})"),
    }
    Ok(())
}
