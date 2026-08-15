/**
 * File overview: Renders reusable loading feedback with a spinner and label.
 */

import Spinner from "../ui/Spinner";

type LoadingStateProps = {
  description?: string;
  title?: string;
};

/**
 * Shared loading state shown while an asynchronous flow is in progress.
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
