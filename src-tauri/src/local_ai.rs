// File overview: Wraps local Ollama model status, generation, embeddings, and global inference serialization.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::database::Repository;

pub const KEYWORD_FALLBACK_INTENT_METHOD: &str = "keywordFallback";
pub const LOCAL_MODEL_SELECTED_SETTING_KEY: &str = "local_model.selected_model";
pub const OLLAMA_PROVIDER_NAME: &str = "ollama";
pub const RECOMMENDED_LOCAL_INTENT_MODEL_ID: &str = "qwen3:1.7b";
pub const RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID: &str = "qwen3-embedding:0.6b";

const OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);
const EMBEDDING_TIMEOUT: Duration = Duration::from_secs(60);
const PULL_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const INFERENCE_GATE_CANCEL_CHECK_INTERVAL: Duration = Duration::from_millis(100);

pub type LocalModelProviderResult<T> = Result<T, LocalModelProviderError>;
pub(crate) type LocalAiCancellationCheck = Arc<dyn Fn() -> bool + Send + Sync>;

static LOCAL_AI_INFERENCE_GATE: OnceLock<LocalAiInferenceGate> = OnceLock::new();

thread_local! {
    static LOCAL_AI_INFERENCE_PERMIT_DEPTH: Cell<usize> = const { Cell::new(0) };
    static LOCAL_AI_CANCELLATION_CHECK: RefCell<Option<LocalAiCancellationCheck>> = RefCell::new(None);
}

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
    Cancelled {
        operation: String,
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
            Self::Cancelled { operation } => {
                write!(
                    formatter,
                    "local model request was cancelled before {operation}"
                )
            }
        }
    }
}

impl Error for LocalModelProviderError {}

struct LocalAiInferenceGate {
    state: Mutex<LocalAiInferenceGateState>,
    available: Condvar,
}

impl Default for LocalAiInferenceGate {
    fn default() -> Self {
        Self {
            state: Mutex::new(LocalAiInferenceGateState::default()),
            available: Condvar::new(),
        }
    }
}

#[derive(Default)]
struct LocalAiInferenceGateState {
    in_use: bool,
    active_requests: usize,
    max_observed_concurrency: usize,
}

struct LocalAiInferencePermit {
    gate: &'static LocalAiInferenceGate,
    reentrant: bool,
}

impl Drop for LocalAiInferencePermit {
    fn drop(&mut self) {
        LOCAL_AI_INFERENCE_PERMIT_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });

        if self.reentrant {
            return;
        }

        if let Ok(mut state) = self.gate.state.lock() {
            state.active_requests = state.active_requests.saturating_sub(1);
            state.in_use = false;
            self.gate.available.notify_one();
        }
    }
}

struct LocalAiCancellationScope {
    previous: Option<LocalAiCancellationCheck>,
}

impl LocalAiCancellationScope {
    fn push(cancellation_check: LocalAiCancellationCheck) -> Self {
        let previous = LOCAL_AI_CANCELLATION_CHECK.with(|slot| {
            let mut slot = slot.borrow_mut();
            slot.replace(cancellation_check)
        });

        Self { previous }
    }
}

impl Drop for LocalAiCancellationScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        LOCAL_AI_CANCELLATION_CHECK.with(|slot| {
            *slot.borrow_mut() = previous;
        });
    }
}

pub(crate) fn with_local_ai_cancellation_check<T>(
    cancellation_check: LocalAiCancellationCheck,
    run: impl FnOnce() -> T,
) -> T {
    let _scope = LocalAiCancellationScope::push(cancellation_check);

    run()
}

fn with_serialized_local_ai_inference<T>(
    operation: &str,
    run: impl FnOnce() -> LocalModelProviderResult<T>,
) -> LocalModelProviderResult<T> {
    let _permit = acquire_local_ai_inference_permit(operation)?;

    run()
}

pub(crate) fn notify_local_ai_inference_gate() {
    local_ai_inference_gate().available.notify_all();
}

