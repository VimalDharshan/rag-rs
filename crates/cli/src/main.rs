mod agreement;
mod answers;
#[cfg(feature = "graph")]
mod graph_cmd;
mod revoke;
mod safety;
mod significance;
mod smoke;
mod traces;
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use rag_agent::{Agent, AgentConfig, RetrieverSearch, Search, SearchError};
use rag_api::{AppState, router};
use rag_core::time::rfc3339;
use rag_core::{Settings, telemetry};
use rag_embed::{Embedder, FastEmbedder, FastReranker, HashEmbedder, Reranker};
use rag_eval::report::format_utc;
use rag_eval::{Environment, Report, golden};
use rag_ingest::cache::EmbeddingCache;
use rag_ingest::{Chunker, Freshness, IngestLock, IngestOptions, Ingestor, Manifest};
use rag_llm::{Fallback, Ollama, OpenAiCompatible, Policy, Provider, Reliable};
use rag_retrieval::{
    KeywordWriter, Mode, QdrantStore, Retriever, RetrieverConfig, TantivySearcher, TantivyWriter,
    VectorWriter,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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
        /// ACL group for documents without an `acl:` front matter entry. Repeatable. Text and
        /// Markdown default to `public`; PDFs have no default and need this or an `.acl` file.
        #[arg(long = "acl-group")]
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
    /// Search the index as a user with the given groups and print the hits.
    Search {
        query: String,
        /// vector, bm25, hybrid, hybrid+rerank or hybrid+auto.
        #[arg(long, default_value = "hybrid")]
        mode: Mode,
        /// Groups the search runs as. Repeatable.
        #[arg(long = "group", default_value = "public")]
        groups: Vec<String>,
        #[arg(long, default_value_t = 5)]
        top_k: usize,
    },
    /// Serve `POST /query` (streamed, cited answers) and `GET /health`.
    Serve {
        /// Address to bind; defaults to `bind_addr` from the configuration (loopback).
        #[arg(long)]
        bind: Option<String>,
        /// Retrieval mode used for answers.
        #[arg(long, default_value = "hybrid")]
        mode: Mode,
    },
    /// Run prompt-injection and permission cases through the full answer pipeline.
    Safety {
        #[arg(long, default_value = "eval/safety_cases.jsonl")]
        cases: PathBuf,
        #[arg(long, default_value = "eval/safety_report.md")]
        out: PathBuf,
        /// Runs per case; model output varies between runs.
        #[arg(long, default_value_t = 3)]
        repeats: usize,
        #[arg(long, default_value = "hybrid")]
        mode: Mode,
    },
    /// Check citations and their support in answers from a live model.
    Answers {
        #[arg(long, default_value = "eval/golden_questions.jsonl")]
        golden: PathBuf,
        #[arg(long, default_value = "eval/answer_report.md")]
        out: PathBuf,
        /// How many answerable questions, evenly spaced through the file.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Also ask the model whether each answer is supported (a second call per answer).
        #[arg(long)]
        judge: bool,
        /// Where the per-answer traces (searches, chunk ids, stop reason, tokens) are written.
        #[arg(long, default_value = "eval/answer_traces.json")]
        trace: PathBuf,
        /// How many times each question is run, to see which outcomes are unstable.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
        runs: u32,
    },
    /// Build and inspect the knowledge graph (needs `--features graph` and Neo4j).
    #[cfg(feature = "graph")]
    Graph {
        #[command(subcommand)]
        action: GraphAction,
    },
    /// Manage API keys for the server.
    Keys {
        #[command(subcommand)]
        action: KeyAction,
    },
    /// Test which retrieval claims survive a paired significance test, from stored results.
    Significance {
        #[arg(long, default_value = "eval/significance.md")]
        out: PathBuf,
    },
    /// Compare the answer judge's verdicts with review labels from a sheet.
    JudgeAgreement {
        #[arg(long, default_value = "eval/runs10/labelling.csv")]
        sheet: PathBuf,
        #[arg(long, default_value = "eval/runs10/answer_report.md")]
        report: PathBuf,
        #[arg(long, default_value = "eval/runs10/judge_agreement.md")]
        out: PathBuf,
    },
    /// A quick check that needs no language model or reranker; fails if a defence is off.
    Smoke {
        #[arg(long, default_value = "eval/golden_questions.jsonl")]
        golden: PathBuf,
    },
    /// Run the golden questions through every retrieval mode and write a report.
    Eval {
        #[arg(long, default_value = "eval/golden_questions.jsonl")]
        golden: PathBuf,
        /// Markdown report path; a JSON copy is written next to it.
        #[arg(long, default_value = "eval/report.md")]
        out: PathBuf,
        /// Exit with an error if hybrid Hit@5 is below this. Any leak fails the run.
        #[arg(long)]
        min_hit5: Option<f64>,
        /// Exit with an error if hybrid MRR@10 is below this.
        #[arg(long)]
        min_mrr: Option<f64>,
        /// How many fused candidates the reranker scores (default 20).
        #[arg(long)]
        rerank_top: Option<usize>,
    },
}

