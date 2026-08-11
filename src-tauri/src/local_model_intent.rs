#![allow(dead_code)]

// The closed-set classifier in this module is retained for compatibility and
// historical benchmark tests. Production recommendations now use semantic
// retrieval in `capability_discovery`.

use std::collections::{BTreeSet, HashSet};
use std::error::Error;
use std::fmt;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::database::models::CapabilityRecord;
use crate::database::Repository;
use crate::keyword_intent_engine::{
    IntentAlternative, IntentClassification, IntentClassificationStatus, IntentMatch,
    IntentMatchKind, KeywordIntentEngine, UNKNOWN_CONFIDENCE_THRESHOLD,
};
use crate::query_normalization::NormalizedQuery;

pub const LOCAL_MODEL_INTENT_METHOD: &str = "localModel";
pub const KEYWORD_FALLBACK_INTENT_METHOD: &str = "keywordFallback";
pub const LOCAL_MODEL_SELECTED_SETTING_KEY: &str = "local_model.selected_model";
pub const OLLAMA_PROVIDER_NAME: &str = "ollama";
pub const RECOMMENDED_LOCAL_INTENT_MODEL_ID: &str = "qwen3:1.7b";
pub const RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID: &str = "qwen3-embedding:0.6b";

const OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);
const CLASSIFICATION_TIMEOUT: Duration = Duration::from_secs(12);
const EMBEDDING_TIMEOUT: Duration = Duration::from_secs(60);
const PULL_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const MAX_MODEL_ALTERNATIVES: usize = 3;
const LOCAL_MODEL_MIN_MATCH_CONFIDENCE: f64 = UNKNOWN_CONFIDENCE_THRESHOLD;

