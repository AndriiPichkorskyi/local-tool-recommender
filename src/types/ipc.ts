export type OsInfo = {
  architecture: string;
  platform: string;
};

export type CatalogApplication = {
  id: string;
  identifier: string | null;
  isFree: boolean;
  isLocal: boolean;
  isSystem: boolean;
  name: string;
  platform: string;
};

export type ApplicationMatchMethod = "identifier" | "normalizedName" | "ambiguous" | "unmatched";

export type DetectedApplicationRecord = {
  applicationId: string | null;
  detectedAt: string;
  id: string;
  identifier: string | null;
  matchMethod: ApplicationMatchMethod;
  name: string;
  path: string;
  platform: string;
  version: string | null;
};

export type PersistedDetectedApplication = {
  catalogApplication: CatalogApplication | null;
  detectedApplication: DetectedApplicationRecord;
};

export type CapabilityEvidenceRecord = {
  capabilityId: string;
  collectedAt: string;
  confidence: number;
  detectedApplicationId: string;
  evidenceText: string;
  id: string;
  inferenceMethod: string;
  sourceReference: string;
  sourceType: string;
};

export type CatalogMatchStatus = "matched" | "ambiguous" | "unmatched";

export type DetectedApplicationDiagnostic = {
  capabilityEvidence: CapabilityEvidenceRecord[];
  catalogApplication: CatalogApplication | null;
  catalogMatchStatus: CatalogMatchStatus;
  detectedApplication: DetectedApplicationRecord;
};

export type SystemToolDiagnostic = {
  catalogApplicationId: string;
  catalogApplicationName: string;
  detectedApplicationId: string;
  identifier: string | null;
  name: string;
  path: string;
  platform: string;
};

export type ScanDiagnostics = {
  applications: DetectedApplicationDiagnostic[];
  applicationsWithCapabilitiesCount: number;
  detectedApplicationCount: number;
  lastScanAt: string | null;
  systemToolCount: number;
  systemTools: SystemToolDiagnostic[];
};
