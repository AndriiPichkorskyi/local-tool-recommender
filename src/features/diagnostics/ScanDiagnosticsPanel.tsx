import { useEffect, useMemo, useState } from "react";
import EmptyState from "../../components/states/EmptyState";
import ErrorState from "../../components/states/ErrorState";
import LoadingState from "../../components/states/LoadingState";
import Button from "../../components/ui/Button";
import Input from "../../components/ui/Input";
import {
  analyzeDynamicCapabilities,
  ensureDeviceAnalysis,
  forceDeviceAnalysisRescan,
  formatTauriError,
  getScanDiagnostics,
} from "../../services/tauri";
import type {
  CapabilityEvidenceRecord,
  CatalogMatchStatus,
  DetectedApplicationDiagnostic,
  ScanDiagnostics,
} from "../../types/ipc";
import { deviceKnowledgeStatusPresentation } from "./deviceKnowledgePresentation.js";
import { filterDiagnosticApplications } from "./diagnosticFilter";

type DiagnosticsStatus = "loading" | "ready" | "rescanning" | "analyzing" | "failed";
const DEVICE_KNOWLEDGE_POLL_INTERVAL_MS = 1_500;

/**
 * Compact diagnostic view for real persisted device-analysis results.
 */
export default function ScanDiagnosticsPanel() {
  const [diagnostics, setDiagnostics] = useState<ScanDiagnostics | null>(null);
  const [filterQuery, setFilterQuery] = useState("");
  const [status, setStatus] = useState<DiagnosticsStatus>("loading");
  const [errorMessage, setErrorMessage] = useState("");
  const [analysisMessage, setAnalysisMessage] = useState("");

  useEffect(() => {
    let isCancelled = false;

    ensureDiagnostics()
      .then((nextDiagnostics) => {
        if (!isCancelled) {
          setDiagnostics(nextDiagnostics);
          if (nextDiagnostics.refreshError) {
            setErrorMessage(nextDiagnostics.refreshError);
            setStatus("failed");
          } else {
            setStatus("ready");
          }
        }
      })
      .catch((error: unknown) => {
        if (!isCancelled) {
          setErrorMessage(formatTauriError(error));
          setStatus("failed");
        }
      });

    return () => {
      isCancelled = true;
    };
  }, []);

  const knowledgePresentation = useMemo(
    () => (diagnostics ? deviceKnowledgeStatusPresentation(diagnostics.deviceKnowledge) : null),
    [diagnostics],
  );

  useEffect(() => {
    if (!knowledgePresentation?.shouldPoll) {
      return;
    }

    let isCancelled = false;
    const timer = window.setInterval(() => {
      getScanDiagnostics()
        .then((nextDiagnostics) => {
          if (!isCancelled) {
            setDiagnostics(nextDiagnostics);
            if (nextDiagnostics.refreshError) {
              setErrorMessage(nextDiagnostics.refreshError);
              setStatus("failed");
            } else if (status !== "rescanning" && status !== "analyzing") {
              setStatus("ready");
            }
          }
        })
        .catch((error: unknown) => {
          if (!isCancelled) {
            setErrorMessage(formatTauriError(error));
            setStatus("failed");
          }
        });
    }, DEVICE_KNOWLEDGE_POLL_INTERVAL_MS);

    return () => {
      isCancelled = true;
      window.clearInterval(timer);
    };
  }, [knowledgePresentation?.shouldPoll, status]);

  const filteredApplications = useMemo(
    () => (diagnostics ? filterDiagnosticApplications(diagnostics.applications, filterQuery) : []),
    [diagnostics, filterQuery],
  );
  const isRescanning = status === "rescanning";
  const isAnalyzing = status === "analyzing";

  async function handleRescan() {
    if (isRescanning || isAnalyzing) {
      return;
    }

    setStatus("rescanning");
    setErrorMessage("");

    try {
      const nextDiagnostics = await forceDeviceAnalysisRescan();

      setDiagnostics(nextDiagnostics);
      if (nextDiagnostics.refreshError) {
        setErrorMessage(nextDiagnostics.refreshError);
        setStatus("failed");
      } else {
        setStatus("ready");
      }
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      setStatus("failed");
    }
  }

  async function handleCapabilityAnalysis() {
    if (isRescanning || isAnalyzing) {
      return;
    }

    setStatus("analyzing");
    setErrorMessage("");
    setAnalysisMessage("");

    try {
      const summary = await analyzeDynamicCapabilities(8);
      const nextDiagnostics = await getScanDiagnostics();

      setDiagnostics(nextDiagnostics);
      setAnalysisMessage(
        `Analyzed ${summary.sourcesAnalyzed} source(s), reused ${summary.capabilitiesReused}, created ${summary.capabilitiesCreated}, evidence ${summary.evidenceRecords}.`,
      );
      setStatus(nextDiagnostics.refreshError ? "failed" : "ready");
      if (nextDiagnostics.refreshError) {
        setErrorMessage(nextDiagnostics.refreshError);
      }
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      try {
        setDiagnostics(await getScanDiagnostics());
      } catch {
        // Keep the original Analyze docs error visible when diagnostics refresh also fails.
      }
      setStatus("failed");
    }
  }

  if (status === "loading") {
    return (
      <section className="scan-diagnostics" aria-label="Device analysis">
        <LoadingState
          description="Reading persisted scan results from SQLite."
          title="Loading device analysis"
        />
      </section>
    );
  }

  if (status === "failed" && !diagnostics) {
    return (
      <section className="scan-diagnostics" aria-label="Device analysis">
        <ErrorState
          description={errorMessage || "Could not read persisted scan diagnostics."}
          onRetry={() => {
            setStatus("loading");
            setErrorMessage("");
            loadDiagnostics()
              .then((nextDiagnostics) => {
                setDiagnostics(nextDiagnostics);
                if (nextDiagnostics.refreshError) {
                  setErrorMessage(nextDiagnostics.refreshError);
                  setStatus("failed");
                } else {
                  setStatus("ready");
                }
              })
              .catch((error: unknown) => {
                setErrorMessage(formatTauriError(error));
                setStatus("failed");
              });
          }}
          title="Device analysis unavailable"
        />
      </section>
    );
  }

  if (!diagnostics) {
    return null;
  }

  if (diagnostics.detectedApplicationCount === 0) {
    return (
      <section className="scan-diagnostics" aria-label="Device analysis">
        <EmptyState
          action={
            <Button isLoading={isRescanning} onClick={handleRescan} variant="primary">
              Scan device
            </Button>
          }
          description="No persisted device scan results are available yet."
          title="No device scan results yet"
        />
        {knowledgePresentation ? (
          <DeviceKnowledgeStatusSummary presentation={knowledgePresentation} />
        ) : null}
        {status === "failed" ? (
          <p className="scan-diagnostics__error" role="alert">
            {errorMessage || "Scan failed."}
          </p>
        ) : null}
      </section>
    );
  }

  return (
    <section className="scan-diagnostics" aria-label="Device analysis">
      <header className="scan-diagnostics__header">
        <div>
          <p className="command-palette__eyebrow">Diagnostic view</p>
          <h2>Device analysis</h2>
          <p>Real persisted scan results from SQLite.</p>
        </div>
        <div className="scan-diagnostics__header-actions">
          <Button
            disabled={isAnalyzing}
            isLoading={isRescanning}
            onClick={handleRescan}
            size="small"
            variant="primary"
          >
            Rescan
          </Button>
          <Button
            disabled={isRescanning}
            isLoading={isAnalyzing}
            onClick={handleCapabilityAnalysis}
            size="small"
            variant="secondary"
          >
            Analyze docs
          </Button>
        </div>
      </header>

      {status === "failed" ? (
        <p className="scan-diagnostics__error" role="alert">
          {errorMessage || "Rescan failed. Showing the last loaded diagnostics."}
        </p>
      ) : null}
      {analysisMessage ? (
        <p className="scan-diagnostics__cache-note" aria-live="polite">
          {analysisMessage}
        </p>
      ) : null}
      {knowledgePresentation ? (
        <DeviceKnowledgeStatusSummary presentation={knowledgePresentation} />
      ) : null}

      <dl className="scan-diagnostics__stats">
        <DiagnosticStat label="Last scan" value={formatScanTimestamp(diagnostics.lastScanAt)} />
        <DiagnosticStat label="Cache" value={cacheStatusLabel(diagnostics.scanCache.status)} />
        <DiagnosticStat
          label="Device Knowledge"
          value={knowledgePresentation?.label ?? "Unknown"}
        />
        <DiagnosticStat
          label="Detected applications"
          value={diagnostics.detectedApplicationCount.toString()}
        />
        <DiagnosticStat
          label="Inventory"
          value={formatInventoryReconciliation(diagnostics.inventoryReconciliation)}
        />
        <DiagnosticStat label="Known system tools" value={diagnostics.systemToolCount.toString()} />
        <DiagnosticStat
          label="With capabilities"
          value={diagnostics.applicationsWithCapabilitiesCount.toString()}
        />
        <DiagnosticStat
          label="Capabilities"
          value={`${diagnostics.capabilityCatalog.total} (${diagnostics.capabilityCatalog.discovered} discovered)`}
        />
        <DiagnosticStat
          label="Embeddings"
          value={`${diagnostics.embeddingIndex.embeddedCapabilities}/${diagnostics.capabilityCatalog.total}`}
        />
        <DiagnosticStat
          label="AI analysis"
          value={`${diagnostics.capabilityAnalysis.succeeded} ok, ${diagnostics.capabilityAnalysis.failed} failed`}
        />
        <DiagnosticStat label="Scan issues" value={formatScanWarnings(diagnostics.scanWarnings)} />
      </dl>
      <p className="scan-diagnostics__cache-note">
        Scanner v{diagnostics.scanCache.currentScannerVersion} · refresh every{" "}
        {formatRefreshInterval(diagnostics.scanCache.refreshIntervalSeconds)} · embedding{" "}
        {diagnostics.embeddingIndex.embeddingModel}
      </p>

      <SystemToolsSummary systemTools={diagnostics.systemTools} />

      <div className="scan-diagnostics__filter">
        <Input
          id="diagnostic-application-filter"
          label="Diagnostic filter"
          onChange={(event) => setFilterQuery(event.currentTarget.value)}
          placeholder="Search detected applications..."
          value={filterQuery}
        />
        <p aria-live="polite">
          {filterQuery.trim()
            ? `${filteredApplications.length} of ${diagnostics.detectedApplicationCount} applications`
            : `${diagnostics.detectedApplicationCount} applications`}
        </p>
      </div>

      {filteredApplications.length === 0 ? (
        <p className="scan-diagnostics__empty-filter">
          No detected applications match this filter.
        </p>
      ) : (
        <ul className="scan-diagnostics__list">
          {filteredApplications.map((application) => (
            <DiagnosticApplicationRow
              application={application}
              key={application.detectedApplication.id}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

async function ensureDiagnostics(): Promise<ScanDiagnostics> {
  return ensureDeviceAnalysis();
}

async function loadDiagnostics(): Promise<ScanDiagnostics> {
  return ensureDiagnostics();
}

function DeviceKnowledgeStatusSummary({
  presentation,
}: {
  presentation: ReturnType<typeof deviceKnowledgeStatusPresentation>;
}) {
  return (
    <div
      className={`scan-diagnostics__knowledge-status scan-diagnostics__knowledge-status--${presentation.tone}`}
      aria-live={presentation.shouldPoll ? "polite" : undefined}
    >
      <div>
        <span>Device Knowledge</span>
        <strong>{presentation.label}</strong>
      </div>
      <p>{presentation.description}</p>
      {presentation.detail ? <p>{presentation.detail}</p> : null}
    </div>
  );
}

function DiagnosticStat({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  );
}

function SystemToolsSummary({ systemTools }: { systemTools: ScanDiagnostics["systemTools"] }) {
  const visibleTools = systemTools.slice(0, 6);
  const hiddenToolsCount = systemTools.length - visibleTools.length;

  if (systemTools.length === 0) {
    return (
      <p className="scan-diagnostics__system-tools">
        Known system tools: none detected from catalog matches.
      </p>
    );
  }

  return (
    <div className="scan-diagnostics__system-tools">
      <span>Known system tools</span>
      <ul>
        {visibleTools.map((tool) => (
          <li key={tool.detectedApplicationId}>{tool.catalogApplicationName}</li>
        ))}
        {hiddenToolsCount > 0 ? <li>{hiddenToolsCount} more</li> : null}
      </ul>
    </div>
  );
}

function DiagnosticApplicationRow({ application }: { application: DetectedApplicationDiagnostic }) {
  const detectedApplication = application.detectedApplication;
  const catalogApplication = application.catalogApplication;

  return (
    <li className="scan-diagnostics__item">
      <div className="scan-diagnostics__item-main">
        <div>
          <h3>{detectedApplication.name}</h3>
          <p>
            {catalogApplication
              ? `Catalog: matched - ${catalogApplication.name}`
              : catalogLabel(application.catalogMatchStatus)}
          </p>
        </div>
        <span
          className={`scan-diagnostics__badge scan-diagnostics__badge--${application.catalogMatchStatus}`}
        >
          {catalogStatusLabel(application.catalogMatchStatus)}
        </span>
      </div>

      <dl className="scan-diagnostics__meta">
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
          <dt>Last seen</dt>
          <dd>{formatScanTimestamp(detectedApplication.detectedAt)}</dd>
        </div>
        <div className="scan-diagnostics__path">
          <dt>Path</dt>
          <dd>{detectedApplication.path}</dd>
        </div>
      </dl>

      <CapabilityEvidenceList evidence={application.capabilityEvidence} />
    </li>
  );
}

function CapabilityEvidenceList({ evidence }: { evidence: CapabilityEvidenceRecord[] }) {
  if (evidence.length === 0) {
    return <p className="scan-diagnostics__capabilities-empty">Capabilities: none detected</p>;
  }

  return (
    <div className="scan-diagnostics__capabilities">
      <span>Capabilities</span>
      <ul>
        {evidence.map((evidenceRecord) => (
          <li key={evidenceRecord.id}>
            <strong>{evidenceRecord.capabilityId}</strong>
            <span>
              {evidenceRecord.inferenceMethod} · {formatConfidence(evidenceRecord.confidence)}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function catalogLabel(status: CatalogMatchStatus): string {
  if (status === "ambiguous") {
    return "Catalog: ambiguous match";
  }

  return "Catalog: unmatched";
}

function catalogStatusLabel(status: CatalogMatchStatus): string {
  if (status === "matched") {
    return "Matched";
  }

  if (status === "ambiguous") {
    return "Ambiguous";
  }

  return "Unmatched";
}

function cacheStatusLabel(status: ScanDiagnostics["scanCache"]["status"]): string {
  if (status === "fresh") {
    return "Fresh";
  }

  if (status === "stale") {
    return "Stale";
  }

  if (status === "versionMismatch") {
    return "Version mismatch";
  }

  return "Missing";
}

function formatRefreshInterval(seconds: number): string {
  const hours = seconds / 3600;

  if (Number.isInteger(hours) && hours >= 1) {
    return `${hours}h`;
  }

  return `${seconds}s`;
}

function formatScanWarnings(warnings: ScanDiagnostics["scanWarnings"]): string {
  if (!warnings) {
    return "Cached";
  }

  const total =
    warnings.inaccessibleLocations +
    warnings.skippedEntries +
    warnings.malformedEntries +
    warnings.unavailableMetadata +
    warnings.stalePaths;

  return total === 0 ? "None" : total.toString();
}

function formatInventoryReconciliation(
  reconciliation: ScanDiagnostics["inventoryReconciliation"],
): string {
  if (!reconciliation) {
    return "Cached";
  }

  return `${reconciliation.unchangedCount} same, ${reconciliation.newCount} new, ${reconciliation.updatedCount} updated, ${reconciliation.removedCount} removed`;
}

function formatConfidence(confidence: number): string {
  return `${Math.round(confidence * 100)}%`;
}

function formatScanTimestamp(value: string | null): string {
  if (!value) {
    return "Never";
  }

  const date = new Date(`${value.replace(" ", "T")}Z`);

  if (Number.isNaN(date.getTime())) {
    return value;
  }

  return new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(date);
}