pub type LocalModelProviderResult<T> = Result<T, LocalModelProviderError>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluatedLocalModel {
    pub id: String,
    pub display_name: String,
    pub provider: String,
    pub recommended: bool,
    pub size_label: String,
    pub parameter_size: String,
    pub quantization: String,
    pub license: String,
    pub source_url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelRuntimeStatus {
    pub provider: String,
    pub available: bool,
    pub ready: bool,
    pub embedding_ready: bool,
    pub models: Vec<LocalModelInfo>,
    pub selected_model: Option<String>,
    pub recommended_model: EvaluatedLocalModel,
    pub recommended_embedding_model: EvaluatedLocalModel,
    pub evaluated_models: Vec<EvaluatedLocalModel>,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelInfo {
    pub name: String,
    pub model: String,
    pub modified_at: Option<String>,
    pub size_bytes: Option<u64>,
    pub digest: Option<String>,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization_level: Option<String>,
    pub evaluated: bool,
    pub compatible: bool,
    pub recommended: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModelProviderStatus {
    pub provider: String,
    pub available: bool,
    pub models: Vec<LocalModelInfo>,
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModelClassificationRequest {
    pub model_id: String,
    pub query: NormalizedQuery,
    pub capabilities: Vec<CapabilityRecord>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModelClassification {
    pub capability_id: Option<String>,
    pub confidence: f64,
    pub alternatives: Vec<String>,
    pub raw_response: String,
    pub metrics: Option<LocalModelGenerationMetrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModelGenerationMetrics {
    pub elapsed_ms: u128,
    pub total_duration_ns: Option<u64>,
    pub load_duration_ns: Option<u64>,
    pub prompt_eval_duration_ns: Option<u64>,
    pub eval_duration_ns: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModelStructuredGeneration {
    pub response: String,
    pub metrics: Option<LocalModelGenerationMetrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalEmbeddingResponse {
    pub model_version: String,
    pub embeddings: Vec<Vec<f32>>,
    pub elapsed_ms: u128,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelPullResult {
    pub model_id: String,
    pub status: String,
}

pub trait LocalModelProvider {
    fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus>;
    fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>>;
    fn classify(
        &self,
        request: LocalModelClassificationRequest,
    ) -> LocalModelProviderResult<LocalModelClassification>;
    fn pull_model(&self, model_id: &str) -> LocalModelProviderResult<LocalModelPullResult>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalModelProviderError {
    Unavailable {
        message: String,
    },
    Timeout {
        operation: String,
    },
    HttpStatus {
        operation: String,
        status: u16,
        message: String,
    },
    Request {
        operation: String,
        message: String,
    },
    InvalidResponse {
        operation: String,
        message: String,
    },
    UnsupportedModel {
        model_id: String,
    },
    ModelMissing {
        model_id: String,
    },
}

impl fmt::Display for LocalModelProviderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable { message } => {
                write!(formatter, "local model provider unavailable: {message}")
            }
            Self::Timeout { operation } => {
                write!(
                    formatter,
                    "local model provider timed out during {operation}"
                )
            }
            Self::HttpStatus {
                operation,
                status,
                message,
            } => write!(
                formatter,
                "local model provider returned HTTP {status} during {operation}: {message}"
            ),
            Self::Request { operation, message } => {
                write!(
                    formatter,
                    "local model provider request failed during {operation}: {message}"
                )
            }
            Self::InvalidResponse { operation, message } => write!(
                formatter,
                "local model provider returned an invalid response during {operation}: {message}"
            ),
            Self::UnsupportedModel { model_id } => {
                write!(
                    formatter,
                    "model '{model_id}' has not been evaluated for intent classification"
                )
            }
            Self::ModelMissing { model_id } => {
                write!(formatter, "model '{model_id}' is not installed in Ollama")
            }
        }
    }
}

impl Error for LocalModelProviderError {}

#[derive(Debug, Clone)]
pub struct OllamaProvider {
    base_url: String,
    status_timeout: Duration,
    classification_timeout: Duration,
    pull_timeout: Duration,
}

impl Default for OllamaProvider {
    fn default() -> Self {
        Self::new(OLLAMA_BASE_URL)
    }
}

impl OllamaProvider {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            status_timeout: STATUS_TIMEOUT,
            classification_timeout: CLASSIFICATION_TIMEOUT,
            pull_timeout: PULL_TIMEOUT,
        }
    }

    fn client(timeout: Duration) -> LocalModelProviderResult<reqwest::blocking::Client> {
        reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|error| LocalModelProviderError::Request {
                operation: "create_http_client".to_string(),
                message: error.to_string(),
            })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url.trim_end_matches('/'), path)
    }

    fn get_json<T>(
        &self,
        path: &str,
        operation: &str,
        timeout: Duration,
    ) -> LocalModelProviderResult<T>
    where
        T: for<'de> Deserialize<'de>,
    {
        let client = Self::client(timeout)?;
        let response = client
            .get(self.url(path))
            .send()
            .map_err(|error| map_reqwest_error(operation, error))?;

        read_json_response(response, operation)
    }

    fn post_json<B, T>(
        &self,
        path: &str,
        body: &B,
        operation: &str,
        timeout: Duration,
    ) -> LocalModelProviderResult<T>
    where
        B: Serialize + ?Sized,
        T: for<'de> Deserialize<'de>,
    {
        let client = Self::client(timeout)?;
        let response = client
            .post(self.url(path))
            .json(body)
            .send()
            .map_err(|error| map_reqwest_error(operation, error))?;

        read_json_response(response, operation)
    }

    pub fn generate_structured_json(
        &self,
        model_id: &str,
        prompt: &str,
        schema: Value,
        operation: &str,
        timeout: Duration,
        num_predict: u64,
    ) -> LocalModelProviderResult<LocalModelStructuredGeneration> {
        let body = json!({
            "model": model_id,
            "prompt": prompt,
            "stream": false,
            "format": schema,
            "options": {
                "temperature": 0,
                "seed": 7,
                "num_predict": num_predict
            },
            "keep_alive": "5m",
            "think": false
        });
        let started = Instant::now();
        let response = self.post_json::<Value, OllamaGenerateResponse>(
            "/api/generate",
            &body,
            operation,
            timeout,
        )?;
        let elapsed_ms = started.elapsed().as_millis();
        let metrics = metrics_from_generate_response(elapsed_ms, &response);

        Ok(LocalModelStructuredGeneration {
            response: response.response,
            metrics: Some(metrics),
        })
    }

    pub fn embed_texts(
        &self,
        model_id: &str,
        input: &[String],
    ) -> LocalModelProviderResult<LocalEmbeddingResponse> {
        let body = json!({
            "model": model_id,
            "input": input,
            "keep_alive": "5m"
        });
        let started = Instant::now();
        let response = self.post_json::<Value, OllamaEmbedResponse>(
            "/api/embed",
            &body,
            "embed",
            EMBEDDING_TIMEOUT,
        )?;
        let elapsed_ms = started.elapsed().as_millis();

        Ok(LocalEmbeddingResponse {
            model_version: response.model.unwrap_or_else(|| model_id.to_string()),
            embeddings: response.embeddings,
            elapsed_ms,
        })
    }

    #[cfg(test)]
    fn list_running_models(&self) -> LocalModelProviderResult<Vec<OllamaRunningModel>> {
        let response = self.get_json::<OllamaPsResponse>(
            "/api/ps",
            "list_running_models",
            self.status_timeout,
        )?;

        Ok(response.models)
    }
}

impl LocalModelProvider for OllamaProvider {
    fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
        let version = self
            .get_json::<OllamaVersionResponse>("/api/version", "status", self.status_timeout)?
            .version;
        let models = self.list_models()?;

        Ok(LocalModelProviderStatus {
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            available: true,
            models,
            version: Some(version),
        })
    }

    fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
        let response =
            self.get_json::<OllamaTagsResponse>("/api/tags", "list_models", self.status_timeout)?;

        Ok(response
            .models
            .into_iter()
            .map(local_model_info_from_ollama_model)
            .collect())
    }

    fn classify(
        &self,
        request: LocalModelClassificationRequest,
    ) -> LocalModelProviderResult<LocalModelClassification> {
        let schema = build_intent_json_schema(&request.capabilities);
        let prompt = build_classification_prompt(&request.query, &request.capabilities);
        let body = json!({
            "model": request.model_id,
            "prompt": prompt,
            "stream": false,
            "format": schema,
            "options": {
                "temperature": 0,
                "seed": 7,
                "num_predict": 96
            },
            "keep_alive": "5m",
            "think": false
        });
        let started = Instant::now();
        let response = self.post_json::<Value, OllamaGenerateResponse>(
            "/api/generate",
            &body,
            "classify",
            self.classification_timeout,
        )?;
        let elapsed_ms = started.elapsed().as_millis();

        parse_model_intent_response(
            &response.response,
            Some(metrics_from_generate_response(elapsed_ms, &response)),
        )
    }

    fn pull_model(&self, model_id: &str) -> LocalModelProviderResult<LocalModelPullResult> {
        if !is_supported_pull_model(model_id) {
            return Err(LocalModelProviderError::UnsupportedModel {
                model_id: model_id.to_string(),
            });
        }

        let body = json!({
            "model": model_id,
            "stream": false
        });
        let response = self.post_json::<Value, OllamaPullResponse>(
            "/api/pull",
            &body,
            "pull_model",
            self.pull_timeout,
        )?;

        Ok(LocalModelPullResult {
            model_id: model_id.to_string(),
            status: response.status,
        })
    }
}

pub fn evaluated_local_intent_models() -> Vec<EvaluatedLocalModel> {
    vec![
        EvaluatedLocalModel {
            id: "qwen3:0.6b".to_string(),
            display_name: "Qwen3 0.6B".to_string(),
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            recommended: false,
            size_label: "523 MB".to_string(),
            parameter_size: "752M".to_string(),
            quantization: "Q4_K_M".to_string(),
            license: "Apache-2.0".to_string(),
            source_url: "https://ollama.com/library/qwen3:0.6b".to_string(),
        },
        EvaluatedLocalModel {
            id: "qwen3:1.7b".to_string(),
            display_name: "Qwen3 1.7B".to_string(),
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            recommended: true,
            size_label: "1.4 GB".to_string(),
            parameter_size: "2.03B".to_string(),
            quantization: "Q4_K_M".to_string(),
            license: "Apache-2.0".to_string(),
            source_url: "https://ollama.com/library/qwen3:1.7b".to_string(),
        },
        EvaluatedLocalModel {
            id: "gemma3:1b".to_string(),
            display_name: "Gemma 3 1B".to_string(),
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            recommended: false,
            size_label: "815 MB".to_string(),
            parameter_size: "1000M".to_string(),
            quantization: "Q4_K_M".to_string(),
            license: "Gemma Terms of Use".to_string(),
            source_url: "https://ollama.com/library/gemma3:1b".to_string(),
        },
        EvaluatedLocalModel {
            id: "gemma3:270m".to_string(),
            display_name: "Gemma 3 270M".to_string(),
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            recommended: false,
            size_label: "292 MB".to_string(),
            parameter_size: "268M".to_string(),
            quantization: "Q8_0".to_string(),
            license: "Gemma Terms of Use".to_string(),
            source_url: "https://ollama.com/library/gemma3:270m".to_string(),
        },
    ]
}

pub fn recommended_local_intent_model() -> EvaluatedLocalModel {
    evaluated_local_intent_models()
        .into_iter()
        .find(|model| model.id == RECOMMENDED_LOCAL_INTENT_MODEL_ID)
        .expect("recommended local intent model must be in evaluated model list")
}

pub fn recommended_local_embedding_model() -> EvaluatedLocalModel {
    EvaluatedLocalModel {
        id: RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID.to_string(),
        display_name: "Qwen3 Embedding 0.6B".to_string(),
        provider: OLLAMA_PROVIDER_NAME.to_string(),
        recommended: true,
        size_label: "639 MB".to_string(),
        parameter_size: "0.6B".to_string(),
        quantization: "Ollama tag default".to_string(),
        license: "Apache-2.0".to_string(),
        source_url: "https://ollama.com/library/qwen3-embedding:0.6b".to_string(),
    }
}

pub fn local_model_runtime_status<P>(
    repository: &Repository,
    provider: &P,
) -> Result<LocalModelRuntimeStatus, rusqlite::Error>
where
    P: LocalModelProvider,
{
    let selected_setting = repository.get_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY)?;

    Ok(runtime_status_from_provider_status(
        selected_setting,
        provider.status(),
    ))
}