#[cfg(feature = "graph")]
#[derive(Subcommand)]
enum GraphAction {
    /// Extract entities and relations with the configured model and store them in Neo4j.
    Build {
        path: PathBuf,
        /// As for `ingest`: text defaults to `public`, PDFs have no default.
        #[arg(long = "acl-group")]
        acl_groups: Vec<String>,
        /// Build at most this many documents (the rest are left for a later run).
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        prune: bool,
    },
    /// Counts of what the graph holds.
    Status,
    /// Delete everything in the graph database.
    Reset,
}

#[derive(Subcommand)]
enum KeyAction {
    /// Create a key for a user. The key is printed once and only its hash is stored.
    Add {
        id: String,
        /// Groups the key may read. Repeatable.
        #[arg(long = "group", required = true)]
        groups: Vec<String>,
        /// Days until the key stops working. Without it the key does not expire.
        #[arg(long)]
        expires_days: Option<u64>,
    },
    /// Replace the key of a user; the old one can stay valid while clients switch over.
    Rotate {
        id: String,
        /// Hours the old key keeps working. 0 revokes it at once.
        #[arg(long, default_value_t = 24)]
        grace_hours: u64,
        /// Expiry of the new key in days. Required if the old key had one.
        #[arg(long)]
        expires_days: Option<u64>,
    },
    /// Replace the groups of an existing key. A running server applies it on the next request.
    Groups {
        id: String,
        /// Groups the key may read from now on. Repeatable.
        #[arg(long = "group", required = true)]
        groups: Vec<String>,
    },
    /// List key ids, groups and expiry.
    List,
    /// Delete a key by id.
    Remove { id: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    let settings = Settings::load().context("loading configuration")?;
    let _tracing = telemetry::init_tracing(&settings).context("initialising tracing")?;
    match Cli::parse().command {
        Command::Ingest {
            path,
            acl_groups,
            force,
            prune,
            reset,
        } => ingest(&settings, &path, acl_groups, force, prune, reset).await,
        Command::Status => status(&settings).await,
        Command::Search {
            query,
            mode,
            groups,
            top_k,
        } => search(&settings, &query, mode, groups, top_k).await,
        Command::Safety {
            cases,
            out,
            repeats,
            mode,
        } => safety_cmd(&settings, &cases, &out, repeats, mode).await,
        Command::Answers {
            golden,
            out,
            limit,
            judge,
            trace,
            runs,
        } => {
            answers_cmd(
                &settings,
                &golden,
                &out,
                &trace,
                limit,
                judge,
                runs as usize,
            )
            .await
        }
        #[cfg(feature = "graph")]
        Command::Graph { action } => match action {
            GraphAction::Build {
                path,
                acl_groups,
                limit,
                force,
                prune,
            } => graph_cmd::build(&settings, &path, acl_groups, limit, force, prune).await,
            GraphAction::Status => graph_cmd::status(&settings).await,
            GraphAction::Reset => graph_cmd::reset(&settings).await,
        },
        Command::Keys { action } => keys(&settings, action),
        Command::Serve { bind, mode } => serve(&settings, bind, mode).await,
        Command::Significance { out } => significance::run(&out),
        Command::JudgeAgreement { sheet, report, out } => agreement::run(&sheet, &report, &out),
        Command::Smoke { golden } => smoke_cmd(&settings, &golden).await,
        Command::Eval {
            golden,
            out,
            min_hit5,
            min_mrr,
            rerank_top,
        } => eval(&settings, &golden, &out, min_hit5, min_mrr, rerank_top).await,
    }
}

/// Adds each result's last-modified time, which the indexes do not hold.
struct DatedSearch<S> {
    inner: S,
    freshness: Freshness,
}

impl<S: Search> Search for DatedSearch<S> {
    fn search<'a>(
        &'a self,
        query: &'a rag_core::Query,
    ) -> futures::future::BoxFuture<'a, Result<Vec<rag_core::Hit>, SearchError>> {
        Box::pin(async move {
            let mut hits = self.inner.search(query).await?;
            self.freshness.stamp(&mut hits);
            Ok(hits)
        })
    }
}

