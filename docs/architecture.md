1. System overview

2. Main recommendation pipeline

3. Frontend / backend architecture

4. Platform adapters

5. Application discovery pipeline

6. Metadata collectors

7. Documentation collectors

8. Capability evidence model

9. Intent detection
   - Keyword baseline
   - Lightweight local model
   - fallback

10. Candidate resolution

11. Deterministic ranking

12. SQLite / data model

13. Screen context pipeline

14. Privacy boundaries

15. Current implementation status

```text
                         LOCAL DEVICE
                              │
                  ┌───────────┴───────────┐
                  │                       │
           Platform Adapter       Application Scanner
                  │                       │
                  └──────────┬────────────┘
                             ↓
                   Detected Applications
                             ↓
                    Metadata Collectors
                             ↓
                Documentation Collectors
                             ↓
                    Capability Evidence
                             ↓
                          SQLite
                             │
                             │

User Query → Normalization │
↓ │
Keyword Baseline │
↓ │
Lightweight Local Model │
↓ │
Capability ──────┘
↓
Candidate Resolver
↓
Deterministic Ranking
↓
Explainable Recommendations
↓
Launch / Instruction
```