pub fn select_local_intent_model<P>(
    repository: &Repository,
    provider: &P,
    model_id: &str,
) -> Result<LocalModelRuntimeStatus, LocalModelSelectionError>
where
    P: LocalModelProvider,
{
    if !is_evaluated_model(model_id) {
        return Err(LocalModelSelectionError::Provider(
            LocalModelProviderError::UnsupportedModel {
                model_id: model_id.to_string(),
            },
        ));
    }

    let provider_status = provider
        .status()
        .map_err(LocalModelSelectionError::Provider)?;

    if !provider_status
        .models
        .iter()
        .any(|model| model_matches_id(model, model_id))
    {
        return Err(LocalModelSelectionError::Provider(
            LocalModelProviderError::ModelMissing {
                model_id: model_id.to_string(),
            },
        ));
    }

    repository
        .upsert_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY, model_id)
        .map_err(LocalModelSelectionError::Repository)?;

    Ok(runtime_status_from_provider_status(
        Some(model_id.to_string()),
        Ok(provider_status),
    ))
}

pub fn pull_and_select_local_intent_model<P>(
    repository: &Repository,
    provider: &P,
    model_id: &str,
) -> Result<LocalModelRuntimeStatus, LocalModelSelectionError>
where
    P: LocalModelProvider,
{
    if !is_evaluated_model(model_id) {
        return Err(LocalModelSelectionError::Provider(
            LocalModelProviderError::UnsupportedModel {
                model_id: model_id.to_string(),
            },
        ));
    }

    provider
        .pull_model(model_id)
        .map_err(LocalModelSelectionError::Provider)?;
    repository
        .upsert_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY, model_id)
        .map_err(LocalModelSelectionError::Repository)?;

    let status = provider
        .status()
        .map_err(LocalModelSelectionError::Provider)?;

    Ok(runtime_status_from_provider_status(
        Some(model_id.to_string()),
        Ok(status),
    ))
}

pub fn pull_recommended_local_embedding_model<P>(
    repository: &Repository,
    provider: &P,
) -> Result<LocalModelRuntimeStatus, LocalModelSelectionError>
where
    P: LocalModelProvider,
{
    provider
        .pull_model(RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID)
        .map_err(LocalModelSelectionError::Provider)?;

    let selected_setting = repository
        .get_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY)
        .map_err(LocalModelSelectionError::Repository)?;
    let status = provider
        .status()
        .map_err(LocalModelSelectionError::Provider)?;

    Ok(runtime_status_from_provider_status(
        selected_setting,
        Ok(status),
    ))
}

#[derive(Debug)]
pub enum LocalModelSelectionError {
    Repository(rusqlite::Error),
    Provider(LocalModelProviderError),
}

impl fmt::Display for LocalModelSelectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository(error) => error.fmt(formatter),
            Self::Provider(error) => error.fmt(formatter),
        }
    }
}

impl Error for LocalModelSelectionError {}

pub fn classify_intent_with_local_model_fallback<P>(
    provider: &P,
    selected_model_id: Option<&str>,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
) -> IntentClassification
where
    P: LocalModelProvider,
{
    match classify_intent_with_local_model(provider, selected_model_id, query, capabilities) {
        Ok(intent) => intent,
        Err(_) => keyword_fallback_intent(keyword_engine, query),
    }
}

