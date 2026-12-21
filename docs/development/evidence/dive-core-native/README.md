# Native Dock verification — 2026-12-20

These are unresampled screenshots of `/Applications/MateDive.app` in the actual
macOS Dock, captured at Retina 2x (84×100 points → 168×200 pixels). The region
contains only MateDive's Dock item and its running indicator.

- `dock-idle.png`: the real global assistant shortcut hid the main window;
  System Events confirmed `exists window "MateDive" = false`. The running icon
  switched to titanium standby.
- `dock-open.png`: clicked the real `MateDive` Dock item through System Events;
  the existing main window reappeared (`exists = true`) and the icon switched to
  obsidian/cyan. Both transitions used the same installed process, PID 22616.

Native edges and the cyan indicator line are visible at the actual Dock size.
Artwork uses bundled multi-resolution ICNS; no screenshot enlargement or added
sharpness/filtering was applied to these evidence files.

## Dock toggle regression

The subsequent optimized installed build (PID 39894) passed six successive real
Dock clicks alternating hidden/shown, preserved the active icon after Finder
activation, and restored a minimized main window with one Dock click. Results
are recorded in `dock-toggle-verification.json`; the four `dock-toggle-*`,
`dock-after-focus-loss`, and `dock-minimized` captures are native crops.

These Dock results do not certify microphone capture. The earlier installed
build (PID 22616) passed three physical capture/release cycles, ten rapid presses
and emergency stop, but failed hiding while held. The cancellation fix's final
hardware verification remains pending: subsequent runs could not observe input
activation, and the desktop was subsequently confirmed locked. No blocked run
is counted as a pass.
