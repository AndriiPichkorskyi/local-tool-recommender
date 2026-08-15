/**
 * File overview: Displays local model readiness and setup actions for Ollama-backed features.
 */

import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useMemo, useState } from "react";
import Button from "../../components/ui/Button";
import {
  formatTauriError,
  getLocalModelRuntimeStatus,
  pullLocalEmbeddingModel,
  pullLocalIntentModel,
  selectLocalIntentModel,
} from "../../services/tauri";
import type { EvaluatedLocalModel, LocalModelInfo, LocalModelRuntimeStatus } from "../../types/ipc";

const OLLAMA_DOWNLOAD_URL = "https://ollama.com/download";

type LocalModelPanelState =
  | { status: "loading" }
  | { runtime: LocalModelRuntimeStatus; status: "ready" }
  | { message: string; status: "error" };

/**
 * Compact optional setup/status surface for local intent classification.
 */
export default function LocalModelStatusPanel() {
  const [state, setState] = useState<LocalModelPanelState>({ status: "loading" });
  const [selectedModelId, setSelectedModelId] = useState("");
  const [actionState, setActionState] = useState<
    "idle" | "selecting" | "downloading" | "downloadingEmbedding"
  >("idle");
  const [actionMessage, setActionMessage] = useState("");

  useEffect(() => {
    void refreshStatus();
  }, []);

  async function refreshStatus() {
    try {
      const runtime = await getLocalModelRuntimeStatus();
      setState({ runtime, status: "ready" });
      setSelectedModelId(defaultSelectedModelId(runtime));
    } catch (error: unknown) {
      setState({ message: formatTauriError(error), status: "error" });
    }
  }

  async function selectModel() {
    if (!selectedModelId) {
      return;
    }

    setActionState("selecting");
    setActionMessage("");

    try {
      const runtime = await selectLocalIntentModel(selectedModelId);
      setState({ runtime, status: "ready" });
      setSelectedModelId(defaultSelectedModelId(runtime));
      setActionMessage("Selected model saved.");
    } catch (error: unknown) {
      setActionMessage(formatTauriError(error));
    } finally {
      setActionState("idle");
    }
  }

  async function downloadRecommendedModel(modelId: string) {
    setActionState("downloading");
    setActionMessage("Downloading model through Ollama.");

    try {
      const runtime = await pullLocalIntentModel(modelId);
      setState({ runtime, status: "ready" });
      setSelectedModelId(defaultSelectedModelId(runtime));
      setActionMessage("Model downloaded and selected.");
    } catch (error: unknown) {
      setActionMessage(formatTauriError(error));
    } finally {
      setActionState("idle");
    }
  }

  async function downloadEmbeddingModel() {
    setActionState("downloadingEmbedding");
    setActionMessage("Downloading semantic search model through Ollama.");

    try {
      const runtime = await pullLocalEmbeddingModel();
      setState({ runtime, status: "ready" });
      setSelectedModelId(defaultSelectedModelId(runtime));
      setActionMessage("Semantic search model downloaded.");
    } catch (error: unknown) {
      setActionMessage(formatTauriError(error));
    } finally {
      setActionState("idle");
    }
  }

  async function openOllamaSetup() {
    try {
      await openUrl(OLLAMA_DOWNLOAD_URL);
    } catch (error: unknown) {
      setActionMessage(formatTauriError(error));
    }
  }

  if (state.status === "loading") {
    return (
      <section className="local-model" aria-label="Local AI status">
        <LocalModelHeader statusLabel="Checking" />
      </section>
    );
  }

  if (state.status === "error") {
    return (
      <section className="local-model" aria-label="Local AI status">
        <LocalModelHeader statusLabel="Keyword fallback active" />
        <p className="local-model__error">{state.message}</p>
      </section>
    );
  }

  return (
    <LocalModelRuntimeView
      actionMessage={actionMessage}
      actionState={actionState}
      onDownloadEmbeddingModel={downloadEmbeddingModel}
      onDownloadRecommendedModel={downloadRecommendedModel}
      onOpenOllamaSetup={openOllamaSetup}
      onRefresh={refreshStatus}
      onSelectModel={selectModel}
      runtime={state.runtime}
      selectedModelId={selectedModelId}
      setSelectedModelId={setSelectedModelId}
    />
  );
}

type LocalModelRuntimeViewProps = {
  actionMessage: string;
  actionState: "idle" | "selecting" | "downloading" | "downloadingEmbedding";
  onDownloadEmbeddingModel: () => Promise<void>;
  onDownloadRecommendedModel: (modelId: string) => Promise<void>;
  onOpenOllamaSetup: () => Promise<void>;
  onRefresh: () => Promise<void>;
  onSelectModel: () => Promise<void>;
  runtime: LocalModelRuntimeStatus;
  selectedModelId: string;
  setSelectedModelId: (modelId: string) => void;
};

