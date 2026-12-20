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
