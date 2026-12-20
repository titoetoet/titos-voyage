fsrs 7.0.0 from crates.io (https://github.com/open-spaced-repetition/fsrs-rs, BSD-3-Clause),
patched to build with this project's Rust 1.92:

- `src/inference.rs`, `src/training_windowed.rs`: the two `cfg_select!` (stable only in a
  later Rust) replaced by their non-WASI branch.