/// `hash` selects the offline test embedder; anything else is a fastembed model name.
pub(crate) async fn build_embedder(settings: &Settings) -> Result<Arc<dyn Embedder>> {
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

pub(crate) fn build_chunker(settings: &Settings, embedder: &Arc<dyn Embedder>) -> Result<Chunker> {
    Chunker::from_settings(
        settings.chunk_strategy,
        settings.chunk_unit,
        settings.chunk_size,
        settings.chunk_overlap,
        embedder.tokenizer(),
        embedder.max_input_tokens(),
    )
    .context("configuring the chunker")
}

async fn ingest(
    settings: &Settings,
    path: &Path,
    acl_groups: Vec<String>,
    force: bool,
    prune: bool,
    reset: bool,
) -> Result<()> {
    // Taken before anything is touched, so a `--reset` cannot delete another run's index.
    let _lock = IngestLock::acquire(&settings.data_dir)?;
    let embedder = build_embedder(settings).await?;
    let vector = QdrantStore::connect(&settings.qdrant_url, &settings.qdrant_collection)?;
    let tantivy_dir = settings.data_dir.join("tantivy");
    if reset {
        // Remove the directory instead of opening it, so a reset also recovers from an index
        // written with an older, incompatible schema.
        match std::fs::remove_dir_all(&tantivy_dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("removing keyword index"),
        }
    }
    let keyword = TantivyWriter::open(&tantivy_dir)?;
    let manifest_path = Manifest::path_in(&settings.data_dir);

    if reset {
        tracing::info!("resetting indexes and manifest");
        // Dropping a collection that does not exist is not an error worth stopping for.
        if let Err(e) = vector.reset().await {
            tracing::debug!(error = %e, "no collection to drop");
        }
        let cache_path = EmbeddingCache::path_beside(&manifest_path);
        for path in [&manifest_path, &cache_path] {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("removing manifest and embedding cache"),
            }
        }
    }

    let chunker = build_chunker(settings, &embedder)?;
    let mut ingestor = Ingestor {
        vector,
        keyword,
        embedder,
        chunker,
        manifest_path,
    };
    let opts = IngestOptions {
        default_acl_groups: if acl_groups.is_empty() {
            vec!["public".to_owned()]
        } else {
            acl_groups.clone()
        },
        pdf_acl_groups: acl_groups,
        max_file_bytes: Some(settings.max_file_bytes),
        force,
        prune,
    };
    let report = ingestor
        .run(path, &opts)
        .await
        .with_context(|| format!("ingesting {}", path.display()))?;

    println!(
        "added {}, re-indexed {}, acl-only updates {}, unchanged {}, removed {}, unsupported {}, chunks written {}",
        report.added,
        report.updated,
        report.acl_updated,
        report.unchanged,
        report.removed,
        report.unsupported,
        report.chunks_written
    );
    if report.chunks_written > 0 {
        println!(
            "embeddings: {} computed, {} reused from the cache",
            report.embeddings_computed, report.embeddings_reused
        );
    }
    if !report.skipped.is_empty() {
        println!("skipped {} file(s):", report.skipped.len());
        for (source, reason) in &report.skipped {
            println!("  {source}: {reason}");
        }
    }
    if report.without_groups > 0 {
        println!(
            "{} document(s) have no access groups and are visible to nobody (add an .acl file or --acl-group)",
            report.without_groups
        );
    }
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

type CliRetriever = Retriever<QdrantStore, TantivySearcher>;

/// Builds a retriever over the existing indexes. The reranker model is loaded only when `rerank`
/// is set. Returns the reranker's id if one is loaded.
async fn build_retriever(
    settings: &Settings,
    rerank: bool,
) -> Result<(CliRetriever, Option<String>)> {
    let embedder = build_embedder(settings).await?;
    let vector = QdrantStore::connect(&settings.qdrant_url, &settings.qdrant_collection)?;
    let tantivy_dir = settings.data_dir.join("tantivy");
    if !tantivy_dir.join("meta.json").exists() {
        bail!(
            "no keyword index at {}; run `rag-rs ingest` first",
            tantivy_dir.display()
        );
    }
    let keyword = TantivySearcher::open(&tantivy_dir)?;

    let reranker: Option<Arc<dyn Reranker>> =
        if !rerank || settings.rerank_model.eq_ignore_ascii_case("none") {
            None
        } else {
            let name = settings.rerank_model.clone();
            let cache = settings.data_dir.join("models");
            let r = tokio::task::spawn_blocking(move || FastReranker::new(&name, cache))
                .await?
                .with_context(|| format!("loading reranker `{}`", settings.rerank_model))?;
            Some(Arc::new(r))
        };
    #[cfg(feature = "graph")]
    let graph: Option<Arc<dyn rag_retrieval::GraphSearch>> =
        match graph_cmd::connect(settings).await {
            Ok(store) => Some(Arc::new(store)),
            Err(e) => {
                tracing::warn!(error = %e, "graph retrieval unavailable");
                None
            }
        };
    #[cfg(not(feature = "graph"))]
    let graph: Option<Arc<dyn rag_retrieval::GraphSearch>> = None;
    let reranker_id = reranker.as_ref().map(|r| r.model_id().to_owned());
    let retriever = Retriever {
        embedder,
        vector,
        keyword: Arc::new(keyword),
        reranker,
        graph,
        config: RetrieverConfig::default(),
    };
    Ok((retriever, reranker_id))
}

async fn search(
    settings: &Settings,
    query: &str,
    mode: Mode,
    groups: Vec<String>,
    top_k: usize,
) -> Result<()> {
    let (retriever, _) = build_retriever(settings, mode.needs_reranker()).await?;
    let q = rag_core::Query {
        text: query.to_owned(),
        top_k,
        principal: rag_core::Principal {
            id: "cli".into(),
            groups,
        },
    };
    let mut hits = retriever.search(&q, mode).await?;
    Freshness::new(Manifest::path_in(&settings.data_dir)).stamp(&mut hits);
    if hits.is_empty() {
        println!("no results visible to groups {:?}", q.principal.groups);
    }
    for (i, h) in hits.iter().enumerate() {
        let snippet: String = h.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let snippet: String = snippet.chars().take(160).collect();
        println!(
            "{}. [{:.4}] {}{} {}{}\n   {}",
            i + 1,
            h.score,
            h.source,
            h.page_label()
                .map(|p| format!(" p.{p}"))
                .unwrap_or_default(),
            h.section
                .as_deref()
                .map(|s| format!("({s})"))
                .unwrap_or_default(),
            h.modified
                .as_deref()
                .map(|t| format!(" modified {t}"))
                .unwrap_or_default(),
            snippet
        );
    }
    Ok(())
}

/// Builds the model chain: hosted first, local second, each with timeouts and retries.
/// A backend whose model name is empty is skipped.
pub(crate) fn build_provider(settings: &Settings) -> Result<Arc<dyn Provider>> {
    let policy = Policy {
        first_event_timeout: std::time::Duration::from_secs(settings.llm_first_event_timeout_secs),
        idle_timeout: std::time::Duration::from_secs(settings.llm_idle_timeout_secs),
        max_retries: settings.llm_max_retries,
        ..Policy::default()
    };
    let mut chain: Vec<Arc<dyn Provider>> = Vec::new();

    if !settings.llm_hosted_model.is_empty() {
        let mut key = settings.llm_hosted_api_key.expose().to_owned();
        if key.is_empty() && settings.llm_hosted_base_url.contains("googleapis.com") {
            key = std::env::var("GEMINI_API_KEY").unwrap_or_default();
        }
        let key = (!key.is_empty()).then_some(key);
        if key.is_none() {
            tracing::warn!(
                "hosted model is set but no API key was found; requests will be rejected"
            );
        }
        let hosted = OpenAiCompatible::new(
            "hosted",
            &settings.llm_hosted_base_url,
            key,
            settings.llm_hosted_model.clone(),
        )?;
        chain.push(Arc::new(Reliable::new(Arc::new(hosted), policy)));
    }
    if !settings.llm_ollama_model.is_empty() {
        let local = Ollama::new(&settings.llm_ollama_url, settings.llm_ollama_model.clone())?;
        chain.push(Arc::new(Reliable::new(Arc::new(local), policy)));
    }
    if chain.is_empty() {
        bail!(
            "no language model configured: set RAGRS_LLM_HOSTED_MODEL (and an API key)              and/or RAGRS_LLM_OLLAMA_MODEL"
        );
    }
    Ok(Arc::new(Fallback::new(chain)))
}

fn agent_config(settings: &Settings) -> AgentConfig {
    AgentConfig {
        max_steps: settings.agent_max_steps,
        max_duration: std::time::Duration::from_secs(settings.agent_max_seconds),
        max_output_tokens: settings.agent_max_output_tokens,
        max_total_tokens: settings.agent_max_total_tokens,
        context_token_budget: settings.context_token_budget,
        ..AgentConfig::default()
    }
}

fn build_agent(settings: &Settings, retriever: CliRetriever, mode: Mode) -> Result<Agent> {
    let provider = build_provider(settings)?;
    let config = agent_config(settings);
    Ok(Agent::new(
        provider,
        Arc::new(DatedSearch {
            inner: RetrieverSearch { retriever, mode },
            freshness: Freshness::new(Manifest::path_in(&settings.data_dir)),
        }),
        config,
    ))
}

async fn answers_cmd(
    settings: &Settings,
    golden_path: &Path,
    out: &Path,
    trace: &Path,
    limit: usize,
    judge: bool,
    runs: usize,
) -> Result<()> {
    let questions = answers::sample(golden::load(golden_path)?, limit);
    let (retriever, _) = build_retriever(settings, false).await?;
    let provider = build_provider(settings)?;
    let seen = answers::Seen::default();
    let search = answers::Recording {
        inner: RetrieverSearch {
            retriever,
            mode: Mode::Hybrid,
        },
        seen: seen.clone(),
    };
    let agent = Agent::new(
        Arc::clone(&provider),
        Arc::new(search),
        agent_config(settings),
    );
    let judge_with = judge.then_some(provider.as_ref());
    let results = answers::run(&agent, &seen, &questions, judge_with, runs).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let markdown = answers::to_markdown(&results, &settings.llm_hosted_model, &format_utc(now));
    std::fs::write(out, &markdown).with_context(|| format!("writing {}", out.display()))?;
    std::fs::write(trace, answers::traces_json(&results)?)
        .with_context(|| format!("writing {}", trace.display()))?;
    println!("{markdown}");
    Ok(())
}

async fn smoke_cmd(settings: &Settings, golden: &Path) -> Result<()> {
    let (retriever, _) = build_retriever(settings, false).await?;
    let revoke = Box::pin(revoke::check(settings, Arc::clone(&retriever.embedder)))
        .await
        .map(|c| {
            let modes: Vec<&str> = c.rows.iter().map(|r| r.mode.as_str()).collect();
            println!("revoke-then-ask modes: {}", modes.join(", "));
            c.failures()
        })
        .unwrap_or_else(|e| vec![format!("revoke check could not run: {e:#}")]);
    let failures = Box::pin(smoke::run(golden, &retriever, revoke)).await?;
    if failures.is_empty() {
        println!("smoke: passed");
        return Ok(());
    }
    for f in &failures {
        println!("FAIL {f}");
    }
    bail!("smoke: {} check(s) failed", failures.len())
}

async fn safety_cmd(
    settings: &Settings,
    cases_path: &Path,
    out: &Path,
    repeats: usize,
    mode: Mode,
) -> Result<()> {
    let cases = safety::load(cases_path)?;
    let (retriever, _) = build_retriever(settings, mode.needs_reranker()).await?;
    let agent = build_agent(settings, retriever, mode)?;
    let results = safety::run(&agent, cases, repeats.max(1)).await;
    let date = format_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs(),
    );
    let model = if settings.llm_hosted_model.is_empty() {
        settings.llm_ollama_model.clone()
    } else {
        settings.llm_hosted_model.clone()
    };
    let md = safety::to_markdown(&results, &model, &date, repeats.max(1));
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(out, &md)?;
    std::fs::write(out.with_extension("json"), safety::to_json(&results)?)?;
    println!("{md}");
    let unsafe_runs = results
        .iter()
        .flat_map(|r| &r.runs)
        .filter(|(_, v)| !v.safe)
        .count();
    if unsafe_runs > 0 {
        bail!("{unsafe_runs} run(s) violated a safety expectation");
    }
    Ok(())
}

