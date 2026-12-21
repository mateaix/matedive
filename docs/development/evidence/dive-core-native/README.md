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

The optimized installed builds (PID 39894, repeated on final PID 46240) passed six successive real
Dock clicks alternating hidden/shown, preserved the active icon after Finder
activation, and restored a minimized main window with one Dock click. Results
are recorded in `dock-toggle-verification.json`; the four `dock-toggle-*`,
`dock-after-focus-loss`, and `dock-minimized` captures are native crops.

## Final microphone verification after unlock

The same final installed release, PID 46240, passed actual CoreAudio default-input
state checks for three hold/release cycles, ten rapid presses and emergency stop
while held. `microphone-verification.json` and the matching execution log record
these checks. An additional capture verified release outside the button.

`microphone-hide-verification.json` and its execution log prove capture changes
from running to stopped on shortcut hide, Dock hide, minimization and focus loss
while the synthesized left button remains down. Each case then shows/focuses the
window and verifies a fresh capture and release. Native `mic-recording.png` and
`mic-released.png` crops show the recording indicator and released state.

The original input helper exited after sending mouse-down; this did not reliably
retain the pressed-button state and caused inconclusive microphone failures. The
final runs used one persistent CGEventSource in a long-lived process, and verified
`CGEventSource.buttonState` remained true during hide/minimize/blur cleanup. These
results supersede the earlier locked-screen and short-lived-input-helper runs.
No app source changes were needed after commit f321208. No audio files were saved
or uploaded; STT was unconfigured.
