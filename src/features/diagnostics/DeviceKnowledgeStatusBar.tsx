/**
 * File overview: Shows compact Device Knowledge status and available enrichment actions.
 */

import Button from "../../components/ui/Button";
import { productDeviceKnowledgeStatusPresentation } from "./deviceKnowledgePresentation.js";

type ProductDeviceKnowledgePresentation = ReturnType<
  typeof productDeviceKnowledgeStatusPresentation
>;

type DeviceKnowledgeStatusBarProps = {
  onContinueAnalysis: () => void;
  onSetupLocalAi: () => void;
  onStopAnalysis: () => void;
  presentation: ProductDeviceKnowledgePresentation;
};

export default function DeviceKnowledgeStatusBar({
  onContinueAnalysis,
  onSetupLocalAi,
  onStopAnalysis,
  presentation,
}: DeviceKnowledgeStatusBarProps) {
  return (
    <section
      aria-live={presentation.shouldPoll ? "polite" : undefined}
      aria-label="Device Knowledge status"
      className={`device-knowledge-status device-knowledge-status--${presentation.tone}`}
    >
      <div className="device-knowledge-status__content">
        <span className="device-knowledge-status__indicator" aria-hidden="true" />
        <div>
          <h2>{presentation.title}</h2>
          <p>{presentation.message}</p>
          {presentation.detail ? <p>{presentation.detail}</p> : null}
        </div>
      </div>

      <div className="device-knowledge-status__actions">
        {presentation.showStopAnalysis ? (
          <Button onClick={onStopAnalysis} size="small" variant="danger">
            Stop
          </Button>
        ) : null}
        {presentation.showContinueAnalysis ? (
          <Button onClick={onContinueAnalysis} size="small" variant="secondary">
            Continue analysis
          </Button>
        ) : null}
        {presentation.showLocalAiSetup ? (
          <Button onClick={onSetupLocalAi} size="small" variant="secondary">
            Set up Local AI
          </Button>
        ) : null}
      </div>
    </section>
  );
}
