# Vendored `nsh-platform-tui` 0.9.0

Copy of the crates.io `nsh-platform-tui` 0.9.0 source (Apache-2.0), with one
local patch in `src/image.rs`:

- While a kitty graphics picture is being fitted and encoded off the drawing
  thread, `draw` no longer paints the half-block preview (two pixels per Cell)
  when the image can use Unicode placeholders. The preview was emitted on
  every fresh `ImageView` — each page switch — as a coarse, tinted block that
  looked like the pre-image rendering lingering behind the logo. The cells
  now stay empty until the placeholder cells replace them.

Tests, dev-dependencies and the original `Cargo.toml.orig` are omitted. The
crate is wired in through `[patch.crates-io]` in the workspace `Cargo.toml`;
remove both when upstream carries the change.
