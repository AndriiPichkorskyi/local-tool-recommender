/**
 * File overview: Renders one explainable recommendation with launch availability and reasons.
 */

import Button from "../../components/ui/Button";
import type { ExplainedRecommendation, QueryLanguage } from "../../types/ipc";
import {
  actionAvailability,
  availabilityBadges,
  capabilityLabel,
  visibleExplanationReasons,
} from "./recommendationPresentation";

type RecommendationItemProps = {
  index: number;
  isPrimary?: boolean;
  language: QueryLanguage;
  recommendation: ExplainedRecommendation;
};

/**
 * Displays one backend-ranked recommendation without adding frontend recommendation logic.
 */
export default function RecommendationItem({
  index,
  isPrimary = false,
  language,
  recommendation,
}: RecommendationItemProps) {
  const detectedApplication = recommendation.candidate.detectedApplication;
  const action = actionAvailability(recommendation);
  const reasons = visibleExplanationReasons(recommendation);

  return (
    <article className={`recommendation-item ${isPrimary ? "recommendation-item--selected" : ""}`}>
      <div className="recommendation-item__rank" aria-hidden="true">
        {isPrimary ? "Top" : `#${index + 1}`}
      </div>
      <div className="recommendation-item__content">
        <div className="recommendation-item__header">
          <div>
            <p className="recommendation-item__label">
              {isPrimary ? "Recommended" : "Alternative"}
            </p>
            <h3>{detectedApplication.name}</h3>
            <p>{capabilityLabel(recommendation.candidate.capabilityId, language)}</p>
          </div>
          <div className="recommendation-item__actions">
            <Button
              aria-label={`${action.label} for ${detectedApplication.name}`}
              disabled={action.disabled}
              size="small"
              variant="secondary"
            >
              {action.label}
            </Button>
          </div>
        </div>

        <dl className="recommendation-item__score">
          <div>
            <dt>Ranking score</dt>
            <dd>{recommendation.rankingScore.toFixed(1)}</dd>
          </div>
          <div>
            <dt>Action</dt>
            <dd>{action.reason}</dd>
          </div>
        </dl>

        <ul className="recommendation-item__reasons" aria-label="Recommendation reasons">
          {reasons.map((reason) => (
            <li key={`${reason.kind}-${reason.text}`}>{reason.text}</li>
          ))}
        </ul>

        <ul className="recommendation-item__badges" aria-label="Tool availability">
          {availabilityBadges(recommendation).map((badge) => (
            <li key={badge}>{badge}</li>
          ))}
        </ul>
      </div>
    </article>
  );
}
