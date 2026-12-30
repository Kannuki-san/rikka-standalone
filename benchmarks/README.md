<!-- Written by `cargo rikka bench -- --record`; edit benchmarks/report instead. -->

# Benchmarks

Rikka's libraries measured against the ones other projects use for the same work. Every case that is measured is shown, also where Rikka is slower.

No results are recorded yet.

## Run them yourself

You need Linux and [Nix](https://nixos.org). Everything else, the other engines included, is fetched and built at pinned versions.

```sh
nix develop
cd benchmarks
cargo rikka bench -p layout_bench          # one package
cargo rikka bench -p layout_bench -- list  # only the cases whose name contains a word
cargo rikka bench -- --record              # everything, then rewrite this page and its charts
cargo rikka test                           # check that the engines do the same work
```

Close other programs first, and compare only numbers from the same machine. The suites are in the folders beside this page, and the numbers behind the charts in [results](results).