function LocalModelRuntimeView({
  actionMessage,
  actionState,
  onDownloadEmbeddingModel,
  onDownloadRecommendedModel,
  onOpenOllamaSetup,
  onRefresh,
  onSelectModel,
  runtime,
  selectedModelId,
  setSelectedModelId,
}: LocalModelRuntimeViewProps) {
  const compatibleModels = useMemo(
    () => runtime.models.filter((model) => model.compatible),
    [runtime.models],
  );
  const otherLocalModelCount = runtime.models.filter((model) => !model.compatible).length;
  const recommendedInstalled = compatibleModels.some(
    (model) => canonicalModelId(model) === runtime.recommendedModel.id,
  );
  const canSelect =
    Boolean(selectedModelId) &&
    (selectedModelId !== runtime.selectedModel || !runtime.ready) &&
    actionState === "idle";

  return (
    <section className="local-model" aria-label="Local AI status">
      <LocalModelHeader statusLabel={statusLabel(runtime)} />

      <div className="local-model__content">
        <p>
          Provider: {runtime.provider}
          {runtime.version ? <span> · {runtime.version}</span> : null}
        </p>
        <p>
          Recommended: {runtime.recommendedModel.displayName} · {runtime.recommendedModel.sizeLabel}
        </p>
        <p>
          Semantic search: {runtime.recommendedEmbeddingModel.displayName} ·{" "}
          {runtime.embeddingReady ? "ready" : "not installed"}
        </p>
        {runtime.error ? <p className="local-model__error">{runtime.error}</p> : null}
        {otherLocalModelCount > 0 ? (
          <p>{otherLocalModelCount} local model(s) are installed but not evaluated for this app.</p>
        ) : null}
      </div>

      <div className="local-model__actions">
        {!runtime.available ? (
          <Button onClick={onOpenOllamaSetup} size="small" variant="ghost">
            Set up Ollama
          </Button>
        ) : null}

        {runtime.available && compatibleModels.length > 0 ? (
          <label className="local-model__select">
            <span>Model</span>
            <select
              disabled={actionState !== "idle"}
              onChange={(event) => {
                setSelectedModelId(event.currentTarget.value);
              }}
              value={selectedModelId}
            >
              {compatibleModels.map((model) => (
                <option key={canonicalModelId(model)} value={canonicalModelId(model)}>
                  {modelOptionLabel(model, runtime.evaluatedModels)}
                </option>
              ))}
            </select>
          </label>
        ) : null}

        {runtime.available && compatibleModels.length > 0 ? (
          <Button
            disabled={!canSelect}
            isLoading={actionState === "selecting"}
            onClick={() => {
              void onSelectModel();
            }}
            size="small"
            variant="secondary"
          >
            Use model
          </Button>
        ) : null}

        {runtime.available && !recommendedInstalled ? (
          <Button
            disabled={actionState !== "idle"}
            isLoading={actionState === "downloading"}
            onClick={() => {
              void onDownloadRecommendedModel(runtime.recommendedModel.id);
            }}
            size="small"
            variant="ghost"
          >
            Download recommended
          </Button>
        ) : null}

        {runtime.available && !runtime.embeddingReady ? (
          <Button
            disabled={actionState !== "idle"}
            isLoading={actionState === "downloadingEmbedding"}
            onClick={() => {
              void onDownloadEmbeddingModel();
            }}
            size="small"
            variant="ghost"
          >
            Download search model
          </Button>
        ) : null}

        <Button
          disabled={actionState !== "idle"}
          onClick={() => {
            void onRefresh();
          }}
          size="small"
          variant="ghost"
        >
          Refresh
        </Button>
      </div>

      {actionMessage ? <p className="local-model__action-message">{actionMessage}</p> : null}
    </section>
  );
}

function LocalModelHeader({ statusLabel }: { statusLabel: string }) {
  return (
    <div className="local-model__header">
      <div>
        <p className="command-palette__eyebrow">Local AI</p>
        <h2>{statusLabel}</h2>
      </div>
    </div>
  );
}

function statusLabel(runtime: LocalModelRuntimeStatus) {
  if (!runtime.available) {
    return "Not detected";
  }

  if (runtime.ready) {
    return "Ready";
  }

  if (runtime.selectedModel && runtime.error) {
    return "Model missing";
  }

  return "Keyword fallback active";
}

function defaultSelectedModelId(runtime: LocalModelRuntimeStatus) {
  const compatibleModels = runtime.models.filter((model) => model.compatible);

  return runtime.selectedModel ?? compatibleModels[0]?.model ?? compatibleModels[0]?.name ?? "";
}

function canonicalModelId(model: LocalModelInfo) {
  return model.model || model.name;
}

function modelOptionLabel(model: LocalModelInfo, evaluatedModels: EvaluatedLocalModel[]) {
  const modelId = canonicalModelId(model);
  const evaluatedModel = evaluatedModels.find((candidate) => candidate.id === modelId);
  const displayName = evaluatedModel?.displayName ?? model.name;
  const markers = [model.recommended ? "recommended" : "", model.selected ? "selected" : ""]
    .filter(Boolean)
    .join(", ");

  return markers ? `${displayName} (${markers})` : displayName;
}
