import Button from "../../components/ui/Button";
import { productDeviceKnowledgeStatusPresentation } from "./deviceKnowledgePresentation.js";

type ProductDeviceKnowledgePresentation = ReturnType<
  typeof productDeviceKnowledgeStatusPresentation
>;

type DeviceKnowledgeStatusBarProps = {
  onSetupLocalAi: () => void;
  presentation: ProductDeviceKnowledgePresentation;
};

export default function DeviceKnowledgeStatusBar({
  onSetupLocalAi,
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

      {presentation.showLocalAiSetup ? (
        <Button onClick={onSetupLocalAi} size="small" variant="secondary">
          Set up Local AI
        </Button>
      ) : null}
    </section>
  );
}
