import { useEffect, useMemo, useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import ErrorState from "../../components/states/ErrorState";
import LoadingState from "../../components/states/LoadingState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import InstructionPanel from "../instructions/InstructionPanel";
import RecommendationList from "../recommendations/RecommendationList";
import PermissionDialog from "../screen-analysis/PermissionDialog";
import type { Recommendation } from "../../types/recommendations";

type PaletteMode =
  | "idle"
  | "loading"
  | "recommendations"
  | "instructions"
  | "permission"
  | "noResults"
  | "error";

const mockRecommendations: Recommendation[] = [
  {
    id: "preview-pdf-merge",
    application: {
      id: "preview",
      name: "Preview",
      executable: "/System/Applications/Preview.app",
      free: true,
      installed: true,
      local: true,
      platform: "macos",
      requiresInternet: false,
      systemTool: true,
    },
    capability: "pdf.merge",
    explanation:
      "Preview is already installed, works locally, and can combine PDF pages without extra software.",
    instructionSteps: [
      "Open the PDF files in Preview.",
      "Show thumbnails from the sidebar.",
      "Drag pages between documents, then save the combined file.",
    ],
    score: 0.94,
  },
  {
    id: "quicktime-screen-record",
    application: {
      id: "quicktime-player",
      name: "QuickTime Player",
      executable: "/System/Applications/QuickTime Player.app",
      free: true,
      installed: true,
      local: true,
      platform: "macos",
      requiresInternet: false,
      systemTool: true,
    },
    capability: "screen.record",
    explanation:
      "QuickTime Player is local, free, and supports simple screen recording on macOS.",
    instructionSteps: [
      "Open QuickTime Player.",
      "Choose File, then New Screen Recording.",
      "Select the recording area and start recording.",
    ],
    score: 0.88,
  },
  {
    id: "finder-archive",
    application: {
      id: "finder",
      name: "Finder",
      executable: "/System/Library/CoreServices/Finder.app",
      free: true,
      installed: true,
      local: true,
      platform: "macos",
      requiresInternet: false,
      systemTool: true,
    },
    capability: "files.archive",
    explanation:
      "Finder is a built-in local option for creating archives from selected files.",
    instructionSteps: [
      "Select the files in Finder.",
      "Open the context menu.",
      "Choose Compress to create a zip archive.",
    ],
    score: 0.82,
  },
];

/**
 * Compact command palette that wires the MVP UI states together using mock data.
 */
export default function CommandPalette() {
  const [mode, setMode] = useState<PaletteMode>("idle");
  const [query, setQuery] = useState("");
  const [queryError, setQueryError] = useState("");
  const [lastSubmittedQuery, setLastSubmittedQuery] = useState("");
  const [selectedRecommendationId, setSelectedRecommendationId] = useState(
    mockRecommendations[0].id,
  );
  const [statusMessage, setStatusMessage] = useState("");

  const selectedRecommendation = useMemo(
    () =>
      mockRecommendations.find(
        (recommendation) => recommendation.id === selectedRecommendationId,
      ) ?? mockRecommendations[0],
    [selectedRecommendationId],
  );

  // Mock async boundary for idle -> loading -> recommendations.
  // Later this is where intent detection, tool discovery, and ranking will be invoked.
  useEffect(() => {
    if (mode !== "loading") {
      return;
    }

    const timeoutId = window.setTimeout(() => {
      setMode("recommendations");
      setStatusMessage("Showing mock recommendations.");
    }, 700);

    return () => window.clearTimeout(timeoutId);
  }, [mode]);

  function submitQuery() {
    setStatusMessage("");
    setQueryError("");

    const trimmedQuery = query.trim();

    if (!trimmedQuery) {
      setQueryError("Enter a task before searching.");
      return;
    }

    setLastSubmittedQuery(trimmedQuery);
    setMode("loading");
  }

  function handleOpen(recommendation: Recommendation) {
    setSelectedRecommendationId(recommendation.id);
    setStatusMessage(`${recommendation.application.name} open action is mocked.`);
  }

  function handleShowInstructions(recommendation: Recommendation) {
    setSelectedRecommendationId(recommendation.id);
    setMode("instructions");
    setStatusMessage("");
  }

  function renderBody() {
    if (mode === "loading") {
      return <LoadingState />;
    }

    if (mode === "recommendations") {
      return (
        <RecommendationList
          onOpen={handleOpen}
          onShowInstructions={handleShowInstructions}
          recommendations={mockRecommendations}
          selectedRecommendationId={selectedRecommendationId}
        />
      );
    }

    if (mode === "instructions") {
      return (
        <InstructionPanel
          onBack={() => setMode("recommendations")}
          onOpen={handleOpen}
          recommendation={selectedRecommendation}
        />
      );
    }

    if (mode === "permission") {
      return (
        <PermissionDialog
          onCancel={() => setMode("idle")}
          onOpenSettings={() =>
            setStatusMessage("Settings action is mocked for this UI state.")
          }
        />
      );
    }

    if (mode === "noResults") {
      return (
        <EmptyState
          action={
            <Button onClick={() => setMode("idle")} variant="primary">
              Reset
            </Button>
          }
          description={`No mock tools matched "${
            lastSubmittedQuery || "this request"
          }". Try a different task or check another state.`}
          title="No results found"
        />
      );
    }

    if (mode === "error") {
      return (
        <ErrorState
          description="This state lets the UI be checked without calling backend services."
          onRetry={() => setMode("idle")}
        />
      );
    }

    return (
      <EmptyState
        description="Type a task to see up to three local tool recommendations."
        title="What do you want to do?"
      />
    );
  }

  return (
    <section className="command-palette" aria-label="Local tool recommender">
      {/* Palette header */}
      <header className="command-palette__header">
        <div>
          <p className="command-palette__eyebrow">Local Tool Recommender</p>
          <h1>Find a local tool</h1>
        </div>
        <kbd>Cmd K</kbd>
      </header>

      {/* Query input */}
      <form
        className="command-palette__search"
        onSubmit={(event) => {
          event.preventDefault();
          submitQuery();
        }}
      >
        <Input
          autoFocus
          helperText={queryError}
          id="task-query"
          onChange={(event) => {
            setQuery(event.currentTarget.value);
            setQueryError("");
          }}
          placeholder="Compress a video, merge PDFs, resize an image..."
          status={queryError ? "error" : "default"}
          value={query}
        />
        <Button type="submit" variant="primary">
          Search
        </Button>
      </form>

      {/* Mock state controls */}
      <div className="command-palette__toolbar" aria-label="Mock state controls">
        <Button onClick={() => setMode("permission")} size="small" variant="ghost">
          Analyze screen
        </Button>
        <div className="command-palette__segments">
          <Button onClick={() => setMode("idle")} size="small" variant="ghost">
            Idle
          </Button>
          <Button onClick={() => setMode("loading")} size="small" variant="ghost">
            Loading
          </Button>
          <Button
            onClick={() => setMode("recommendations")}
            size="small"
            variant="ghost"
          >
            Results
          </Button>
          <Button
            onClick={() => {
              setLastSubmittedQuery(query.trim() || "compress a video");
              setMode("noResults");
            }}
            size="small"
            variant="ghost"
          >
            No results
          </Button>
          <Button onClick={() => setMode("error")} size="small" variant="ghost">
            Error
          </Button>
        </div>
      </div>

      {/* Active palette state */}
      <div className="command-palette__body">{renderBody()}</div>

      {/* Mock action feedback */}
      {statusMessage ? (
        <p className="command-palette__status" aria-live="polite">
          {statusMessage}
        </p>
      ) : null}
    </section>
  );
}