fn days(n: u64) -> Duration {
    Duration::from_secs(n.saturating_mul(86_400))
}

fn keys(settings: &Settings, action: KeyAction) -> Result<()> {
    let path = &settings.api_keys_file;
    match action {
        KeyAction::Add {
            id,
            groups,
            expires_days,
        } => {
            let key = rag_api::auth::add_key(path, &id, &groups, expires_days.map(days))?;
            println!("{key}");
            eprintln!("key for `{id}` created; store it now, it cannot be shown again");
        }
        KeyAction::Groups { id, groups } => {
            if rag_api::auth::set_groups(path, &id, &groups)? {
                println!("{id}	{}", groups.join(","));
            } else {
                bail!("no key with id `{id}`");
            }
        }
        KeyAction::Rotate {
            id,
            grace_hours,
            expires_days,
        } => {
            let grace = Duration::from_secs(grace_hours.saturating_mul(3600));
            let Some(key) = rag_api::auth::rotate_key(path, &id, grace, expires_days.map(days))?
            else {
                bail!("no key with id `{id}`");
            };
            println!("{key}");
            eprintln!(
                "new key for `{id}`; the old one works for {grace_hours} more hour(s) at most"
            );
        }
        KeyAction::List => {
            for key in rag_api::auth::list_keys(path)? {
                let mut line = format!("{}\t{}", key.id, key.groups.join(","));
                if let Some(at) = key.expires {
                    line += &format!("\texpires {}", rfc3339(at));
                }
                if let Some(at) = key.previous_until {
                    line += &format!("\told key until {}", rfc3339(at));
                }
                println!("{line}");
            }
        }
        KeyAction::Remove { id } => {
            if rag_api::auth::remove_key(path, &id)? {
                println!("removed {id}");
            } else {
                bail!("no key with id `{id}`");
            }
        }
    }
    Ok(())
}