fn acquire_local_ai_inference_permit(
    operation: &str,
) -> LocalModelProviderResult<LocalAiInferencePermit> {
    if LOCAL_AI_INFERENCE_PERMIT_DEPTH.with(|depth| depth.get() > 0) {
        LOCAL_AI_INFERENCE_PERMIT_DEPTH.with(|depth| depth.set(depth.get() + 1));
        return Ok(LocalAiInferencePermit {
            gate: local_ai_inference_gate(),
            reentrant: true,
        });
    }

    let gate = local_ai_inference_gate();
    let mut state = gate
        .state
        .lock()
        .map_err(|_| gate_poisoned_error(operation))?;

    while state.in_use {
        if local_ai_cancellation_requested() {
            return Err(LocalModelProviderError::Cancelled {
                operation: operation.to_string(),
            });
        }

        let (next_state, _timeout) = gate
            .available
            .wait_timeout(state, INFERENCE_GATE_CANCEL_CHECK_INTERVAL)
            .map_err(|_| gate_poisoned_error(operation))?;
        state = next_state;
    }

    if local_ai_cancellation_requested() {
        return Err(LocalModelProviderError::Cancelled {
            operation: operation.to_string(),
        });
    }

    state.in_use = true;
    state.active_requests += 1;
    state.max_observed_concurrency = state.max_observed_concurrency.max(state.active_requests);
    drop(state);

    LOCAL_AI_INFERENCE_PERMIT_DEPTH.with(|depth| depth.set(depth.get() + 1));

    Ok(LocalAiInferencePermit {
        gate,
        reentrant: false,
    })
}

fn local_ai_inference_gate() -> &'static LocalAiInferenceGate {
    LOCAL_AI_INFERENCE_GATE.get_or_init(LocalAiInferenceGate::default)
}

fn local_ai_cancellation_requested() -> bool {
    LOCAL_AI_CANCELLATION_CHECK.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|cancellation_check| cancellation_check())
    })
}

