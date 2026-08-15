/**
 * File overview: Renders the recommendation result list and non-success recommendation states.
 */

import type { RecommendationPipelineResult } from "../../types/ipc";
import {
  capabilityDisplayName,
  formatMatchStrength,
  splitRecommendations,
} from "./recommendationPresentation";
import RecommendationItem from "./RecommendationItem";

type RecommendationListProps = {
  result: RecommendationPipelineResult;
};

/**
 * Renders backend-ordered recommendation results from the end-to-end pipeline.
 */
export default function RecommendationList({ result }: RecommendationListProps) {
  const { primary, alternatives } = splitRecommendations(result.recommendations);
  const capabilityId = result.intent.capabilityId ?? primary?.candidate.capabilityId ?? null;

  if (!primary) {
    return null;
  }

  return (
    <section aria-label="Recommendation results" className="recommendation-list">
      <div className="recommendation-list__header">
        <div>
          <p className="command-palette__eyebrow">Recommendation results</p>
          <h2>{capabilityDisplayName(result.capability, capabilityId, result.language)}</h2>
          <p>
            {result.language === "uk" ? "Сила збігу" : "Match strength"}:{" "}
            {formatMatchStrength(result.intent.confidence, result.language)}
            {capabilityId ? <span> · {capabilityId}</span> : null}
          </p>
        </div>
        <span>{result.recommendations.length} local result(s)</span>
      </div>

      <RecommendationItem index={0} isPrimary language={result.language} recommendation={primary} />

      {alternatives.length > 0 ? (
        <div className="recommendation-list__alternatives">
          <h3>Alternatives</h3>
          <div className="recommendation-list__items">
            {alternatives.map((recommendation, index) => (
              <RecommendationItem
                index={index + 1}
                key={recommendation.candidate.detectedApplication.id}
                language={result.language}
                recommendation={recommendation}
              />
            ))}
          </div>
        </div>
      ) : null}
    </section>
  );
}
