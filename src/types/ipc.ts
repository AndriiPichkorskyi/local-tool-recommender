import type { Recommendation, ToolApplication } from "./recommendations";

export type OsInfo = {
  architecture: string;
  platform: string;
};

export type LaunchTarget =
  { kind: "applicationPath"; value: string } | { kind: "systemToolId"; value: string };

export type DiscoveredApplication = {
  catalogApplicationId: string | null;
  identifier: string | null;
  launchTarget: LaunchTarget;
  name: string;
  path: string;
  platform: string;
  version: string | null;
};

export type CatalogApplication = {
  id: string;
  isFree: boolean;
  isLocal: boolean;
  isSystem: boolean;
  name: string;
  platform: string;
};

export type ApplicationMatchMethod = "identifier" | "normalizedName" | "ambiguous" | "unmatched";

export type DetectedApplicationMatch = {
  catalogApplication: CatalogApplication | null;
  discoveredApplication: DiscoveredApplication;
  matchMethod: ApplicationMatchMethod;
};

export type MockApplication = ToolApplication;

export type MockRecommendation = Recommendation;

export type TestRecommendation = Recommendation;