pub fn classify_intent_with_local_model<P>(
    provider: &P,
    selected_model_id: Option<&str>,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
) -> Result<IntentClassification, LocalModelIntentError>
where
    P: LocalModelProvider,
{
    let model_id = selected_model_id.ok_or(LocalModelIntentError::NoSelectedModel)?;

    if !is_evaluated_model(model_id) {
        return Err(LocalModelIntentError::Provider(
            LocalModelProviderError::UnsupportedModel {
                model_id: model_id.to_string(),
            },
        ));
    }

    let provider_status = provider.status().map_err(LocalModelIntentError::Provider)?;

    if !provider_status
        .models
        .iter()
        .any(|model| model_matches_id(model, model_id))
    {
        return Err(LocalModelIntentError::Provider(
            LocalModelProviderError::ModelMissing {
                model_id: model_id.to_string(),
            },
        ));
    }

    let classification = provider
        .classify(LocalModelClassificationRequest {
            model_id: model_id.to_string(),
            query: query.clone(),
            capabilities: capabilities.to_vec(),
        })
        .map_err(LocalModelIntentError::Provider)?;

    validate_local_model_classification(classification, model_id, capabilities).map_err(|error| {
        LocalModelIntentError::InvalidOutput {
            message: error.to_string(),
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalModelIntentError {
    NoSelectedModel,
    Provider(LocalModelProviderError),
    InvalidOutput { message: String },
}

impl fmt::Display for LocalModelIntentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSelectedModel => formatter.write_str("no local intent model is selected"),
            Self::Provider(error) => error.fmt(formatter),
            Self::InvalidOutput { message } => {
                write!(
                    formatter,
                    "local intent model output was invalid: {message}"
                )
            }
        }
    }
}

impl Error for LocalModelIntentError {}

fn runtime_status_from_provider_status(
    selected_setting: Option<String>,
    provider_status: LocalModelProviderResult<LocalModelProviderStatus>,
) -> LocalModelRuntimeStatus {
    let evaluated_models = evaluated_local_intent_models();
    let recommended_model = recommended_local_intent_model();
    let recommended_embedding_model = recommended_local_embedding_model();

    match provider_status {
        Ok(status) => {
            let mut models = status.models;
            let installed_model_ids = models
                .iter()
                .map(canonical_model_id)
                .collect::<BTreeSet<_>>();
            let selected_model = selected_setting.clone().or_else(|| {
                installed_model_ids
                    .contains(RECOMMENDED_LOCAL_INTENT_MODEL_ID)
                    .then(|| RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string())
            });
            let ready = selected_model.as_deref().is_some_and(|model_id| {
                installed_model_ids.contains(model_id) && is_evaluated_model(model_id)
            });
            let embedding_ready =
                installed_model_ids.contains(RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID);
            let error = selected_model
                .as_deref()
                .and_then(|model_id| selected_model_error(model_id, &installed_model_ids));

            decorate_model_infos(&mut models, selected_model.as_deref());

            LocalModelRuntimeStatus {
                provider: status.provider,
                available: status.available,
                ready,
                embedding_ready,
                models,
                selected_model,
                recommended_model,
                recommended_embedding_model,
                evaluated_models,
                version: status.version,
                error,
            }
        }
        Err(error) => LocalModelRuntimeStatus {
            provider: OLLAMA_PROVIDER_NAME.to_string(),
            available: false,
            ready: false,
            embedding_ready: false,
            models: Vec::new(),
            selected_model: selected_setting,
            recommended_model,
            recommended_embedding_model,
            evaluated_models,
            version: None,
            error: Some(error.to_string()),
        },
    }
}

fn selected_model_error(model_id: &str, installed_model_ids: &BTreeSet<String>) -> Option<String> {
    if !is_evaluated_model(model_id) {
        return Some(format!(
            "Selected model '{model_id}' has not been evaluated for production intent classification."
        ));
    }

    if !installed_model_ids.contains(model_id) {
        return Some(format!(
            "Selected model '{model_id}' is not installed in Ollama."
        ));
    }

    None
}

fn decorate_model_infos(models: &mut [LocalModelInfo], selected_model: Option<&str>) {
    for model in models {
        let model_id = canonical_model_id(model);
        model.evaluated = is_evaluated_model(&model_id);
        model.compatible = model.evaluated;
        model.recommended = model_id == RECOMMENDED_LOCAL_INTENT_MODEL_ID;
        model.selected = selected_model.is_some_and(|selected| selected == model_id);
    }
}

fn is_evaluated_model(model_id: &str) -> bool {
    evaluated_local_intent_models()
        .iter()
        .any(|model| model.id == model_id)
}

fn is_supported_pull_model(model_id: &str) -> bool {
    is_evaluated_model(model_id) || model_id == RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID
}

fn model_matches_id(model: &LocalModelInfo, model_id: &str) -> bool {
    model.name == model_id || model.model == model_id || canonical_model_id(model) == model_id
}

fn canonical_model_id(model: &LocalModelInfo) -> String {
    if model.model.is_empty() {
        model.name.clone()
    } else {
        model.model.clone()
    }
}

fn keyword_fallback_intent(
    keyword_engine: &KeywordIntentEngine,
    query: &NormalizedQuery,
) -> IntentClassification {
    let mut intent = keyword_engine.classify(query);
    intent.method = KEYWORD_FALLBACK_INTENT_METHOD.to_string();
    intent
}

fn validate_local_model_classification(
    classification: LocalModelClassification,
    model_id: &str,
    capabilities: &[CapabilityRecord],
) -> Result<IntentClassification, LocalModelProviderError> {
    if !classification.confidence.is_finite()
        || classification.confidence < 0.0
        || classification.confidence > 1.0
    {
        return Err(LocalModelProviderError::InvalidResponse {
            operation: "validate_model_output".to_string(),
            message: format!(
                "confidence must be a finite number between 0 and 1, got {}",
                classification.confidence
            ),
        });
    }

    let capability_ids = capabilities
        .iter()
        .map(|capability| capability.id.as_str())
        .collect::<HashSet<_>>();
    let alternatives = validated_alternatives(
        &classification.alternatives,
        classification.capability_id.as_deref(),
        &capability_ids,
    );
    let confidence = round_confidence(classification.confidence);

    match classification.capability_id {
        Some(capability_id) => {
            if !capability_ids.contains(capability_id.as_str()) {
                return Err(LocalModelProviderError::InvalidResponse {
                    operation: "validate_model_output".to_string(),
                    message: format!("unknown capabilityId '{capability_id}'"),
                });
            }

            if confidence < LOCAL_MODEL_MIN_MATCH_CONFIDENCE {
                return Err(LocalModelProviderError::InvalidResponse {
                    operation: "validate_model_output".to_string(),
                    message: format!(
                        "capabilityId '{capability_id}' confidence {confidence:.3} is below the local model acceptance threshold {LOCAL_MODEL_MIN_MATCH_CONFIDENCE:.3}"
                    ),
                });
            }

            Ok(IntentClassification {
                status: IntentClassificationStatus::Matched,
                capability_id: Some(capability_id.clone()),
                confidence,
                alternatives,
                method: LOCAL_MODEL_INTENT_METHOD.to_string(),
                matches: vec![IntentMatch {
                    capability_id,
                    kind: IntentMatchKind::LocalModel,
                    value: model_id.to_string(),
                    score: confidence,
                }],
            })
        }
        None => Ok(IntentClassification {
            status: IntentClassificationStatus::Unknown,
            capability_id: None,
            confidence,
            alternatives,
            method: LOCAL_MODEL_INTENT_METHOD.to_string(),
            matches: Vec::new(),
        }),
    }
}

fn validated_alternatives(
    alternatives: &[String],
    primary_capability_id: Option<&str>,
    capability_ids: &HashSet<&str>,
) -> Vec<IntentAlternative> {
    let mut seen = HashSet::new();

    alternatives
        .iter()
        .filter(|capability_id| {
            primary_capability_id != Some(capability_id.as_str())
                && capability_ids.contains(capability_id.as_str())
                && seen.insert(capability_id.as_str())
        })
        .take(MAX_MODEL_ALTERNATIVES)
        .map(|capability_id| IntentAlternative {
            capability_id: capability_id.clone(),
            confidence: 0.0,
        })
        .collect()
}

fn round_confidence(confidence: f64) -> f64 {
    ((confidence * 1000.0).round()) / 1000.0
}

fn build_classification_prompt(
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
) -> String {
    let capability_lines = capabilities
        .iter()
        .map(|capability| {
            format!(
                "- {}: {} {}",
                capability.id, capability.name, capability.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "You are a closed-set intent classifier.\n\
Choose exactly one capability from the supplied list, or return null when the task does not match any capability.\n\
Do not invent capabilities. Do not answer the user's task. Do not suggest applications.\n\
Return only JSON that matches the provided schema.\n\n\
Capabilities:\n{capability_lines}\n\n\
Original query: {}\n\
Normalized query: {}\n\
Detected language: {:?}",
        query.original, query.normalized, query.language
    )
}

fn build_intent_json_schema(capabilities: &[CapabilityRecord]) -> Value {
    let capability_ids = capabilities
        .iter()
        .map(|capability| capability.id.clone())
        .collect::<Vec<_>>();

    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "capabilityId": {
                "anyOf": [
                    { "type": "string", "enum": capability_ids },
                    { "type": "null" }
                ]
            },
            "confidence": {
                "type": "number",
                "minimum": 0,
                "maximum": 1
            },
            "alternatives": {
                "type": "array",
                "items": {
                    "type": "string",
                    "enum": capabilities
                        .iter()
                        .map(|capability| capability.id.clone())
                        .collect::<Vec<_>>()
                },
                "maxItems": MAX_MODEL_ALTERNATIVES
            }
        },
        "required": ["capabilityId", "confidence", "alternatives"]
    })
}

