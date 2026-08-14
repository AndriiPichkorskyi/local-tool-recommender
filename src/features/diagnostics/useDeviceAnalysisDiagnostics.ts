import { useCallback, useEffect, useMemo, useState } from "react";
import {
  analyzeDynamicCapabilities,
  ensureDeviceAnalysis,
  forceDeviceAnalysisRescan,
  formatTauriError,
  getScanDiagnostics,
  stopLocalAiEnrichment,
} from "../../services/tauri";
import type { ScanDiagnostics } from "../../types/ipc";
import { productDeviceKnowledgeStatusPresentation } from "./deviceKnowledgePresentation.js";

export type DiagnosticsStatus = "loading" | "ready" | "rescanning" | "analyzing" | "failed";

const ACTIVE_DEVICE_ANALYSIS_POLL_INTERVAL_MS = 750;
const DEVICE_KNOWLEDGE_POLL_INTERVAL_MS = 1_500;

function enrichmentIsActive(diagnostics: ScanDiagnostics | null): boolean {
  return (
    diagnostics?.deviceKnowledge.enrichmentStatus === "scheduled" ||
    diagnostics?.deviceKnowledge.enrichmentStatus === "running"
  );
}

function completedSourceCount(summary: {
  sourcesAnalyzed: number;
  sourcesFailed: number;
  sourcesSkipped: number;
}): number {
  return summary.sourcesAnalyzed + summary.sourcesSkipped + summary.sourcesFailed;
}

function analysisCompletionMessage(summary: {
  cancelled: boolean;
  capabilitiesCreated: number;
  documentChunksIndexed: number;
  evidenceRecords: number;
  sourcesAnalyzed: number;
  sourcesConsidered: number;
  sourcesFailed: number;
  sourcesSkipped: number;
}): string {
  if (summary.cancelled) {
    return `Analysis stopped after ${completedSourceCount(summary)}/${summary.sourcesConsidered} source(s).`;
  }

  return `Analyzed ${summary.sourcesAnalyzed} source(s), reused ${summary.sourcesSkipped}, failed ${summary.sourcesFailed}, indexed ${summary.documentChunksIndexed} chunk(s), created ${summary.capabilitiesCreated}, evidence ${summary.evidenceRecords}.`;
}

export function useDeviceAnalysisDiagnostics() {
  const [diagnostics, setDiagnostics] = useState<ScanDiagnostics | null>(null);
  const [status, setStatus] = useState<DiagnosticsStatus>("loading");
  const [errorMessage, setErrorMessage] = useState("");
  const [analysisMessage, setAnalysisMessage] = useState("");

  const refreshFromDiagnostics = useCallback((nextDiagnostics: ScanDiagnostics) => {
    setDiagnostics(nextDiagnostics);
    if (nextDiagnostics.refreshError) {
      setErrorMessage(nextDiagnostics.refreshError);
      setStatus("failed");
    } else {
      setStatus("ready");
    }
  }, []);

  const load = useCallback(async () => {
    setStatus("loading");
    setErrorMessage("");
    setAnalysisMessage("");

    try {
      const nextDiagnostics = await ensureDeviceAnalysis();
      refreshFromDiagnostics(nextDiagnostics);
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      setStatus("failed");
    }
  }, [refreshFromDiagnostics]);

  useEffect(() => {
    let isCancelled = false;
    let ensureSettled = false;

    const timer = window.setInterval(() => {
      if (ensureSettled) {
        return;
      }

      getScanDiagnostics()
        .then((nextDiagnostics) => {
          if (!isCancelled) {
            setDiagnostics(nextDiagnostics);
          }
        })
        .catch(() => {
          // The initial ensure call owns user-visible startup errors.
        });
    }, ACTIVE_DEVICE_ANALYSIS_POLL_INTERVAL_MS);

    ensureDeviceAnalysis()
      .then((nextDiagnostics) => {
        if (!isCancelled) {
          refreshFromDiagnostics(nextDiagnostics);
        }
      })
      .catch((error: unknown) => {
        if (!isCancelled) {
          setErrorMessage(formatTauriError(error));
          setStatus("failed");
        }
      })
      .finally(() => {
        ensureSettled = true;
        window.clearInterval(timer);
      });

    return () => {
      isCancelled = true;
      window.clearInterval(timer);
    };
  }, [refreshFromDiagnostics]);

  const productPresentation = useMemo(
    () =>
      productDeviceKnowledgeStatusPresentation({
        activityStatus: status,
        diagnostics,
        errorMessage,
        isLoading: status === "loading",
      }),
    [diagnostics, errorMessage, status],
  );

  useEffect(() => {
    if (status === "loading" || !productPresentation.shouldPoll) {
      return;
    }

    let isCancelled = false;
    const timer = window.setInterval(() => {
      getScanDiagnostics()
        .then((nextDiagnostics) => {
          if (isCancelled) {
            return;
          }

          setDiagnostics(nextDiagnostics);
          if (nextDiagnostics.refreshError) {
            setErrorMessage(nextDiagnostics.refreshError);
            setStatus("failed");
          } else if (status !== "rescanning" && status !== "analyzing") {
            setErrorMessage("");
            setStatus("ready");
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
  }, [productPresentation.shouldPoll, status]);

  const rescan = useCallback(async () => {
    if (status === "rescanning" || status === "analyzing") {
      return;
    }

    setStatus("rescanning");
    setErrorMessage("");
    setAnalysisMessage("");

    try {
      const nextDiagnostics = await forceDeviceAnalysisRescan();
      refreshFromDiagnostics(nextDiagnostics);
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      setStatus("failed");
    }
  }, [refreshFromDiagnostics, status]);

  const analyzeDocs = useCallback(async () => {
    if (status === "rescanning" || status === "analyzing" || enrichmentIsActive(diagnostics)) {
      return;
    }

    setStatus("analyzing");
    setErrorMessage("");
    setAnalysisMessage("");

    try {
      const summary = await analyzeDynamicCapabilities(8);
      const nextDiagnostics = await getScanDiagnostics();

      setDiagnostics(nextDiagnostics);
      setAnalysisMessage(analysisCompletionMessage(summary));
      if (nextDiagnostics.refreshError) {
        setErrorMessage(nextDiagnostics.refreshError);
        setStatus("failed");
      } else {
        setStatus("ready");
      }
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      try {
        setDiagnostics(await getScanDiagnostics());
      } catch {
        // Keep the Analyze docs error visible when diagnostics refresh also fails.
      }
      setStatus("failed");
    }
  }, [diagnostics, status]);

  const stopAnalysis = useCallback(async () => {
    if (status !== "analyzing" && !enrichmentIsActive(diagnostics)) {
      return;
    }

    setErrorMessage("");
    setAnalysisMessage("Stopping analysis...");

    try {
      const nextDiagnostics = await stopLocalAiEnrichment();

      setDiagnostics(nextDiagnostics);
      if (nextDiagnostics.refreshError) {
        setErrorMessage(nextDiagnostics.refreshError);
        setStatus("failed");
      } else if (status !== "analyzing") {
        setStatus("ready");
      }
    } catch (error: unknown) {
      setErrorMessage(formatTauriError(error));
      setStatus("failed");
    }
  }, [diagnostics, status]);

  return {
    analysisMessage,
    analyzeDocs,
    diagnostics,
    errorMessage,
    load,
    productPresentation,
    rescan,
    status,
    stopAnalysis,
  };
}
