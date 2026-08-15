/**
 * File overview: Renders reusable empty-state messaging for panels without content.
 */

import type { ReactNode } from "react";

type EmptyStateProps = {
  action?: ReactNode;
  description?: string;
  title?: string;
};

/**
 * Shared quiet state for idle placeholders and no-result messages.
 */
export default function EmptyState({
  action,
  description = "Try another task.",
  title = "No recommendations yet",
}: EmptyStateProps) {
  return (
    <section className="state-panel state-panel--quiet">
      <div className="state-panel__marker" aria-hidden="true">
        ?
      </div>
      <div>
        <h2>{title}</h2>
        <p>{description}</p>
        {action ? <div className="state-panel__action">{action}</div> : null}
      </div>
    </section>
  );
}
