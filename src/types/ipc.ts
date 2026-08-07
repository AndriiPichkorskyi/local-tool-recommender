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