fn parse_model_intent_response(
    response: &str,
    metrics: Option<LocalModelGenerationMetrics>,
) -> LocalModelProviderResult<LocalModelClassification> {
    let parsed = serde_json::from_str::<ModelIntentResponse>(response).map_err(|error| {
        LocalModelProviderError::InvalidResponse {
            operation: "parse_model_output".to_string(),
            message: error.to_string(),
        }
    })?;

    let confidence = parsed
        .confidence
        .ok_or_else(|| LocalModelProviderError::InvalidResponse {
            operation: "parse_model_output".to_string(),
            message: "missing confidence".to_string(),
        })?;

    Ok(LocalModelClassification {
        capability_id: parsed.capability_id,
        confidence,
        alternatives: parsed.alternatives,
        raw_response: response.to_string(),
        metrics,
    })
}

fn metrics_from_generate_response(
    elapsed_ms: u128,
    response: &OllamaGenerateResponse,
) -> LocalModelGenerationMetrics {
    LocalModelGenerationMetrics {
        elapsed_ms,
        total_duration_ns: response.total_duration,
        load_duration_ns: response.load_duration,
        prompt_eval_duration_ns: response.prompt_eval_duration,
        eval_duration_ns: response.eval_duration,
    }
}

fn local_model_info_from_ollama_model(model: OllamaModel) -> LocalModelInfo {
    let details = model.details.unwrap_or_default();

    LocalModelInfo {
        name: model.name,
        model: model.model.unwrap_or_default(),
        modified_at: model.modified_at,
        size_bytes: model.size,
        digest: model.digest,
        family: details.family,
        parameter_size: details.parameter_size,
        quantization_level: details.quantization_level,
        evaluated: false,
        compatible: false,
        recommended: false,
        selected: false,
    }
}

fn map_reqwest_error(operation: &str, error: reqwest::Error) -> LocalModelProviderError {
    if error.is_timeout() {
        return LocalModelProviderError::Timeout {
            operation: operation.to_string(),
        };
    }

    if error.is_connect() {
        return LocalModelProviderError::Unavailable {
            message: error.to_string(),
        };
    }

    LocalModelProviderError::Request {
        operation: operation.to_string(),
        message: error.to_string(),
    }
}

fn read_json_response<T>(
    response: reqwest::blocking::Response,
    operation: &str,
) -> LocalModelProviderResult<T>
where
    T: for<'de> Deserialize<'de>,
{
    let status = response.status();

    if !status.is_success() {
        let message = response.text().unwrap_or_else(|_| "".to_string());
        return Err(LocalModelProviderError::HttpStatus {
            operation: operation.to_string(),
            status: status.as_u16(),
            message,
        });
    }

    response
        .json::<T>()
        .map_err(|error| LocalModelProviderError::InvalidResponse {
            operation: operation.to_string(),
            message: error.to_string(),
        })
}

#[derive(Debug, Deserialize)]
struct OllamaVersionResponse {
    version: String,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    models: Vec<OllamaModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaModel {
    name: String,
    model: Option<String>,
    modified_at: Option<String>,
    size: Option<u64>,
    digest: Option<String>,
    details: Option<OllamaModelDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct OllamaModelDetails {
    family: Option<String>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaGenerateResponse {
    response: String,
    total_duration: Option<u64>,
    load_duration: Option<u64>,
    prompt_eval_duration: Option<u64>,
    eval_duration: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct OllamaEmbedResponse {
    model: Option<String>,
    embeddings: Vec<Vec<f32>>,
}

#[derive(Debug, Deserialize)]
struct OllamaPullResponse {
    status: String,
}

#[cfg(test)]
#[derive(Debug, Deserialize)]
struct OllamaPsResponse {
    models: Vec<OllamaRunningModel>,
}

#[cfg(test)]
#[derive(Debug, Deserialize)]
struct OllamaRunningModel {
    name: String,
    model: Option<String>,
    size: Option<u64>,
    size_vram: Option<u64>,
    context_length: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelIntentResponse {
    capability_id: Option<String>,
    confidence: Option<f64>,
    #[serde(default)]
    alternatives: Vec<String>,
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use crate::database::{seed_initial_data, DatabaseResult};
    use crate::keyword_intent_engine::{
        IntentClassificationStatus, IntentExample, KeywordIntentEngine,
    };
    use crate::query_normalization::normalize_query;

    use super::*;

    #[test]
    fn ollama_unavailable_falls_back_to_keyword() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::unavailable();

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("record my screen"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.capability_id.as_deref(), Some("screen.record"));

        Ok(())
    }

    #[test]
    fn ollama_available_without_model_falls_back_to_keyword() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_models(Vec::new());

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("compress video"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.capability_id.as_deref(), Some("video.compress"));

        Ok(())
    }

    #[test]
    fn selected_model_missing_falls_back_to_keyword() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider =
            FakeLocalModelProvider::available_with_models(vec![local_model("gemma3:1b")]);

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("merge pdf files"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.capability_id.as_deref(), Some("pdf.merge"));

        Ok(())
    }

    #[test]
    fn model_request_timeout_falls_back_to_keyword() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Err(LocalModelProviderError::Timeout {
                operation: "classify".to_string(),
            }),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("Unpack this zip archive"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.capability_id.as_deref(), Some("files.archive"));

        Ok(())
    }

    #[test]
    fn malformed_json_is_rejected_before_fallback() {
        let error = parse_model_intent_response("not json", None)
            .expect_err("malformed model JSON should be rejected");

        assert!(matches!(
            error,
            LocalModelProviderError::InvalidResponse { .. }
        ));
    }

    #[test]
    fn invalid_capability_id_is_rejected_and_falls_back() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(
                Some("invented.capability"),
                0.9,
                Vec::new(),
            )),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("take a screenshot"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.capability_id.as_deref(), Some("screen.capture"));

