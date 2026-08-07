import { useEffect, useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import { getDetectedApplications, syncDetectedApplications } from "../../services/tauri";
import type { ApplicationMatchMethod, PersistedDetectedApplication } from "../../types/ipc";

type PaletteMode = "idle" | "recommendationsUnavailable";

type DetectedApplicationsStatus = "loading" | "ready" | "syncing" | "failed";

/**
 * Compact command palette with real detected application data and a placeholder search state.
 */
export default function CommandPalette() {
  const [mode, setMode] = useState<PaletteMode>("idle");
  const [query, setQuery] = useState("");
  const [queryError, setQueryError] = useState("");
  const [lastSubmittedQuery, setLastSubmittedQuery] = useState("");
  const [statusMessage, setStatusMessage] = useState("");
  const [detectedApplications, setDetectedApplications] = useState<PersistedDetectedApplication[]>(
    [],
  );
  const [detectedApplicationsStatus, setDetectedApplicationsStatus] =
    useState<DetectedApplicationsStatus>("loading");
  const [detectedApplicationsError, setDetectedApplicationsError] = useState("");

  useEffect(() => {
    let isCancelled = false;

    getDetectedApplications()
      .then((applications) => {
        if (!isCancelled) {
          setDetectedApplications(applications);
          setDetectedApplicationsStatus("ready");
        }
      })
      .catch((error: unknown) => {
        if (!isCancelled) {
          setDetectedApplicationsError(errorMessage(error));
          setDetectedApplicationsStatus("failed");
        }
      });

    return () => {
      isCancelled = true;
    };
  }, []);

  function submitQuery() {
    setStatusMessage("");
    setQueryError("");

    const trimmedQuery = query.trim();

    if (!trimmedQuery) {
      setQueryError("Enter a task before searching.");
      return;
    }

    setLastSubmittedQuery(trimmedQuery);
    setMode("recommendationsUnavailable");
  }

  async function handleSyncDetectedApplications() {
    setDetectedApplicationsStatus("syncing");
    setDetectedApplicationsError("");
    setStatusMessage("");

    try {
      const applications = await syncDetectedApplications();
      setDetectedApplications(applications);
      setDetectedApplicationsStatus("ready");
      setStatusMessage(`Synced ${applications.length} detected applications.`);
    } catch (error: unknown) {
      setDetectedApplicationsError(errorMessage(error));
      setDetectedApplicationsStatus("failed");
    }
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

      {/* Persisted detected applications */}
      <DetectedApplicationsPanel
        applications={detectedApplications}
        errorMessage={detectedApplicationsError}
        onSync={handleSyncDetectedApplications}
        status={detectedApplicationsStatus}
      />

      {/* Action feedback */}
      {statusMessage ? (
        <p className="command-palette__status" aria-live="polite">
          {statusMessage}
        </p>
      ) : null}
    </section>
  );
}

/**
 * Compact persisted detected applications view for manual scanner/sync verification.
 */
function DetectedApplicationsPanel({
  applications,
  errorMessage,
  onSync,
  status,
}: {
  applications: PersistedDetectedApplication[];
  errorMessage: string;
  onSync: () => void;
  status: DetectedApplicationsStatus;
}) {
  const isBusy = status === "loading" || status === "syncing";
  const matchedCount = applications.filter(
    (application) => application.catalogApplication !== null,
  ).length;
  const ambiguousCount = applications.filter(
    (application) => application.detectedApplication.matchMethod === "ambiguous",
  ).length;
  const unmatchedCount = applications.filter(
    (application) => application.detectedApplication.matchMethod === "unmatched",
  ).length;

  return (
    <section className="detected-apps" aria-label="Detected applications">
      <header className="detected-apps__header">
        <div>
          <h2>Detected apps</h2>
          <p>
            {applications.length} total · {matchedCount} matched · {ambiguousCount} ambiguous ·{" "}
            {unmatchedCount} unmatched
          </p>
        </div>
        <Button disabled={isBusy} onClick={onSync} size="small" variant="primary">
          {status === "syncing" ? "Scanning..." : "Scan apps"}
        </Button>
      </header>

      {status === "loading" ? (
        <p className="detected-apps__message">Loading persisted apps...</p>
      ) : null}

      {status === "failed" ? (
        <p className="detected-apps__message detected-apps__message--error">
          {errorMessage || "Could not load detected applications."}
        </p>
      ) : null}

      {status !== "loading" && applications.length === 0 ? (
        <p className="detected-apps__message">No persisted detected apps yet.</p>
      ) : null}

      {applications.length > 0 ? (
        <ul className="detected-apps__list">
          {applications.map((application) => (
            <DetectedApplicationRow
              application={application}
              key={application.detectedApplication.id}
            />
          ))}
        </ul>
      ) : null}
    </section>
  );
}

/**
 * One persisted detected application row with match state and basic scanner data.
 */
function DetectedApplicationRow({ application }: { application: PersistedDetectedApplication }) {
  const detectedApplication = application.detectedApplication;
  const catalogApplication = application.catalogApplication;

  return (
    <li className="detected-apps__item">
      <div className="detected-apps__main">
        <div>
          <h3>{detectedApplication.name}</h3>
          <p>{catalogApplication ? `Catalog: ${catalogApplication.name}` : "No catalog match"}</p>
        </div>
        <span
          className={`detected-apps__badge detected-apps__badge--${detectedApplication.matchMethod}`}
        >
          {matchMethodLabel(detectedApplication.matchMethod)}
        </span>
      </div>

      <dl className="detected-apps__meta">
        <div>
          <dt>Platform</dt>
          <dd>{detectedApplication.platform}</dd>
        </div>
        <div>
          <dt>Version</dt>
          <dd>{detectedApplication.version || "Unknown"}</dd>
        </div>
        <div>
          <dt>Identifier</dt>
          <dd>{detectedApplication.identifier || "None"}</dd>
        </div>
        <div>
          <dt>Path</dt>
          <dd>{detectedApplication.path}</dd>
        </div>
      </dl>
    </li>
  );
}

function matchMethodLabel(matchMethod: ApplicationMatchMethod): string {
  if (matchMethod === "identifier") {
    return "Identifier";
  }

  if (matchMethod === "normalizedName") {
    return "Name";
  }

  if (matchMethod === "ambiguous") {
    return "Ambiguous";
  }

  return "Unmatched";
}

function errorMessage(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }

  return error instanceof Error ? error.message : "Unknown error";
}
