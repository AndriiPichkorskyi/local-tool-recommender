import Spinner from "../ui/Spinner";

type LoadingStateProps = {
  description?: string;
  title?: string;
};

/**
 * Shared loading state shown while the mock recommendation flow is in progress.
 */
export default function LoadingState({
  description = "Checking matching local tools.",
  title = "Finding recommendations",
}: LoadingStateProps) {
  return (
    <section aria-live="polite" className="state-panel">
      <Spinner />
      <div>
        <h2>{title}</h2>
        <p>{description}</p>
      </div>
    </section>
  );
}