        Ok(())
    }

    #[test]
    fn low_confidence_model_match_falls_back_to_keyword() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(Some("files.archive"), 0.3, Vec::new())),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("what should I cook tonight"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(intent.status, IntentClassificationStatus::Unknown);
        assert_eq!(intent.capability_id, None);

        Ok(())
    }

    #[test]
    fn valid_model_result_reports_local_model_method() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(
                Some("image.ocr"),
                0.87,
                vec!["screen.capture".to_string()],
            )),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("extract text from image"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, LOCAL_MODEL_INTENT_METHOD);
        assert_eq!(intent.status, IntentClassificationStatus::Matched);
        assert_eq!(intent.capability_id.as_deref(), Some("image.ocr"));
        assert_eq!(intent.confidence, 0.87);
        assert_eq!(intent.alternatives[0].capability_id, "screen.capture");
        assert_eq!(intent.matches[0].kind, IntentMatchKind::LocalModel);

        Ok(())
    }

    #[test]
    fn null_model_intent_is_valid_unknown_without_keyword_fallback() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(None, 0.34, Vec::new())),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("what should I cook tonight"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, LOCAL_MODEL_INTENT_METHOD);
        assert_eq!(intent.status, IntentClassificationStatus::Unknown);
        assert_eq!(intent.capability_id, None);

        Ok(())
    }

    #[test]
    fn alternative_capability_ids_are_validated_and_deduplicated() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(
                Some("video.compress"),
                0.8,
                vec![
                    "video.convert".to_string(),
                    "invented.capability".to_string(),
                    "video.convert".to_string(),
                    "video.compress".to_string(),
                ],
            )),
        );

        let intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("compress this video"),
            &context.capabilities,
            &context.keyword_engine,
        );

        assert_eq!(intent.method, LOCAL_MODEL_INTENT_METHOD);
        assert_eq!(intent.alternatives.len(), 1);
        assert_eq!(intent.alternatives[0].capability_id, "video.convert");

        Ok(())
    }

    #[test]
    fn provider_request_contains_intent_only_data() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let provider = FakeLocalModelProvider::available_with_classification(
            vec![local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID)],
            Ok(model_classification(Some("pdf.merge"), 0.8, Vec::new())),
        );

        let _intent = classify_intent_with_local_model_fallback(
            &provider,
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
            &normalize_query("merge pdf"),
            &context.capabilities,
            &context.keyword_engine,
        );

        let request = provider
            .last_request
            .borrow()
            .clone()
            .expect("provider should receive one classification request");
        assert_eq!(request.query.normalized, "merge pdf");
        assert_eq!(request.capabilities.len(), 12);
        assert!(request.capabilities.iter().all(|capability| {
            !capability.description.contains("/Applications")
                && !capability.description.contains("detected")
        }));

        Ok(())
    }

    #[test]
    fn installed_model_listing_is_decorated_with_compatibility() {
        let status = runtime_status_from_provider_status(
            None,
            Ok(LocalModelProviderStatus {
                provider: OLLAMA_PROVIDER_NAME.to_string(),
                available: true,
                models: vec![
                    local_model(RECOMMENDED_LOCAL_INTENT_MODEL_ID),
                    local_model("qwen3.5:9b"),
                ],
                version: Some("0.23.3-rc1".to_string()),
            }),
        );

        assert!(status.available);
        assert!(status.ready);
        assert_eq!(
            status.selected_model.as_deref(),
            Some(RECOMMENDED_LOCAL_INTENT_MODEL_ID)
        );
        assert!(status.models[0].compatible);
        assert!(status.models[0].recommended);
        assert!(!status.models[1].compatible);
    }

    #[test]
    fn selected_model_is_persisted_and_restored() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let provider =
            FakeLocalModelProvider::available_with_models(vec![local_model("gemma3:1b")]);

        let status = select_local_intent_model(&repository, &provider, "gemma3:1b")
            .expect("installed evaluated model should be selectable");

        assert_eq!(status.selected_model.as_deref(), Some("gemma3:1b"));
        assert_eq!(
            repository.get_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY)?,
            Some("gemma3:1b".to_string())
        );

        Ok(())
    }

    #[test]
    fn status_does_not_pull_model_automatically() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let provider = FakeLocalModelProvider::available_with_models(Vec::new());

        let status = local_model_runtime_status(&repository, &provider)?;

        assert!(status.available);
        assert!(!status.ready);
        assert_eq!(provider.pull_count.get(), 0);

        Ok(())
    }

    #[test]
    fn keyword_engine_still_works_without_ollama() -> DatabaseResult<()> {
        let context = TestIntentContext::seeded()?;
        let intent = context
            .keyword_engine
            .classify(&normalize_query("extract text from image"));

        assert_eq!(
            intent.method,
            crate::keyword_intent_engine::KEYWORD_INTENT_METHOD
        );
        assert_eq!(intent.capability_id.as_deref(), Some("image.ocr"));

        Ok(())
    }

    struct TestIntentContext {
        capabilities: Vec<CapabilityRecord>,
        keyword_engine: KeywordIntentEngine,
    }

    impl TestIntentContext {
        fn seeded() -> DatabaseResult<Self> {
            let repository = Repository::open_in_memory()?;
            seed_initial_data(&repository)?;
            let capabilities = repository.list_capabilities()?;
            let examples = repository
                .list_capability_examples()?
                .into_iter()
                .map(IntentExample::from_capability_example_record)
                .collect::<Vec<_>>();
            let keyword_engine = KeywordIntentEngine::new(
                capabilities
                    .iter()
                    .map(|capability| capability.id.clone())
                    .collect::<Vec<_>>(),
                examples,
            )
            .expect("seeded keyword engine should build");

            Ok(Self {
                capabilities,
                keyword_engine,
            })
        }
    }

    struct FakeLocalModelProvider {
        status_result: LocalModelProviderResult<LocalModelProviderStatus>,
        classification_result: LocalModelProviderResult<LocalModelClassification>,
        last_request: RefCell<Option<LocalModelClassificationRequest>>,
        pull_count: Cell<usize>,
    }

    impl FakeLocalModelProvider {
        fn unavailable() -> Self {
            Self {
                status_result: Err(LocalModelProviderError::Unavailable {
                    message: "connection refused".to_string(),
                }),
                classification_result: Ok(model_classification(None, 0.0, Vec::new())),
                last_request: RefCell::new(None),
                pull_count: Cell::new(0),
            }
        }

        fn available_with_models(models: Vec<LocalModelInfo>) -> Self {
            Self::available_with_classification(
                models,
                Ok(model_classification(
                    Some("screen.capture"),
                    0.8,
                    Vec::new(),
                )),
            )
        }

        fn available_with_classification(
            models: Vec<LocalModelInfo>,
            classification_result: LocalModelProviderResult<LocalModelClassification>,
        ) -> Self {
            Self {
                status_result: Ok(LocalModelProviderStatus {
                    provider: OLLAMA_PROVIDER_NAME.to_string(),
                    available: true,
                    models,
                    version: Some("0.23.3-rc1".to_string()),
                }),
                classification_result,
                last_request: RefCell::new(None),
                pull_count: Cell::new(0),
            }
        }
    }

    impl LocalModelProvider for FakeLocalModelProvider {
        fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
            self.status_result.clone()
        }

        fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
            self.status().map(|status| status.models)
        }

        fn classify(
            &self,
            request: LocalModelClassificationRequest,
        ) -> LocalModelProviderResult<LocalModelClassification> {
            *self.last_request.borrow_mut() = Some(request);
            self.classification_result.clone()
        }

        fn pull_model(&self, model_id: &str) -> LocalModelProviderResult<LocalModelPullResult> {
            self.pull_count.set(self.pull_count.get() + 1);
            Ok(LocalModelPullResult {
                model_id: model_id.to_string(),
                status: "success".to_string(),
            })
        }
    }

    fn local_model(model_id: &str) -> LocalModelInfo {
        LocalModelInfo {
            name: model_id.to_string(),
            model: model_id.to_string(),
            modified_at: None,
            size_bytes: Some(42),
            digest: Some(format!("digest-{model_id}")),
            family: None,
            parameter_size: None,
            quantization_level: None,
            evaluated: false,
            compatible: false,
            recommended: false,
            selected: false,
        }
    }

    fn model_classification(
        capability_id: Option<&str>,
        confidence: f64,
        alternatives: Vec<String>,
    ) -> LocalModelClassification {
        LocalModelClassification {
            capability_id: capability_id.map(str::to_string),
            confidence,
            alternatives,
            raw_response: "{}".to_string(),
            metrics: None,
        }
    }
}