fn gate_poisoned_error(operation: &str) -> LocalModelProviderError {
    LocalModelProviderError::Request {
        operation: operation.to_string(),
        message: "local AI inference gate is poisoned".to_string(),
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct LocalAiInferenceGateDiagnostics {
    pub(crate) active_requests: usize,
    pub(crate) max_observed_concurrency: usize,
}

#[cfg(test)]
pub(crate) fn local_ai_inference_gate_diagnostics() -> LocalAiInferenceGateDiagnostics {
    let state = local_ai_inference_gate()
        .state
        .lock()
        .expect("local AI inference gate should be readable");

    LocalAiInferenceGateDiagnostics {
        active_requests: state.active_requests,
        max_observed_concurrency: state.max_observed_concurrency,
    }
}

#[cfg(test)]
fn reset_local_ai_inference_gate_diagnostics() {
    let gate = local_ai_inference_gate();
    let mut state = gate
        .state
        .lock()
        .expect("local AI inference gate should be resettable");

    assert!(
        !state.in_use,
        "local AI inference gate cannot be reset while in use"
    );
    state.active_requests = 0;
    state.max_observed_concurrency = 0;
}

#[derive(Debug, Clone)]
pub struct OllamaProvider {
    base_url: String,
    status_timeout: Duration,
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
        with_serialized_local_ai_inference(operation, || {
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
        })
    }

    pub fn embed_texts(
        &self,
        model_id: &str,
        input: &[String],
    ) -> LocalModelProviderResult<LocalEmbeddingResponse> {
        with_serialized_local_ai_inference("embed", || {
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
        })
    }

    #[cfg(test)]
    pub(crate) fn list_running_models(&self) -> LocalModelProviderResult<Vec<OllamaRunningModel>> {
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
    pub(crate) name: String,
    pub(crate) model: Option<String>,
    modified_at: Option<String>,
    pub(crate) size: Option<u64>,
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
    pub(crate) model: Option<String>,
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
pub(crate) struct OllamaRunningModel {
    pub(crate) name: String,
    pub(crate) model: Option<String>,
    pub(crate) size: Option<u64>,
    pub(crate) size_vram: Option<u64>,
    pub(crate) context_length: Option<u64>,
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Barrier, Mutex, MutexGuard, OnceLock,
    };
    use std::thread;

    use crate::database::{DatabaseResult, Repository};

    use super::*;

    static LOCAL_AI_GATE_TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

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
    fn local_ai_inference_gate_serializes_concurrent_callers() {
        let _lock = local_ai_gate_test_lock();
        reset_local_ai_inference_gate_diagnostics();
        let start = Arc::new(Barrier::new(3));
        let active_requests = Arc::new(AtomicUsize::new(0));
        let max_observed = Arc::new(AtomicUsize::new(0));

        let handles = (0..2)
            .map(|_| {
                let start = Arc::clone(&start);
                let active_requests = Arc::clone(&active_requests);
                let max_observed = Arc::clone(&max_observed);

                thread::spawn(move || {
                    start.wait();
                    with_serialized_local_ai_inference("fixture_inference", || {
                        let active = active_requests.fetch_add(1, Ordering::SeqCst) + 1;
                        max_observed.fetch_max(active, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(50));
                        active_requests.fetch_sub(1, Ordering::SeqCst);

                        Ok(())
                    })
                    .expect("fixture inference should complete");
                })
            })
            .collect::<Vec<_>>();

        start.wait();

        for handle in handles {
            handle.join().expect("fixture thread should not panic");
        }

        assert_eq!(max_observed.load(Ordering::SeqCst), 1);
        assert_eq!(
            local_ai_inference_gate_diagnostics().max_observed_concurrency,
            1
        );
    }

    #[test]
    fn cancellation_prevents_waiting_request_from_starting_after_permit_releases() {
        let _lock = local_ai_gate_test_lock();
        reset_local_ai_inference_gate_diagnostics();
        let holder_started = Arc::new(AtomicBool::new(false));
        let holder_started_for_thread = Arc::clone(&holder_started);
        let holder = thread::spawn(move || {
            with_serialized_local_ai_inference("held_fixture_inference", || {
                holder_started_for_thread.store(true, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(150));

                Ok(())
            })
            .expect("holder inference should complete");
        });

        while !holder_started.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }

        let cancellation_requested = Arc::new(AtomicBool::new(false));
        let request_started = Arc::new(AtomicUsize::new(0));
        let waiter_cancellation = Arc::clone(&cancellation_requested);
        let waiter_started = Arc::clone(&request_started);
        let waiter = thread::spawn(move || {
            with_local_ai_cancellation_check(
                Arc::new(move || waiter_cancellation.load(Ordering::SeqCst)),
                || {
                    with_serialized_local_ai_inference("cancelled_fixture_inference", || {
                        waiter_started.fetch_add(1, Ordering::SeqCst);

                        Ok(())
                    })
                },
            )
        });

        thread::sleep(Duration::from_millis(25));
        cancellation_requested.store(true, Ordering::SeqCst);
        notify_local_ai_inference_gate();

        let result = waiter.join().expect("waiter thread should not panic");
        holder.join().expect("holder thread should not panic");

        assert!(matches!(
            result,
            Err(LocalModelProviderError::Cancelled { .. })
        ));
        assert_eq!(request_started.load(Ordering::SeqCst), 0);
    }

    fn local_ai_gate_test_lock() -> MutexGuard<'static, ()> {
        LOCAL_AI_GATE_TEST_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .expect("local AI gate tests should serialize shared gate diagnostics")
    }

    struct FakeLocalModelProvider {
        status_result: LocalModelProviderResult<LocalModelProviderStatus>,
        pull_count: Cell<usize>,
    }

    impl FakeLocalModelProvider {
        fn available_with_models(models: Vec<LocalModelInfo>) -> Self {
            Self {
                status_result: Ok(LocalModelProviderStatus {
                    provider: OLLAMA_PROVIDER_NAME.to_string(),
                    available: true,
                    models,
                    version: Some("0.23.3-rc1".to_string()),
                }),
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
}
