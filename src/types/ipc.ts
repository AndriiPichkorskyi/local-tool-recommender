/**
 * File overview: Defines frontend TypeScript types that mirror backend IPC payloads.
 */

export type OsInfo = {
  architecture: string;
  platform: string;
};

export type QueryLanguage = "en" | "uk" | "unknown";

export type IpcErrorKind =
  | "backend"
  | "unsupportedOperation"
  | "notImplemented"
  | "permissionDenied"
  | "discoveryFailed"
  | "launchFailed"
  | "invalidTarget"
  | "unknownCapability";

export type IpcError = {
  kind: IpcErrorKind;
  message: string;
  operation: string | null;
  platform: string | null;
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

export type CapabilityRecord = {
  description: string;
  id: string;
  name: string;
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

export type ScanCacheStatus = "fresh" | "missing" | "stale" | "versionMismatch";

export type ScanCacheDiagnostic = {
  currentScannerVersion: number;
  lastSuccessfulScanAt: string | null;
  platform: string;
  reason: string | null;
  refreshIntervalSeconds: number;
  scannerVersion: number | null;
  status: ScanCacheStatus;
};

export type ScanWarningSummary = {
  inaccessibleLocations: number;
  malformedEntries: number;
  skippedEntries: number;
  stalePaths: number;
  unavailableMetadata: number;
};

export type ScanDiagnostics = {
  applications: DetectedApplicationDiagnostic[];
  applicationsWithCapabilitiesCount: number;
  capabilityAnalysis: CapabilityAnalysisDiagnostic;
  capabilityCatalog: CapabilityCatalogDiagnostic;
  detectedApplicationCount: number;
  deviceAnalysisPhase: DeviceAnalysisPhaseDiagnostic;
  deviceKnowledge: DeviceKnowledgeDiagnostic;
  embeddingIndex: EmbeddingIndexDiagnostic;
  inventoryReconciliation: InventoryReconciliationDiagnostic | null;
  lastScanAt: string | null;
  refreshError: string | null;
  scanCache: ScanCacheDiagnostic;
  scanWarnings: ScanWarningSummary | null;
  systemToolCount: number;
  systemTools: SystemToolDiagnostic[];
};

export type DeviceAnalysisPhaseStatus =
  "idle" | "scanningApplications" | "collectingKnowledge" | "failed";

export type DeviceAnalysisPhaseDiagnostic = {
  phase: DeviceAnalysisPhaseStatus;
  reason: string | null;
  updatedAt: string | null;
};

export type InventoryReconciliationDiagnostic = {
  newCount: number;
  removedCount: number;
  unchangedCount: number;
  updatedCount: number;
};

export type CapabilityCatalogDiagnostic = {
  discovered: number;
  seeded: number;
  total: number;
};

export type DeviceKnowledgeCompleteness = "ready" | "indexing" | "partial";

export type LocalAiEnrichmentStatus =
  "scheduled" | "running" | "ready" | "degraded" | "failed" | "cancelled";

export type DeviceKnowledgeDiagnostic = {
  completeness: DeviceKnowledgeCompleteness;
  enrichmentStatus: LocalAiEnrichmentStatus;
  lastSummary: CapabilityAnalysisSummary | null;
  lastUpdatedAt: string | null;
  reason: string | null;
};

export type CapabilityAnalysisErrorDiagnostic = {
  analyzedAt: string;
  documentationSourceId: string;
  error: string;
};

export type CapabilityAnalysisDiagnostic = {
  errors: CapabilityAnalysisErrorDiagnostic[];
  failed: number;
  latestAnalyzedAt: string | null;
  latestEmbeddingModel: string | null;
  latestExtractionModel: string | null;
  skipped: number;
  sourcesTracked: number;
  succeeded: number;
};

export type EmbeddingIndexDiagnostic = {
  embeddedCapabilities: number;
  embeddingModel: string;
  missingCapabilities: number;
};

export type CapabilityAnalysisSummary = {
  analysisBatches: number;
  capabilitiesCreated: number;
  capabilitiesReused: number;
  cancelled: boolean;
  documentChunkEmbeddingsReused: number;
  documentChunksAnalyzed: number;
  documentChunksEmbedded: number;
  documentChunksIndexed: number;
  documentChunksRemoved: number;
  documentChunksReused: number;
  embeddingModel: string;
  embeddingsWritten: number;
  errors: string[];
  evidenceRecords: number;
  extractionModel: string;
  maxBatchSources: number;
  proposals: number;
  sourcesAnalyzed: number;
  sourcesConsidered: number;
  sourcesFailed: number;
  sourcesSkipped: number;
  sourcesWithoutReadableText: number;
};

export type CandidateLaunchAvailabilityStatus = "unknown";

export type CandidateLaunchAvailability = {
  reason: string;
  status: CandidateLaunchAvailabilityStatus;
};

export type RecommendationCandidate = {
  capabilityId: string;
  catalogApplication: CatalogApplication | null;
  detectedApplication: DetectedApplicationRecord;
  evidence: CapabilityEvidenceRecord[];
  launchAvailability: CandidateLaunchAvailability;
  strongestEvidence: CapabilityEvidenceRecord;
  systemTool: boolean;
};

export type RankingFactorKind =
  | "capabilityEvidence"
  | "evidenceMethodQuality"
  | "corroboratingEvidence"
  | "systemTool"
  | "freeStatus"
  | "localStatus"
  | "installedEligibility"
  | "easeOfUse"
  | "requiredFormat"
  | "launchAvailability";

export type RankingFactor = {
  contribution: number;
  kind: RankingFactorKind;
  source: string;
  value: string;
};

export type RankedRecommendation = {
  candidate: RecommendationCandidate;
  factors: RankingFactor[];
  rankingScore: number;
};

export type ExplanationReasonKind =
  | "capabilityEvidence"
  | "evidenceSource"
  | "corroboratingEvidence"
  | "systemTool"
  | "freeStatus"
  | "localStatus";

export type ExplanationReason = {
  kind: ExplanationReasonKind;
  source: string;
  text: string;
};

export type RecommendationExplanation = {
  language: Exclude<QueryLanguage, "unknown">;
  reasons: ExplanationReason[];
};

export type ExplainedRecommendation = RankedRecommendation & {
  explanation: RecommendationExplanation;
};

export type IntentClassificationStatus = "matched" | "unknown";

export type IntentMatchKind =
  | "exactExample"
  | "phrase"
  | "tokenSet"
  | "exampleOverlap"
  | "localModel"
  | "semanticSimilarity"
  | "semanticShortlistResolver";

export type IntentAlternative = {
  capabilityId: string;
  confidence: number;
};

export type IntentMatch = {
  capabilityId: string;
  kind: IntentMatchKind;
  score: number;
  value: string;
};

export type IntentClassification = {
  alternatives: IntentAlternative[];
  capabilityId: string | null;
  confidence: number;
  matches: IntentMatch[];
  method: string;
  status: IntentClassificationStatus;
};

export type RecommendationPipelineStatus =
  "recommendations" | "unknownIntent" | "noCandidates" | "semanticUnavailable";

export type DocumentationSourceRecord = {
  collectedAt: string;
  detectedApplicationId: string;
  id: string;
  sourceReference: string;
  sourceType: string;
  title: string | null;
};

export type RetrievalChannel = "lexical" | "vectorChunks" | "vectorCapabilities";

/**
 * Document/application-metadata evidence for a query, independent of
 * whether a capability was resolved. See `hybrid_retrieval::DocumentMatch`.
 */
export type DocumentMatch = {
  capabilityId: string | null;
  channels: RetrievalChannel[];
  detectedApplication: DetectedApplicationRecord;
  documentationSource: DocumentationSourceRecord;
  score: number;
  snippet: string;
};

export type RecommendationPipelineResult = {
  candidateCount: number;
  capability: CapabilityRecord | null;
  documentMatches: DocumentMatch[];
  intent: IntentClassification;
  language: QueryLanguage;
  normalizedQuery: string;
  originalQuery: string;
  recommendations: ExplainedRecommendation[];
  rejectionReason: string | null;
  status: RecommendationPipelineStatus;
  tokens: string[];
};

export type EvaluatedLocalModel = {
  displayName: string;
  id: string;
  license: string;
  parameterSize: string;
  provider: string;
  quantization: string;
  recommended: boolean;
  sizeLabel: string;
  sourceUrl: string;
};

export type LocalModelInfo = {
  compatible: boolean;
  digest: string | null;
  evaluated: boolean;
  family: string | null;
  model: string;
  modifiedAt: string | null;
  name: string;
  parameterSize: string | null;
  quantizationLevel: string | null;
  recommended: boolean;
  selected: boolean;
  sizeBytes: number | null;
};

export type LocalModelRuntimeStatus = {
  available: boolean;
  embeddingReady: boolean;
  error: string | null;
  evaluatedModels: EvaluatedLocalModel[];
  models: LocalModelInfo[];
  provider: string;
  ready: boolean;
  recommendedEmbeddingModel: EvaluatedLocalModel;
  recommendedModel: EvaluatedLocalModel;
  selectedModel: string | null;
  version: string | null;
};
