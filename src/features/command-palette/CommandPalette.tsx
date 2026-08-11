import { useRef, useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import ErrorState from "../../components/states/ErrorState";
import LoadingState from "../../components/states/LoadingState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import { formatTauriError, getRecommendationsForQuery } from "../../services/tauri";
import type { RecommendationPipelineResult } from "../../types/ipc";
import ScanDiagnosticsPanel from "../diagnostics/ScanDiagnosticsPanel";
import LocalModelStatusPanel from "../local-model/LocalModelStatusPanel";
import RecommendationList from "../recommendations/RecommendationList";
import {
  capabilityLabel,
  formatMatchStrength,
  shouldSubmitQuery,
} from "../recommendations/recommendationPresentation";

type RecommendationUiState =
  | { status: "idle" }
  | { query: string; status: "loading" }
  | { result: RecommendationPipelineResult; status: "recommendations" }
  | { result: RecommendationPipelineResult; status: "unknownIntent" }
  | { result: RecommendationPipelineResult; status: "noCandidates" }
  | { message: string; query: string; status: "error" };

/**
 * Compact command palette connected to the real recommendation pipeline and diagnostics.
 */
export default function CommandPalette() {
  const [state, setState] = useState<RecommendationUiState>({ status: "idle" });
  const [query, setQuery] = useState("");
  const [queryError, setQueryError] = useState("");
  const requestSequence = useRef(0);
  const isLoading = state.status === "loading";

  async function submitQuery(nextQuery = query) {
    setQueryError("");

    const trimmedQuery = nextQuery.trim();

    if (!shouldSubmitQuery(trimmedQuery)) {
      setQueryError("Enter a task before searching.");
      return;
    }

    const requestId = requestSequence.current + 1;
    requestSequence.current = requestId;
    setState({ query: trimmedQuery, status: "loading" });

    try {
      const result = await getRecommendationsForQuery(trimmedQuery);

      if (requestSequence.current !== requestId) {
        return;
      }

      setState({ result, status: result.status });
    } catch (error: unknown) {
      if (requestSequence.current !== requestId) {
        return;
      }

      setState({
        message: formatTauriError(error),
        query: trimmedQuery,
        status: "error",
      });
    }
  }

  function renderBody() {
    if (state.status === "loading") {
      return (
        <LoadingState
          description={`Checking "${state.query}" against detected local tools.`}
          title="Finding recommendations"
        />
      );
    }

    if (state.status === "recommendations") {
      return <RecommendationList result={state.result} />;
    }

    if (state.status === "unknownIntent") {
      return <UnknownIntentState result={state.result} />;
    }

    if (state.status === "noCandidates") {
      return <NoCandidatesState result={state.result} />;
    }

    if (state.status === "error") {
      return (
        <ErrorState
          description={state.message || "Could not run the recommendation pipeline."}
          onRetry={() => {
            void submitQuery(state.query);
          }}
          title="Recommendation search failed"
        />
      );
    }

    return (
      <EmptyState
        description="Use the primary input above for natural-language tasks. Device Analysis below is only for inspecting detected applications."
        title="Describe what you want to do"
      />
    );
  }

  return (
    <section className="command-palette" aria-label="Local tool recommender">
      <header className="command-palette__header">
        <div>
          <p className="command-palette__eyebrow">Local Tool Recommender</p>
          <h1>Find a local tool</h1>
        </div>
        <kbd>Cmd K</kbd>
      </header>

      <form
        className="command-palette__search"
        onSubmit={(event) => {
          event.preventDefault();
          void submitQuery();
        }}
      >
        <Input
          autoFocus
          disabled={isLoading}
          helperText={queryError}
          id="task-query"
          label="What do you want to do?"
          onChange={(event) => {
            setQuery(event.currentTarget.value);
            setQueryError("");
          }}
          placeholder="Record my screen, merge PDFs, create an archive..."
          status={queryError ? "error" : "default"}
          value={query}
        />
        <Button isLoading={isLoading} type="submit" variant="primary">
          Search
        </Button>
      </form>

      <div className="command-palette__body">{renderBody()}</div>

      <LocalModelStatusPanel />

      <ScanDiagnosticsPanel />
    </section>
  );
}

function UnknownIntentState({ result }: { result: RecommendationPipelineResult }) {
  const isUkrainian = result.language === "uk";

  return (
    <EmptyState
      description={
        isUkrainian
          ? `Спробуйте описати задачу іншими словами. Запит: "${result.originalQuery}".`
          : `Try describing the task another way. Query: "${result.originalQuery}".`
      }
      title={isUkrainian ? "Не вдалося визначити задачу" : "Task not recognized"}
    />
  );
}

function NoCandidatesState({ result }: { result: RecommendationPipelineResult }) {
  const capabilityId = result.intent.capabilityId;
  const label = capabilityLabel(capabilityId, result.language);
  const isUkrainian = result.language === "uk";

  return (
    <section className="state-panel state-panel--quiet">
      <div className="state-panel__marker" aria-hidden="true">
        0
      </div>
      <div className="state-panel__content">
        <p className="command-palette__eyebrow">
          {isUkrainian ? "Задачу визначено" : "Intent detected"}
        </p>
        <h2>{label}</h2>
        <p>
          {isUkrainian
            ? "На цьому пристрої не знайдено локального інструмента з підтвердженою підтримкою цієї можливості."
            : "No detected local tool has confirmed evidence for this capability on this device."}
        </p>
        <p className="recommendation-result__meta">
          {isUkrainian ? "Сила збігу" : "Match strength"}:{" "}
          {formatMatchStrength(result.intent.confidence, result.language)}
          {capabilityId ? <span> · {capabilityId}</span> : null}
        </p>
      </div>
    </section>
  );
}
