# Week 5 To Final Plan Proposal

Date: 2026-08-11.

No Trello export was found in the repository. This is a proposed plan to
reconcile manually in the next conversation, based on the cleaned repository
state.

## Planning Rule

Do not treat this as an immutable contract. It is a discussion handoff. Week 5
should focus on remaining MVP capability/product work, not another architecture
rewrite.

## Week 5

| Proposed card/theme                            | Action   | Notes                                                                                                         |
| ---------------------------------------------- | -------- | ------------------------------------------------------------------------------------------------------------- |
| Verify post-cleanup recommendation regressions | Keep     | Run full deterministic checks and inspect failures before feature work.                                       |
| Minimal launch/instruction design spike        | Simplify | Decide exact schema/API shape before implementing. No arbitrary shell execution.                              |
| Persist safe launch target kind                | Keep     | Needed before enabling recommendation open actions. Keep platform-specific behavior behind `PlatformAdapter`. |
| Show instruction fallback                      | Simplify | Use current IPC/domain model, not removed Week 1 legacy UI/types.                                             |
| Diagnostics polish                             | Postpone | Keep diagnostics visible for development unless demo requirements change.                                     |
| Helper consolidation                           | Postpone | Only do with stable-output fixture tests for evidence IDs/text.                                               |

## Week 6

| Proposed card/theme                 | Action                       | Notes                                                                |
| ----------------------------------- | ---------------------------- | -------------------------------------------------------------------- |
| Minimal explicit application launch | Keep                         | Only after launch target persistence exists. User action required.   |
| Minimal instruction view            | Keep / merge                 | Merge with launch if the same recommendation action surface owns it. |
| Screen OCR                          | Postpone or simplify heavily | Secondary; do not add editor/overlay/background monitoring.          |
| Windows/Linux expansion             | Postpone                     | Basic adapters already exist; do not chase parity.                   |
| Online docs fallback                | Postpone                     | Network-dependent and outside the local-first core.                  |

## Week 7

| Proposed card/theme                    | Action | Notes                                                                                                                      |
| -------------------------------------- | ------ | -------------------------------------------------------------------------------------------------------------------------- |
| `Об’єднати повний end-to-end сценарій` | Keep   | Do not move earlier. Use real query -> intent -> candidate -> ranking -> explanation -> launch/instruction if implemented. |
| Focused scenario regression            | Keep   | Freeze expected result states, not live-device assumptions.                                                                |

## Final Phase

| Proposed card/theme                | Action | Notes                                                                                 |
| ---------------------------------- | ------ | ------------------------------------------------------------------------------------- |
| Final deterministic regression run | Keep   | Include keyword, OOD, noCandidates, semanticUnavailable, dynamic capability, ranking. |
| Final evaluation report            | Keep   | Do not rerun expensive real-model comparisons unless explicitly needed.               |
| Thesis/explanatory-note material   | Keep   | Preserve real architecture evolution and limitations.                                 |
| Screenshots/demo material          | Keep   | Demonstrate implemented behavior only.                                                |
| Broad dependency/library migration | Remove | Not justified for final MVP unless a concrete blocker appears.                        |
| Database rewrite/ORM               | Remove | Not appropriate for the MVP.                                                          |

## Already Implemented Or Cleaned

- Keyword fast path plus semantic fallback: already implemented.
- Candidate Resolver: already implemented.
- Ranking Engine: already implemented.
- Explanation Generator: already implemented and visible.
- Dynamic capability catalog and explicit documentation analysis: implemented.
- Production/evaluation separation: cleanup completed.
- Legacy closed-set classifier production split: cleanup completed.
- Dead frontend legacy instruction/screen surfaces: removed.

## Manual Reconciliation Needed

If actual Trello cards differ from this repository-derived plan, reconcile them
in the next conversation. Prefer `Keep`, `Simplify`, or `Merge` over expanding
scope unless the diploma requirements require it.
