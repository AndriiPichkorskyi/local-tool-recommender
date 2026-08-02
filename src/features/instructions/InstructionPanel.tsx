import type { Recommendation } from "../../types/recommendations";
import Button from "../../components/ui/Button";

type InstructionPanelProps = {
  onBack: () => void;
  onOpen: (recommendation: Recommendation) => void;
  recommendation: Recommendation;
};

/**
 * Shows short task instructions for the selected recommendation.
 */
export default function InstructionPanel({
  onBack,
  onOpen,
  recommendation,
}: InstructionPanelProps) {
  return (
    <section className="instruction-panel">
      <div className="instruction-panel__header">
        <div>
          <span className="instruction-panel__eyebrow">Short instruction</span>
          <h2>{recommendation.application.name}</h2>
        </div>
        <Button onClick={onBack} size="small" variant="ghost">
          Back
        </Button>
      </div>
      <ol className="instruction-panel__steps">
        {recommendation.instructionSteps.map((step) => (
          <li key={step}>{step}</li>
        ))}
      </ol>
      <div className="instruction-panel__footer">
        <p>{recommendation.explanation}</p>
        <Button onClick={() => onOpen(recommendation)} variant="primary">
          Open
        </Button>
      </div>
    </section>
  );
}