#[cfg(test)]
mod benchmark_tests {
    use std::collections::BTreeMap;
    use std::error::Error;

    use serde::Deserialize;

    use crate::database::{seed_initial_data, Repository};
    use crate::keyword_intent_engine::{IntentExample, KeywordIntentEngine};
    use crate::query_normalization::normalize_query;

    use super::*;

    const DATASET_JSON: &str = include_str!("../../evaluation/intent-dataset/queries.json");

    #[ignore = "requires a running local Ollama service and installed benchmark models"]
    #[test]
    fn ollama_local_intent_model_benchmark_report() -> Result<(), Box<dyn Error + Send + Sync>> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        let capabilities = repository.list_capabilities()?;
        let examples = repository
            .list_capability_examples()?
            .into_iter()
            .map(IntentExample::from_capability_example_record)
            .collect::<Vec<_>>();
        let keyword_engine = KeywordIntentEngine::new(
            capabilities
                .iter()
                .map(|capability| capability.id.clone())
                .collect::<Vec<_>>(),
            examples,
        )?;
        let records = serde_json::from_str::<Vec<IntentDatasetRecord>>(DATASET_JSON)?;
        let provider = OllamaProvider::default();
        let provider_status = match provider.status() {
            Ok(status) => status,
            Err(error) => {
                println!("ollama local intent benchmark skipped: {error}");
                return Ok(());
            }
        };
        let allow_pull = std::env::var("LOCAL_INTENT_BENCH_PULL").as_deref() == Ok("1");

        println!("local intent benchmark dataset records={}", records.len());
        println!(
            "ollama provider version={} installed_models={}",
            provider_status.version.as_deref().unwrap_or("unknown"),
            provider_status.models.len()
        );
        println!(
            "{}",
            evaluate_keyword(&keyword_engine, &records).render("keyword")
        );

        for model in evaluated_local_intent_models() {
            let mut available_models = provider.list_models()?;
            let mut installed = available_models
                .iter()
                .any(|local_model| model_matches_id(local_model, &model.id));

            if !installed && allow_pull {
                println!("pulling {} through Ollama provider API", model.id);
                provider.pull_model(&model.id)?;
                available_models = provider.list_models()?;
                installed = available_models
                    .iter()
                    .any(|local_model| model_matches_id(local_model, &model.id));
            }

            if !installed {
                println!(
                    "model {} skipped: not installed; set LOCAL_INTENT_BENCH_PULL=1 to explicitly pull",
                    model.id
                );
                continue;
            }

            let local_model = available_models
                .iter()
                .find(|local_model| model_matches_id(local_model, &model.id));
            let mut report = ModelBenchmarkReport::new(
                model.id.clone(),
                local_model.and_then(|local_model| local_model.size_bytes),
            );

            for record in &records {
                let query = normalize_query(&record.query);
                let raw_result = provider.classify(LocalModelClassificationRequest {
                    model_id: model.id.clone(),
                    query,
                    capabilities: capabilities.clone(),
                });

                match raw_result {
                    Ok(classification) => {
                        report.record_metrics(classification.metrics.as_ref());
                        match validate_local_model_classification(
                            classification,
                            &model.id,
                            &capabilities,
                        ) {
                            Ok(intent) => {
                                report.record_classification(
                                    record,
                                    intent.capability_id.as_deref(),
                                    intent.status == IntentClassificationStatus::Unknown,
                                );
                            }
                            Err(error) => {
                                report.invalid_output_count += 1;
                                report.record_classification(record, None, false);
                                report
                                    .invalid_output_messages
                                    .push(format!("{}: {error}", record.id));
                            }
                        }
                    }
                    Err(error) => {
                        report.request_failure_count += 1;
                        report.record_classification(record, None, false);
                        report
                            .invalid_output_messages
                            .push(format!("{}: {error}", record.id));
                    }
                }

                if let Ok(running_models) = provider.list_running_models() {
                    for running_model in running_models {
                        if running_model_matches_id(&running_model, &model.id) {
                            report.observe_running_model(&running_model);
                        }
                    }
                }
            }

            println!("{}", report.render());
        }

        Ok(())
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct IntentDatasetRecord {
        id: String,
        language: String,
        query: String,
        capability_id: String,
    }

    #[derive(Default)]
    struct Count {
        total: usize,
        correct: usize,
    }

    impl Count {
        fn record(&mut self, correct: bool) {
            self.total += 1;
            if correct {
                self.correct += 1;
            }
        }

        fn accuracy(&self) -> f64 {
            if self.total == 0 {
                0.0
            } else {
                self.correct as f64 / self.total as f64
            }
        }
    }

    struct KeywordBenchmarkReport {
        total: usize,
        correct: usize,
        by_language: BTreeMap<String, Count>,
        by_capability: BTreeMap<String, Count>,
        confusions: BTreeMap<(String, String), usize>,
    }

    impl KeywordBenchmarkReport {
        fn render(&self, label: &str) -> String {
            let mut lines = vec![format!(
                "{label}: correct={}/{} accuracy={:.3}",
                self.correct,
                self.total,
                accuracy(self.correct, self.total)
            )];

            lines.push(render_counts("by_language", &self.by_language));
            lines.push(render_counts("by_capability", &self.by_capability));
            lines.push(render_confusions(&self.confusions));

            lines.join("\n")
        }
    }

