# Coverage exclusions

Files excluded from unit-coverage gates. Every entry needs a reason that fits the rules in
[strategy.md §4](strategy.md#4-what-untestable-means-here). `cargo xtask check-exclusions` fails if this
table and the exclusion regex used by `cargo llvm-cov` disagree. Reviewers reject entries that contain
decision logic.

| Path (glob) | Reason | Added in |
|---|---|---|
| — | No code yet. | — |
