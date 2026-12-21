# MateDive — Dive Core

Approved concept 03: titanium standby, obsidian/cyan activated. The continuous wing
silhouette belongs to both states; no separate triangle or internal facets.

- `matedive-idle.svg`: installed app / Finder / closed assistant.
- `matedive-active.svg`: open assistant, including an unfocused assistant.
- `matedive-mark.svg`: monochrome menu-bar / compact symbol.
- `matedive-logo.svg`: adaptive wordmark for all five root READMEs.

## Reproduce assets

Install Python 3 and `rsvg-convert` (`brew install librsvg` on macOS), then run:

```sh
python3 scripts/generate-brand.py
python3 scripts/generate-brand.py --check
```

Every PNG size is rendered directly from SVG. ICNS contains native 1x/Retina
representations up to 1024 px; ICO contains 16–256 px entries. Never derive a small
icon by enlarging a raster. Runtime macOS Dock changes use the complete ICNS.
`apps/desktop/public/brand/` and `brandGeometry.ts` are generated, not hand-edited.

The icon's silhouette has no blur, bloom, backdrop filter, pulse, or animated
scale. Only the tile has a modest outer shadow. The HUD crossfades SVG layers for
240 ms, with transitions disabled by `prefers-reduced-motion`. Native Dock icon
replacement is atomic. The system controls Dock magnification and interpolation.

Activation means the assistant window is visible and not minimized. It does not
mean the microphone is on, execution is authorized, or a task has completed.
Hiding/closing restores standby. Clicking the Dock icon, tray icon, or global
shortcut toggles the existing assistant: hidden/minimized → show + activated;
visible → hide + standby. Initial launch opens the assistant. Merely switching
to another application keeps the activated icon.