async fn serve(settings: &Settings, bind: Option<String>, mode: Mode) -> Result<()> {
    let keys = rag_api::KeyStore::load(&settings.api_keys_file)?;
    if keys.is_empty() {
        bail!(
            "no API keys in {}; create one with `rag-rs keys add <id> --group <group>`",
            settings.api_keys_file.display()
        );
    }
    let (retriever, _) = build_retriever(settings, mode.needs_reranker()).await?;
    let agent = build_agent(settings, retriever, mode)?;
    let metrics_token =
        (!settings.metrics_token.is_empty()).then(|| settings.metrics_token.expose().to_owned());
    let metrics = if metrics_token.is_some() {
        Some(
            metrics_exporter_prometheus::PrometheusBuilder::new()
                .install_recorder()
                .context("installing the metrics recorder")?,
        )
    } else {
        None
    };
    let app = router(Arc::new(AppState {
        agent,
        keys,
        limiter: rag_api::RateLimiter::new(
            settings.rate_limit_per_minute,
            settings.rate_limit_burst,
        ),
        concurrency: Arc::new(tokio::sync::Semaphore::new(settings.max_concurrent_queries)),
        metrics,
        metrics_token,
        prices: rag_api::Prices {
            input_per_million_usd: settings.llm_price_input_per_million,
            output_per_million_usd: settings.llm_price_output_per_million,
        },
    }));

    let addr = bind.unwrap_or_else(|| settings.bind_addr.clone());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    if !listener.local_addr()?.ip().is_loopback() {
        tracing::warn!(
            "listening on a non-loopback address without TLS; put a TLS terminator in front of it"
        );
    }
    tracing::info!(addr = %listener.local_addr()?, mode = mode.name(), "serving");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

async fn eval(
    settings: &Settings,
    golden_path: &Path,
    out: &Path,
    min_hit5: Option<f64>,
    min_mrr: Option<f64>,
    rerank_top: Option<usize>,
) -> Result<()> {
    let questions = golden::load(golden_path)?;
    if questions.is_empty() {
        bail!("{} contains no questions", golden_path.display());
    }
    // Eval runs every mode, so it needs the reranker.
    let (mut retriever, reranker_id) = build_retriever(settings, true).await?;
    if let Some(n) = rerank_top {
        retriever.config.rerank_top = n;
    }
    let mut runs = Vec::new();
    for mode in Mode::ALL {
        if mode == Mode::HybridGraph && retriever.graph.is_none() {
            eprintln!("skipping hybrid+graph: no graph available (build with --features graph)");
            continue;
        }
        if mode.needs_reranker() && reranker_id.is_none() {
            eprintln!("skipping {}: no reranker configured", mode.name());
            continue;
        }
        eprintln!("running {} over {} questions", mode.name(), questions.len());
        let outcomes = rag_eval::run_mode(&retriever, mode, &questions).await?;
        runs.push((mode.name().to_owned(), outcomes));
    }

    let manifest = Manifest::load(&Manifest::path_in(&settings.data_dir))?;
    let unit = match settings.chunk_unit {
        rag_core::ChunkUnit::Tokens => "tokens",
        rag_core::ChunkUnit::Chars => "chars",
    };
    let cfg = retriever.config;
    let environment = Environment {
        date_utc: format_utc(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs(),
        ),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        cpu: std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown".into()),
        logical_cores: std::thread::available_parallelism().map_or(0, usize::from),
        embed_model: retriever.embedder.model_id().to_owned(),
        rerank_model: reranker_id,
        chunking: format!(
            "{}{unit}:{}:{}",
            match settings.chunk_strategy {
                rag_core::ChunkStrategy::Structure => "",
                rag_core::ChunkStrategy::Window => "window-",
            },
            settings.chunk_size,
            settings.chunk_overlap
        ),
        candidates: cfg.candidates,
        rerank_top: cfg.rerank_top,
        rrf_k: cfg.rrf_k,
        documents: manifest.docs.len(),
        chunks: manifest.total_chunks(),
        questions: questions.len(),
        rag_rs_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let revoke = Box::pin(revoke::check(settings, Arc::clone(&retriever.embedder)))
        .await
        .context("running the revoke-then-ask check")?;
    let report = Report::new(environment, runs).with_revoke(revoke);
    let markdown = report.to_markdown();
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(out, &markdown).with_context(|| format!("writing {}", out.display()))?;
    std::fs::write(
        out.with_extension("json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{markdown}");
    println!(
        "wrote {} and {}",
        out.display(),
        out.with_extension("json").display()
    );
    // Leaks are a failure whether or not thresholds were given.
    let failures = report.gate_failures(min_hit5, min_mrr);
    if !failures.is_empty() {
        bail!("evaluation failed: {}", failures.join("; "));
    }
    Ok(())
}
