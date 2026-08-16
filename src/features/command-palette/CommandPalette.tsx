/**
 * File overview: Implements the primary query input, recommendation flow, and diagnostic surface controls.
 */

import { useRef, useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import ErrorState from "../../components/states/ErrorState";
import LoadingState from "../../components/states/LoadingState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import { formatTauriError, getRecommendationsForQuery } from "../../services/tauri";
import type { RecommendationPipelineResult } from "../../types/ipc";
import DeviceKnowledgeStatusBar from "../diagnostics/DeviceKnowledgeStatusBar";
import ScanDiagnosticsPanel from "../diagnostics/ScanDiagnosticsPanel";
import { useDeviceAnalysisDiagnostics } from "../diagnostics/useDeviceAnalysisDiagnostics";
import LocalModelStatusPanel from "../local-model/LocalModelStatusPanel";
import DocumentMatchesList from "../recommendations/DocumentMatchesList";
import RecommendationList from "../recommendations/RecommendationList";
import {
  errorStatePresentation,
  idleStatePresentation,
  loadingStateForQuery,
  loadingStatePresentation,
  noCandidatesPresentation,
  semanticUnavailablePresentation,
  shouldSubmitQuery,
  unknownIntentPresentation,
} from "../recommendations/recommendationPresentation";

type RecommendationUiState =
  | { status: "idle" }
  | { query: string; status: "loading" }
  | { result: RecommendationPipelineResult; status: "recommendations" }
  | { result: RecommendationPipelineResult; status: "unknownIntent" }
  | { result: RecommendationPipelineResult; status: "noCandidates" }
  | { result: RecommendationPipelineResult; status: "semanticUnavailable" }
  | { message: string; query: string; status: "error" };

/**
 * Compact command palette connected to the real recommendation pipeline and diagnostics.
 */
export default function CommandPalette() {
  const [state, setState] = useState<RecommendationUiState>({ status: "idle" });
  const [query, setQuery] = useState("");
  const [queryError, setQueryError] = useState("");
  const requestSequence = useRef(0);
  const localAiSetupRef = useRef<HTMLDivElement>(null);
  const deviceAnalysis = useDeviceAnalysisDiagnostics();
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
    setState(loadingStateForQuery(trimmedQuery));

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

  function focusLocalAiSetup() {
    localAiSetupRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    localAiSetupRef.current?.focus({ preventScroll: true });
  }

  function renderBody() {
    if (state.status === "loading") {
      const presentation = loadingStatePresentation(state.query);

      return <LoadingState description={presentation.description} title={presentation.title} />;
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

    if (state.status === "semanticUnavailable") {
      return <SemanticUnavailableState result={state.result} />;
    }

    if (state.status === "error") {
      const presentation = errorStatePresentation(state.message);

      return (
        <ErrorState
          description={presentation.description}
          onRetry={() => {
            void submitQuery(state.query);
          }}
          title={presentation.title}
        />
      );
    }

    const presentation = idleStatePresentation();

    return <EmptyState description={presentation.description} title={presentation.title} />;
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

      <DeviceKnowledgeStatusBar
        onContinueAnalysis={deviceAnalysis.analyzeDocs}
        onSetupLocalAi={focusLocalAiSetup}
        onStopAnalysis={deviceAnalysis.stopAnalysis}
        presentation={deviceAnalysis.productPresentation}
      />

      <div className="command-palette__body">{renderBody()}</div>

      <div ref={localAiSetupRef} tabIndex={-1} className="command-palette__local-ai-anchor">
        <LocalModelStatusPanel />
      </div>

      <ScanDiagnosticsPanel
        analysisMessage={deviceAnalysis.analysisMessage}
        diagnostics={deviceAnalysis.diagnostics}
        errorMessage={deviceAnalysis.errorMessage}
        onAnalyzeDocs={deviceAnalysis.analyzeDocs}
        onRescan={deviceAnalysis.rescan}
        onRetry={deviceAnalysis.load}
        onStopAnalysis={deviceAnalysis.stopAnalysis}
        status={deviceAnalysis.status}
      />
    </section>
  );
}

function UnknownIntentState({ result }: { result: RecommendationPipelineResult }) {
  const presentation = unknownIntentPresentation(result);

  return (
    <EmptyState
      action={<DocumentMatchesList language={result.language} matches={result.documentMatches} />}
      description={presentation.description}
      meta={presentation.meta}
      title={presentation.title}
    />
  );
}

function NoCandidatesState({ result }: { result: RecommendationPipelineResult }) {
  const presentation = noCandidatesPresentation(result);

  return (
    <section className="state-panel state-panel--quiet">
      <div className="state-panel__marker" aria-hidden="true">
        0
      </div>
      <div className="state-panel__content">
        <p className="command-palette__eyebrow">{presentation.eyebrow}</p>
        <h2>{presentation.title}</h2>
        <p>{presentation.description}</p>
        {presentation.capabilityDescription ? <p>{presentation.capabilityDescription}</p> : null}
        <p className="recommendation-result__meta">{presentation.meta}</p>
      </div>
    </section>
  );
}

function SemanticUnavailableState({ result }: { result: RecommendationPipelineResult }) {
  const presentation = semanticUnavailablePresentation(result);

  return (
    <EmptyState
      action={<DocumentMatchesList language={result.language} matches={result.documentMatches} />}
      description={presentation.description}
      meta={presentation.meta}
      title={presentation.title}
    />
  );
}
