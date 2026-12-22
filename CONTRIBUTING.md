# Contributing to MPaint

Thank you for helping. MPaint is the engine only: brushes, layers, files and
rendering. Screens and app features belong in apps built on it.

## Ground rules

- Licence: everything you contribute is under MIT OR Apache-2.0.
- Sign off each commit (`git commit -s`) to certify the
  [Developer Certificate of Origin](https://developercertificate.org/).
  No contributor agreement is needed.
- Don't copy code from GPL projects (Krita, the MyPaint app, Drawpile) or from
  reverse-engineered file formats.
- No `unwrap`, `expect`, `panic` or indexing that can panic outside tests: the
  engine must survive any input.

## Before a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace            # GPU tests run on lavapipe in CI
cd flutter/mpaint && flutter analyze && flutter test
```

GPU changes need a test that compares the GPU result with `mpaint-cpu`.
