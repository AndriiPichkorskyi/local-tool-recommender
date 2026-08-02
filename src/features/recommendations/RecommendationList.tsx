import type { Recommendation } from "../../types/recommendations";
import RecommendationItem from "./RecommendationItem";

type RecommendationListProps = {
  onOpen: (recommendation: Recommendation) => void;
  onShowInstructions: (recommendation: Recommendation) => void;
  recommendations: Recommendation[];
  selectedRecommendationId?: string;
};

/**
 * Renders the top mock recommendations that match the command palette query.
 */
export default function RecommendationList({
  onOpen,
  onShowInstructions,
  recommendations,
  selectedRecommendationId,
}: RecommendationListProps) {
  const visibleRecommendations = recommendations.slice(0, 3);

  return (
    <section aria-label="Recommendations" className="recommendation-list">
      <div className="recommendation-list__header">
        <h2>Recommended tools</h2>
        <span>{visibleRecommendations.length} results</span>
      </div>
      <div className="recommendation-list__items">
        {visibleRecommendations.map((recommendation) => (
          <RecommendationItem
            isSelected={recommendation.id === selectedRecommendationId}
            key={recommendation.id}
            onOpen={onOpen}
            onShowInstructions={onShowInstructions}
            recommendation={recommendation}
          />
        ))}
      </div>
    </section>
  );
}
