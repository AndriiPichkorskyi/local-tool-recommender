/**
 * File overview: Renders document/application-metadata evidence found by hybrid retrieval when no capability matched.
 */

import type { DocumentMatch, QueryLanguage } from "../../types/ipc";

type DocumentMatchesListProps = {
  language: QueryLanguage;
  matches: DocumentMatch[];
};

/**
 * Compact list of applications with matching document or metadata text,
 * shown alongside unknown-intent / semantic-unavailable states so a query
 * with no matching capability (e.g. `мікрофон`) can still surface something.
 */
export default function DocumentMatchesList({ language, matches }: DocumentMatchesListProps) {
  if (matches.length === 0) {
    return null;
  }

  const isUkrainian = language === "uk";

  return (
    <div className="document-matches">
      <p className="document-matches__heading">
        {isUkrainian ? "Можливо пов'язані застосунки" : "Possibly related applications"}
      </p>
      <ul className="document-matches__list">
        {matches.map((match) => (
          <li
            className="document-matches__item"
            key={`${match.detectedApplication.id}-${match.documentationSource.id}`}
          >
            <p className="document-matches__app">{match.detectedApplication.name}</p>
            <p className="document-matches__snippet">{match.snippet}</p>
          </li>
        ))}
      </ul>
    </div>
  );
}
