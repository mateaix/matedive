# Desktop identity and intent controls

## Decision

Use approved Dive Core concept 03 throughout bundle icons, Dock/taskbar, tray,
HUD, canvas companion, browser favicon, settings identity, and five README
wordmarks. Canonical SVGs live in `assets/brand`; one deterministic generator
renders each native resolution and derives the canvas path. See the brand README
for reproduction and sharpness constraints.

## State ownership

The host owns native icon state. Main assistant **visible and not minimized**
means activated; hidden/minimized means standby. Focus is deliberately not the
source of truth: computer use necessarily involves interacting with other apps.
macOS uses Regular activation policy and `LSUIElement=false` so the Dock entry is
available. `RunEvent::Reopen` toggles the existing assistant, as explicitly requested:
visible → hide; hidden/minimized → restore. It shares the main-window visibility
helper with the tray and hotkey. The always-visible overlay must not determine
the toggle via macOS’s aggregate `has_visible_windows` flag. Initial launch
opens the assistant; the HUD hide control uses the same visibility helpers.
Closing hides instead of quitting; Quit remains in the tray. Hiding/minimizing
cancels temporary UI-owned push-to-talk; losing focus cancels an active UI gesture.
Hotkey-owned capture and explicitly started background Live remain independent.
Visibility never changes model configuration, consent, or safety gates.

`dive_macos::window::set_dock_icon` validates main-thread execution and decodes
trusted bundled multi-resolution ICNS via AppKit. Windows/Linux use Tauri's
window/tray icon path. The macOS tray uses a monochrome template, allowing system
contrast to work in both menu-bar themes. No new IPC command accepts arbitrary
icon data or allows the webview to claim native activity.

## Interaction hierarchy

- `HudPill`: one intent field, explicit send, push-to-talk, persistent emergency
  stop, and controls. Status/mode live in the expanded deck and accessible logo
  description; send appears only for a nonempty draft, and hide lives in the deck
  header. The resting bar stays bounded on wide displays. IME composition,
  including WebKit’s `keyCode=229` candidate confirmation, cannot submit an
  unfinished command.
- `ControlDeck`: Workspace / Activity / Settings, with keyboard roving tabs and
  independently scrolling panels. Hidden settings stay mounted to preserve drafts.
- `IntentOverview`: suggestions fill a draft and focus the composer; they never
  execute a command on click. Target scope is shown without logging typed text.
- `ModeControls`: four actual runtime modes; Drive remains explicitly consented
  and cannot be selected while locked. All mode mutations require a connected,
  idle host. A selected mode remains independent of brand activation.
- `SessionActivity`: real session tasks and runtime output, plus existing bounded
  redacted history. No invented progress percentages, timing, or completion.
- Approval/takeover stays above the deck and outside tabs. Status precedence is
  offline → emergency stop → approval → takeover → listening → working → ready.
  Mic footer uses actual voice/live streaming fields, refreshed every 400 ms
  while listening to catch external cancellation; an unavailable host is
  labeled unknown. Browser-only mode disables action/voice and never fabricates work.

The visual direction uses deep navy, titanium, and precise cyan. Product copy
focuses on user intent and clear controls; “L5” is a design aspiration, not a
claimed autonomy certification or a replacement for existing safety behavior.

## References inspected

- Freefall `FreefallClient/UI/BuddyViews.swift`: original 28-pt DropShape, stacked
  state fills, breathing, rings, and glow. MateDive replaces the Drop drawing with
  its own canonical vector while retaining runtime state and reduced-motion rules.
- Freefall `FreefallApp/main.swift`: `applicationShouldHandleReopen` opens the
  command box from Dock/Finder. MateDive restores the existing assistant instead
  of spawning a duplicate.
- [Skydive overview](https://openai.com/index/meet-skydive/): text/voice entry,
  desktop overlays, steering, explicit review, and immediate stop.

## Native microphone callback runtime

`VoiceController::spawn_pcm_drain` explicitly uses Tauri's owned Tokio handle.
A synchronous IPC/native callback on the macOS main thread does not carry Tokio's
thread-local runtime context, so bare `tokio::spawn` here panics across WebKit FFI
and aborts the process. The same owned handle also works for hotkey callbacks.
Capture cancellation/generation ownership is unchanged. A plain `#[test]` without
an entered Tokio runtime must exercise drain startup, receipt, and cancellation.

## Capture ownership during Dock hide and rapid gestures

UI voice start returns a decimal-string 64-bit TalkGuard token; stop must return
that exact token. `release_token` uses CAS so a stale stop cannot release a later
gesture with the same UI owner. Native cancellation temporarily reserves owner
slot 3 and increments the epoch; it releases the reservation only after closing
the matched capture. Cancellation events carry an epoch watermark captured before
the reservation is released; JavaScript uses BigInt and a local gesture sequence
to reject delayed cancellation/start/stop replies without corrupting a new gesture.

TalkGuard ownership alone does not identify native audio after ownership is
released. UI and hotkey stop snapshot the capture generation before their token
CAS, then use `stop_and_transcribe_for_generation`, which checks it while holding
the mic lock. UI cancellation similarly snapshots the exact owner token and capture
generation before its CAS, then uses `stop_all_if_generation`. A delayed cleanup
cannot stop or transcribe a newer stream even if emergency stop already released
the reservation. Capture preparation uses the same mic lock and a generation CAS;
no hardware open or network await holds that lock. Emergency stop invalidates the
generation before locking, and post-open checks dispose of superseded streams.

Results from hidden/minimized UI capture are marked cancelled, and stale hotkey
failures do not overwrite a newer session's overlay. Barrier-based regressions
force old cleanup to run after new capture starts, and verify the new PCM drain
continues to consume data. Required hardware regression additionally covers hiding while
holding PTT, repeated presses, and emergency stop; current execution status is
recorded in the development ledger.