    fn evaluate_keyword(
        engine: &KeywordIntentEngine,
        records: &[IntentDatasetRecord],
    ) -> KeywordBenchmarkReport {
        let mut report = KeywordBenchmarkReport {
            total: 0,
            correct: 0,
            by_language: BTreeMap::new(),
            by_capability: BTreeMap::new(),
            confusions: BTreeMap::new(),
        };

        for record in records {
            let intent = engine.classify(&normalize_query(&record.query));
            let actual = intent.capability_id.as_deref().unwrap_or("unknown");
            let correct = actual == record.capability_id;

            report.total += 1;
            if correct {
                report.correct += 1;
            } else {
                *report
                    .confusions
                    .entry((record.capability_id.clone(), actual.to_string()))
                    .or_default() += 1;
            }
            report
                .by_language
                .entry(record.language.clone())
                .or_default()
                .record(correct);
            report
                .by_capability
                .entry(record.capability_id.clone())
                .or_default()
                .record(correct);
        }

        report
    }

    struct ModelBenchmarkReport {
        model_id: String,
        model_size_bytes: Option<u64>,
        memory_size_bytes: Option<u64>,
        memory_vram_bytes: Option<u64>,
        context_length: Option<u64>,
        total: usize,
        correct: usize,
        unknown_count: usize,
        invalid_output_count: usize,
        request_failure_count: usize,
        by_language: BTreeMap<String, Count>,
        by_capability: BTreeMap<String, Count>,
        confusions: BTreeMap<(String, String), usize>,
        latency_ms: Vec<u128>,
        load_duration_ms: Vec<f64>,
        invalid_output_messages: Vec<String>,
    }

    impl ModelBenchmarkReport {
        fn new(model_id: String, model_size_bytes: Option<u64>) -> Self {
            Self {
                model_id,
                model_size_bytes,
                memory_size_bytes: None,
                memory_vram_bytes: None,
                context_length: None,
                total: 0,
                correct: 0,
                unknown_count: 0,
                invalid_output_count: 0,
                request_failure_count: 0,
                by_language: BTreeMap::new(),
                by_capability: BTreeMap::new(),
                confusions: BTreeMap::new(),
                latency_ms: Vec::new(),
                load_duration_ms: Vec::new(),
                invalid_output_messages: Vec::new(),
            }
        }

        fn record_classification(
            &mut self,
            record: &IntentDatasetRecord,
            actual: Option<&str>,
            unknown: bool,
        ) {
            let actual = actual.unwrap_or("unknown");
            let correct = actual == record.capability_id;

            self.total += 1;
            if correct {
                self.correct += 1;
            } else {
                *self
                    .confusions
                    .entry((record.capability_id.clone(), actual.to_string()))
                    .or_default() += 1;
            }

            if unknown {
                self.unknown_count += 1;
            }

            self.by_language
                .entry(record.language.clone())
                .or_default()
                .record(correct);
            self.by_capability
                .entry(record.capability_id.clone())
                .or_default()
                .record(correct);
        }

        fn record_metrics(&mut self, metrics: Option<&LocalModelGenerationMetrics>) {
            let Some(metrics) = metrics else {
                return;
            };

            self.latency_ms.push(metrics.elapsed_ms);

            if let Some(load_duration_ns) = metrics.load_duration_ns {
                self.load_duration_ms
                    .push(load_duration_ns as f64 / 1_000_000.0);
            }
        }

        fn observe_running_model(&mut self, running_model: &OllamaRunningModel) {
            self.memory_size_bytes = running_model.size.or(self.memory_size_bytes);
            self.memory_vram_bytes = running_model.size_vram.or(self.memory_vram_bytes);
            self.context_length = running_model.context_length.or(self.context_length);
        }

        fn render(&mut self) -> String {
            self.latency_ms.sort_unstable();
            self.load_duration_ms
                .sort_by(|left, right| left.total_cmp(right));

            let mut lines = vec![format!(
                "model={}: correct={}/{} accuracy={:.3} unknown={} invalid_output={} request_failures={}",
                self.model_id,
                self.correct,
                self.total,
                accuracy(self.correct, self.total),
                self.unknown_count,
                self.invalid_output_count,
                self.request_failure_count
            )];

            lines.push(format!(
                "model_size={} memory_size={} memory_vram={} context_length={}",
                format_bytes(self.model_size_bytes),
                format_bytes(self.memory_size_bytes),
                format_bytes(self.memory_vram_bytes),
                self.context_length
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "unknown".to_string())
            ));
            lines.push(format!(
                "latency_ms: min={} median={} mean={} p95={} first_load_ms={}",
                format_u128(self.latency_ms.first().copied()),
                format_u128(median_u128(&self.latency_ms)),
                format_f64(mean_u128(&self.latency_ms)),
                format_u128(percentile_u128(&self.latency_ms, 95)),
                format_f64(self.load_duration_ms.first().copied())
            ));
            lines.push(render_counts("by_language", &self.by_language));
            lines.push(render_counts("by_capability", &self.by_capability));
            lines.push(render_confusions(&self.confusions));

            if !self.invalid_output_messages.is_empty() {
                lines.push("invalid_output_samples:".to_string());
                for message in self.invalid_output_messages.iter().take(10) {
                    lines.push(format!("  {message}"));
                }
            }

            lines.join("\n")
        }
    }

    fn running_model_matches_id(model: &OllamaRunningModel, model_id: &str) -> bool {
        model.name == model_id || model.model.as_deref() == Some(model_id)
    }

    fn render_counts(label: &str, counts: &BTreeMap<String, Count>) -> String {
        let mut lines = vec![format!("{label}:")];

        for (key, count) in counts {
            lines.push(format!(
                "  {key}: {}/{} ({:.3})",
                count.correct,
                count.total,
                count.accuracy()
            ));
        }

        lines.join("\n")
    }

    fn render_confusions(confusions: &BTreeMap<(String, String), usize>) -> String {
        if confusions.is_empty() {
            return "confusions: none".to_string();
        }

        let mut lines = vec!["confusions:".to_string()];

        for ((expected, actual), count) in confusions {
            lines.push(format!("  {expected} -> {actual}: {count}"));
        }

        lines.join("\n")
    }

    fn accuracy(correct: usize, total: usize) -> f64 {
        if total == 0 {
            0.0
        } else {
            correct as f64 / total as f64
        }
    }

    fn median_u128(values: &[u128]) -> Option<u128> {
        if values.is_empty() {
            None
        } else {
            Some(values[values.len() / 2])
        }
    }

    fn percentile_u128(values: &[u128], percentile: usize) -> Option<u128> {
        if values.is_empty() {
            return None;
        }

        let index = ((values.len() - 1) * percentile) / 100;

        values.get(index).copied()
    }

    fn mean_u128(values: &[u128]) -> Option<f64> {
        if values.is_empty() {
            return None;
        }

        Some(values.iter().sum::<u128>() as f64 / values.len() as f64)
    }

    fn format_u128(value: Option<u128>) -> String {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }

    fn format_f64(value: Option<f64>) -> String {
        value
            .map(|value| format!("{value:.2}"))
            .unwrap_or_else(|| "unknown".to_string())
    }

    fn format_bytes(value: Option<u64>) -> String {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }
}
