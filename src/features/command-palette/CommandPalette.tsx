import { useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import ScanDiagnosticsPanel from "../diagnostics/ScanDiagnosticsPanel";

type PaletteMode = "idle" | "recommendationsUnavailable";

/**
 * Compact command palette with real detected application data and a placeholder search state.
 */
export default function CommandPalette() {
  const [mode, setMode] = useState<PaletteMode>("idle");
  const [query, setQuery] = useState("");
  const [queryError, setQueryError] = useState("");
  const [lastSubmittedQuery, setLastSubmittedQuery] = useState("");

  function submitQuery() {
    setQueryError("");

    const trimmedQuery = query.trim();

    if (!trimmedQuery) {
      setQueryError("Enter a task before searching.");
      return;
    }

    setLastSubmittedQuery(trimmedQuery);
    setMode("recommendationsUnavailable");
  }

  function renderBody() {
    if (mode === "recommendationsUnavailable") {
      return (
        <EmptyState
          action={
            <Button onClick={() => setMode("idle")} variant="primary">
              Reset
            </Button>
          }
          description={`"${lastSubmittedQuery}" is kept only in this session. Intent detection and ranking are not connected yet.`}
          title="Recommendations unavailable"
        />
      );
    }

    return (
      <EmptyState
        description="Detected applications below are loaded from SQLite. Recommendations will appear after intent detection and ranking are connected."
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

      {/* Active palette state */}
      <div className="command-palette__body">{renderBody()}</div>

      {/* Real device-analysis diagnostics */}
      <ScanDiagnosticsPanel />
    </section>
  );
}
