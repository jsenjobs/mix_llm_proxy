# Harness logo assets

Embedded logos for the Harness pages, sourced from the locally installed
**CC Switch v4.0.31** app (`/Applications/CC Switch.app/Contents/MacOS/cc-switch`).
CC Switch ships its frontend as brotli-compressed assets inside the Tauri
Mach-O binary: inline SVGs come from the `O0` icon map in
`disableContextMenu-D2UJs1MJ.js`, and three static assets sit at
`/assets/<name>` inside the binary.

All PNGs here are normalized to **128×128 RGBA, transparent background**.
SVG sources were rendered with `rsvg-convert` and centered with ImageMagick
(`magick -background none -gravity center -extent 128x128`); PNG sources were
resized to 128×128. `currentColor` in source SVGs is replaced with black for
mono icons and light/dark variants for Kimi. The generation scripts are not
part of the build; the PNGs are embedded with `include_bytes!` from
`src/harness_icons.rs`.

| harness key | CC Switch source | asset | color class |
|---|---|---|---|
| `claude` | `O0.claude` | `claude.png` | color (`#D97757`) |
| `claude-desktop` | `O0.claude` | `claude-desktop.png` | color |
| `codex` | `O0.openai` | `codex.png` | mono |
| `gemini` | `O0.gemini` | `gemini.png` | color (gradient) |
| `grokbuild` | `O0.grok` | `grokbuild.png` | mono |
| `opencode` | `O0.opencode` | `opencode.png` | color |
| `openclaw` | `O0.openclaw` | `openclaw.png` | color |
| `hermes` | `ir.hermes` (256×256 PNG) | `hermes.png` | color |
| `pi` | `O0.pi` | `pi.png` | color |
| `mcode` | `O0.minimax` | `mcode.png` | color |
| `kimi` | `O0.kimi` | `kimi-light.png`, `kimi-dark.png` | mixed (`currentColor` + brand drop) |
| `dsh` | `O0.deepseek` | `dsh.png` | color |
| `qoder` | `O0.qoder` | `qoder.png` | mono |
| `agy` | `antigravity-DgAQAdn3.svg` | `agy.png` | color |
| `omp` | `O0.omp` | `omp.png` | color |
| `copilot` | `O0.githubcopilot` | `copilot.png` | mono |
| `workbuddy` | `O0.workbuddy` | `workbuddy.png` | color |
| `codebuddy` | `O0.codebuddy` | `codebuddy.png` | mono |
| `zcode` | `zcode-BnwZhfO-.png` | `zcode.png` | color |

## Notes

- **Mono icons** (`codex`, `grokbuild`, `qoder`, `copilot`, `codebuddy`) are
  stored as black shapes on transparency and tinted at render time to follow
  the theme foreground / row state color.
- **Kimi** uses `kimi-light.png` (black K) on light backgrounds and
  `kimi-dark.png` (white K) on dark backgrounds; the blue drop keeps its brand
  color in both.
- **Claude badge fallback:** CC Switch's app glyph overlays lucide `terminal`
  (for `claude`) or `monitor` (for `claude-desktop`) on the Claude mark. Both
  synthesized variants were rendered and checked, but at the 16pt logo size
  used in the TUI the badge collapses into an indistinguishable dark blob and
  reads as an artifact. Per the design spec's fallback, `claude.png` and
  `claude-desktop.png` both use the pure Claude mark without a badge.
- `zcode.png` is downsized from the 215 KB source PNG to keep the embedded
  binary small while preserving the black tile with white Z.
