# Published benchmarks

This workspace compares Rikka with other projects' libraries and publishes the results. It has its own lock file, so the comparators never reach the product.

| Task, run in `benchmarks/` | Command |
|---|---|
| Test | `cargo rikka test` |
| Run a comparison | `cargo rikka bench -p <package> [<bench>] [-- <case>]` |
| Measure everything and rewrite the published files | `cargo rikka bench -- --record` |
| Only redraw the published files | `cargo rikka run render-results` |

- Suites run through `bench_report::Suite`, and a test of each suite proves that the engines do the same work.
- Every measured case is published in `report/src/pages/`, also where Rikka loses. A case that is not published is not measured.
- Record on an idle machine, and commit `README.md`, `charts/` and `results/` together.
- `bench-native` compiles the C and C++ comparators from the archives their packages pin.
