# Rikka

A Linux operating system, built on NixOS around its own Wayland compositor. It runs nowhere else; only the apps in `apps/general/` also run on Windows.

## Commands

`cargo rikka` takes the place of plain `cargo build`, `check`, `test` and `run`, which are not used here.

| Task | Command |
|---|---|
| Compile | `cargo rikka build -p <package>` |
| Check format, lints, layers and unused dependencies | `cargo rikka check [-p <package>]` |
| Check what `apps/general/` reaches for Windows | `cargo rikka check --windows` |
| Test | `cargo rikka test -p <package> [<test>]` |
| Format | `cargo rikka fmt` |
| Run a program | `cargo rikka run <program> [-- <arguments>]` |
| Run the compositor and shell in a window | `cargo xtask compositor` |
| Run an app as a dev instance | `cargo xtask app <program>` |
| Press random keys and buttons in a sandboxed program or desktop | `cargo xtask monkey [<program>]` |
| Benchmark a crate | `cargo rikka bench -p <package> [<bench>]` |
| Check the websites, in `website/` | `npm run check` |

- While editing, run only the narrowest command: build the crate you change and test the behaviour at hand.
- When done, run `cargo rikka fmt`, `cargo rikka check` and `cargo rikka test` once. Add `cargo rikka test --large -p` for touched packages with `large` tests, and `cargo rikka doc -p` for public crates whose API changed.
- After changing `tools/cargo-rikka` or the toolchain, also run `cargo rikka conform`.
- `cargo xtask release` is the only way to make a version.

## Build

- With a `BUILDBUDDY_API_KEY` in the environment or `.env`, builds run remotely on BuildBuddy. Never edit `.env` or empty the key on your own initiative. When BuildBuddy fails, stop and report; never fall back to a local build.
- Changing `nix/`, the flake, the toolchain or the locked `libspa-sys` and `pipewire-sys` may change the images remote builds run in: push and wait for `rbe-image.yml` before building remotely. Run `nix flake check --no-build` after shell or flake changes.
- Keep the core image lean: paths that only running programs need go in the `programs` bundle or `shipped` of `nix/build.nix`.
- Builds and tests are sandboxed and see only their own package, its dependencies and the `inputs` declared in `[package.metadata.rikka]`. Declare there any file outside the package that its sources read.
- Built code never names a Nix store path: programs find shipped files through `rikka-shipped`.
- Development builds compile with Cranelift. A crate that Cranelift cannot compile, that catches panics or that computes heavily gets `codegen-backend = "llvm"` in the root manifest's `[profile.dev.package]`.
- Features of third-party crates are declared in the root `Cargo.toml`.
- Never clear the cache to fix a build: every worktree shares it.

## Layout

- Libraries live in `crates/<layer>/rikka-<name>`. Those private to one program live in its own `crates/` folder, under `apps/<group>/<app>/` or `system/<program>/`.
- Executables live in `apps/system/` (Linux apps), `apps/general/` (also Windows), `system/` (compositor, shell, services) and `tools/` (what developers run).
- `visibility` in `[package.metadata.rikka]` lists who may depend on a crate. Set it on every internal or app-private crate, since a crate without it is public.
- Product code is Rust, and Slang shaders live in `<crate>/shaders/`, a package of its own whose build script compiles them through `rikka-shader-build`. A folder of shaders compiled at run time is no package, so the root `Cargo.toml` lists it in `exclude`.
- Generated code comes from build scripts into `OUT_DIR`; generated files that are committed come from `cargo xtask`, so regenerate them instead of editing them.
- Code that also builds for Windows splits into `#[cfg(unix)]` and `#[cfg(windows)]` modules behind one API and takes Windows APIs only from the `windows` crate. Linux-only packages declare `platforms = ["linux"]`.
- The `.proto` files in `rikka-engine-protocol` are copies. Change the protocol in [rikka-chromium](https://github.com/project-rikka/rikka-chromium) first, then copy them here and adapt `rikka-web`.
- `reference/` holds other projects' sources, for reading only. Git ignores it, so `rg` searches it only when you name the folder.

## Comments

Comments tend to explain at length what the code already says, so Rust, manifests and Nix carry none. The one exception is `///` and `//!` documentation on the public API of library crates, which says only what names and types do not. Generated files keep their generator's headers.

## Interface text

Interface text names things and does not explain them. Labels, buttons, menus and settings take a word or two, without descriptions, hints or helper text beneath them. Write a sentence only where the person would otherwise lose data or not know how to go on, such as in confirmations and errors.

## Motion

- Every state change of every component moves, and a feature is done only when each of its state changes does:
  - Values crossfade or roll, numbers digit by digit.
  - Arrivals pop or unfold, and departures leave as ghosts.
  - Lists glide, panes turn as pages, and layouts reshape.
  - Selections slide as a pill, and popups pop from their anchor.
- Motion is Material 3 standard and comes only from `rikka_ui::motion`: name its tokens, transitions and helpers, never durations, curves or springs. When it lacks something, add that to the toolkit, not to the app.
- Only arrival and reshaping bounce: windows opening, maximizing and tiling, workspace switches, small surfaces that `emerge()`, panels and cards that swell (`SWELL`), and the switch thumb.
- Direct manipulation follows the input unsmoothed.
- Glass slides and never fades. Live media and web views never fade either.
- Cells of lazy collections carry no keyed transitions.

## Tests

- Tests live only in a crate's `tests/`, never in `src/`. Each file there is a `[[test]]` of the manifest: `main.rs` with one `mod` per topic, `large.rs` for heavy suites (`large = true`), `chromium.rs` for suites on the real engine (`chromium = true`), and `gpu.rs` where GPU suites (`gpu = true`) stand beside others.
- Never widen visibility for a test. Extract the logic into a crate of its own instead, private to the app if it is an app's.
- Tests need none of this machine's hardware: use fake devices, `rikka-test-bus` or the headless compositor. GPU suites run on lavapipe, so they may not depend on vendor output, Vulkan Video, DRM nodes or dmabufs.
- Write near-identical cases as one table-driven test, keep big expected data in `tests/data/`, and share helpers through `test-only` `rikka-test-*` crates.

## Benchmarks

- What measures only Rikka lives in `benches/` of the crate it measures, or of the topmost one when it measures several, as a `[[bench]]` with `harness = false` in a package with `autobenches = false`. Shared helpers are in `rikka-test-bench`.
- Comparisons with other projects live in `benchmarks/`, a workspace of its own. Its `README.md`, `charts/` and `results/` are generated; never edit them.
