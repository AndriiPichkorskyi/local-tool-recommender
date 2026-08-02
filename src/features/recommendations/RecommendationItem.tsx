import type { Recommendation } from "../../types/recommendations";
import Button from "../../components/ui/Button";

type RecommendationItemProps = {
  isSelected?: boolean;
  onOpen: (recommendation: Recommendation) => void;
  onShowInstructions: (recommendation: Recommendation) => void;
  recommendation: Recommendation;
};

/**
 * Formats the mock ranking score as a compact confidence percentage.
 */
function formatScore(score: number) {
  return `${Math.round(score * 100)}%`;
}

/**
 * Displays one explainable local tool recommendation with metadata and actions.
 */
export default function RecommendationItem({
  isSelected = false,
  onOpen,
  onShowInstructions,
  recommendation,
}: RecommendationItemProps) {
  const { application } = recommendation;
  const badges = [
    application.installed ? "Installed" : "Not installed",
    application.local ? "Local" : "Online",
    application.free ? "Free" : "Paid",
    application.systemTool ? "System tool" : null,
  ].filter(Boolean);

  return (
    <article
      className={`recommendation-item ${
        isSelected ? "recommendation-item--selected" : ""
      }`}
    >
      <div className="recommendation-item__rank" aria-hidden="true">
        {formatScore(recommendation.score)}
      </div>
      <div className="recommendation-item__content">
        <div className="recommendation-item__header">
          <div>
            <h3>{application.name}</h3>
            <p>{recommendation.capability}</p>
          </div>
          <div className="recommendation-item__actions">
            <Button
              aria-label={`Open ${application.name}`}
              onClick={() => onOpen(recommendation)}
              size="small"
              variant="secondary"
            >
              Open
            </Button>
            <Button
              aria-label={`Show instructions for ${application.name}`}
              onClick={() => onShowInstructions(recommendation)}
              size="small"
              variant="primary"
            >
              Instructions
            </Button>
          </div>
        </div>
        <p className="recommendation-item__explanation">
          {recommendation.explanation}
        </p>
        <ul className="recommendation-item__badges" aria-label="Tool metadata">
          {badges.map((badge) => (
            <li key={badge}>{badge}</li>
          ))}
        </ul>
      </div>
    </article>
  );
}
