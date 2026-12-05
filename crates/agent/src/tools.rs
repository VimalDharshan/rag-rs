use rag_llm::ToolSpec;
use schemars::JsonSchema;
use serde::Deserialize;

/// Longest search query a tool call may carry.
const MAX_QUERY_CHARS: usize = 300;

/// Arguments of the `search_documents` tool.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchDocuments {
    /// A short search query in natural language, for example a topic or a question.
    pub query: String,
}

/// Every tool the model may call. Adding a tool means adding a variant, which makes
/// [`ToolInvocation::parse`] and [`tool_specs`] fail to compile until both are updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolInvocation {
    SearchDocuments(SearchDocuments),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ToolError {
    #[error("unknown tool `{0}`")]
    Unknown(String),
    #[error("invalid arguments for `{tool}`: {reason}")]
    InvalidArguments { tool: String, reason: String },
}

impl ToolInvocation {
    pub const SEARCH_DOCUMENTS: &'static str = "search_documents";

    /// Validates a model-produced call. Unknown tools, malformed arguments, unexpected
    /// fields and out-of-range values are all rejected here, before anything runs.
    pub fn parse(name: &str, arguments: &serde_json::Value) -> Result<Self, ToolError> {
        match name {
            Self::SEARCH_DOCUMENTS => {
                let args: SearchDocuments = serde_json::from_value(arguments.clone())
                    .map_err(|e| invalid(name, e.to_string()))?;
                let query = args.query.trim();
                if query.is_empty() {
                    return Err(invalid(name, "`query` must not be empty".into()));
                }
                if query.chars().count() > MAX_QUERY_CHARS {
                    return Err(invalid(
                        name,
                        format!("`query` must be at most {MAX_QUERY_CHARS} characters"),
                    ));
                }
                Ok(Self::SearchDocuments(SearchDocuments {
                    query: query.to_owned(),
                }))
            }
            other => Err(ToolError::Unknown(other.to_owned())),
        }
    }
}

fn invalid(tool: &str, reason: String) -> ToolError {
    ToolError::InvalidArguments {
        tool: tool.to_owned(),
        reason,
    }
}

/// The tool list sent to the model, with parameter schemas derived from the Rust types.
pub fn tool_specs() -> Vec<ToolSpec> {
    vec![ToolSpec {
        name: ToolInvocation::SEARCH_DOCUMENTS.into(),
        description: "Search the document collection for passages relevant to a query. \
                      Use it only when the sources already provided do not answer the question."
            .into(),
        parameters: schema_for::<SearchDocuments>(),
    }]
}

fn schema_for<T: JsonSchema>() -> serde_json::Value {
    let mut value = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_default();
    // Some OpenAI-compatible servers reject the draft marker and the title.
    if let Some(obj) = value.as_object_mut() {
        obj.remove("$schema");
        obj.remove("title");
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_call_and_trims() {
        let call = ToolInvocation::parse("search_documents", &json!({"query": "  refunds "}));
        assert_eq!(
            call,
            Ok(ToolInvocation::SearchDocuments(SearchDocuments {
                query: "refunds".into()
            }))
        );
    }

    #[test]
    fn rejects_bad_calls() {
        assert_eq!(
            ToolInvocation::parse("rm_rf", &json!({})),
            Err(ToolError::Unknown("rm_rf".into()))
        );
        for args in [
            json!({}),
            json!({"query": 5}),
            json!({"query": "   "}),
            json!({"query": "x", "extra": true}),
            json!({"query": "x".repeat(MAX_QUERY_CHARS + 1)}),
            json!("{\"query\": \"raw text\"}"),
        ] {
            assert!(
                matches!(
                    ToolInvocation::parse("search_documents", &args),
                    Err(ToolError::InvalidArguments { .. })
                ),
                "{args}"
            );
        }
    }

    #[test]
    fn spec_schema_comes_from_the_type() {
        let spec = &tool_specs()[0];
        assert_eq!(spec.name, "search_documents");
        assert_eq!(spec.parameters["type"], "object");
        assert_eq!(spec.parameters["properties"]["query"]["type"], "string");
        assert_eq!(spec.parameters["required"][0], "query");
        assert!(spec.parameters.get("$schema").is_none());
    }
}
