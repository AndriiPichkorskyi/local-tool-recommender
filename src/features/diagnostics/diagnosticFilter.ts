/**
 * File overview: Filters detected-application diagnostics by simple application text search.
 */

import type { DetectedApplicationDiagnostic } from "../../types/ipc";

/**
 * Filters already-loaded diagnostic applications without interpreting the text as an intent.
 */
export function filterDiagnosticApplications(
  applications: DetectedApplicationDiagnostic[],
  query: string,
): DetectedApplicationDiagnostic[] {
  const normalizedQuery = query.trim().toLocaleLowerCase();

  if (!normalizedQuery) {
    return applications;
  }

  return applications.filter((application) =>
    searchableDiagnosticFields(application).some((value) =>
      value.toLocaleLowerCase().includes(normalizedQuery),
    ),
  );
}

function searchableDiagnosticFields(application: DetectedApplicationDiagnostic): string[] {
  const detectedApplication = application.detectedApplication;
  const catalogApplication = application.catalogApplication;

  return [
    detectedApplication.name,
    detectedApplication.identifier,
    detectedApplication.path,
    detectedApplication.platform,
    detectedApplication.version,
    detectedApplication.matchMethod,
    catalogApplication?.id,
    catalogApplication?.name,
    ...application.capabilityEvidence.map((evidence) => evidence.capabilityId),
  ].filter((value): value is string => Boolean(value));
}
