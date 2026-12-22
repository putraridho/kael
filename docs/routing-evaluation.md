# Routing evaluation

The embedded hashed unigram/bigram classifier was trained offline on the saved Jev task
labels (2,026 Lunagraph rows plus 286 untruncated Jev-judged turns from `audit.jsonl`,
2,312 source rows total). Connected IDs and normalized prompts are grouped before a
deterministic split, excluding 4 conflicting rows and 12 duplicate rows: 1,814 training
rows, 256 validation rows and 226 test rows. No test rows train the weights. Training
duration is selected from 10, 30, 60 and 100 epochs by validation agreement; 30 epochs
won. The weights contain no raw prompts. The artifact SHA-256 is
`bcd8769955ca1561c230173a6c48534b7eda833603d8e0ae918fb65ccfc74889`.

| Policy | Validation route-group agreement | Test route-group agreement | Test light precision |
|---|---:|---:|---:|
| Previous rules with security override | 147/256 (57.4%) | 121/226 (53.5%) | 50/56 (89.3%) |
| Raw classifier with security override | 178/256 (69.5%) | 152/226 (67.3%) | 95/130 (73.1%) |
| Shipped conservative policy | 154/256 (60.2%) | 123/226 (54.4%) | 50/56 (89.3%) |

The shipped policy accepts confident classifier predictions but does not widen light routes
beyond the structural rules. Scores are uncalibrated; thresholds require both score >= 0.8
and margin >= 0.5. This modest held-out improvement is agreement with Jev, not evidence of
better answers or a measured token saving. Related prompts that have different IDs and
wording may still be correlated; a fresh project-level holdout is needed before broader
light routing. Strong security keywords stay authoritative. Docs and current-information
classes are too small in this dataset to claim useful learned accuracy.

Reproduce locally, without provider calls or printing prompts:

```bash
cargo xtask local-classifier <directory-of-labeled-jsonl> /tmp/kael-classifier.bin
cargo xtask local-classifier security-report <lunagraph-data-root> /tmp/security-report.md
```

The training command writes a candidate artifact for review; it does not replace the
embedded weights automatically. Simple-edit network bypass additionally requires a score
>= 0.98, margin >= 0.95, a matching structural edit cue and no security or correction cue.
The Sonnet-at-high-effort cache deferral remains an experiment, not a graded replacement
for Opus. `KAEL_UPGRADE_WAITS=off` restores immediate upgrades.

The interrupted session also left a small successful Claude cache experiment: the resumed
Sonnet session read 63,853 cached tokens at low, high and medium effort; the high and medium
runs wrote zero new cache tokens, and the saved low run wrote 23. The responses reported zero
thinking tokens. This supports cache reuse for that simple resumed conversation, not a
general cache guarantee or an answer-quality comparison across effort levels or CLIs.

## Historical security answer grades

Re-evaluated from the saved Lunagraph Sonnet answers and original Opus grades. No new answer generation or grading calls were made. These historical model grades are not independent human judgments or a test of Sonnet at high effort. Categories describe prompts, not an authority to remove the security override.

| Set | Graded | Sonnet correct | Partial | Wrong | Miss corrected by Opus |
|---|---:|---:|---:|---:|---:|
| Other category, strong keyword | 10 | 9 | 1 | 0 | 1 |
| Security category, no strong keyword | 158 | 149 | 8 | 1 | 9 |
| Security category, strong keyword | 32 | 31 | 0 | 1 | 1 |

The strong-keyword guard stays enabled. A non-security category with a strong keyword is a candidate false positive, not proof that a lower model is safe. Relaxing the guard requires a separate graded comparison that includes security misses and adversarial or misleading wording.
