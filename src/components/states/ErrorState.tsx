import Button from "../ui/Button";

type ErrorStateProps = {
  description?: string;
  onRetry?: () => void;
  retryLabel?: string;
  title?: string;
};

/**
 * Shared error state for testing failure UI without backend integration.
 */
export default function ErrorState({
  description = "The UI caught a mock failure state.",
  onRetry,
  retryLabel = "Try again",
  title = "Something went wrong",
}: ErrorStateProps) {
  return (
    <section className="state-panel state-panel--error" role="alert">
      <div className="state-panel__marker" aria-hidden="true">
        !
      </div>
      <div>
        <h2>{title}</h2>
        <p>{description}</p>
        {onRetry ? (
          <div className="state-panel__action">
            <Button onClick={onRetry} variant="primary">
              {retryLabel}
            </Button>
          </div>
        ) : null}
      </div>
    </section>
  );
}
