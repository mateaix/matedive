# Modes & Controls

MateDive stays quiet until you ask, and lets you decide exactly how much autonomy it has on every task.

![MateDive floating pill and Workspace deck](../../../public/screens/workspace-hud.png)

## Four operating modes

| Mode | Acts on OS? | Safety gate | Best for |
| :--- | :--- | :--- | :--- |
| **Dry-run** | No | Preview (`live = false`) | Inspecting plans and safety verdicts without touching your desktop. Default in CLI/core. |
| **Guide** | Never | Enforced | Pointing, highlighting, and tutoring without clicking for you. |
| **Background** | Target app | Always enforced | Acting through Accessibility and targeted events without stealing focus. |
| **Drive** | Real mouse & keyboard | Always enforced | Full desktop control under safety gates and instant takeover. Default on desktop startup unless restricted by policy. |

## Floating pill & Workspace deck

- **Top-center smoked-glass pill** — Minimal input bar with live progress, microphone toggle, and click-through overlay controls.
- **Independent AI cursor** — Smooth Bézier flight, click ripples, target highlights, and tutoring `Step` / `Answer` cards.
- **Safe History draft-fill** — Click a previous run in **Activity** to copy it back into the input draft without auto-sending.
- **Keyboard shortcuts** — `Cmd/Ctrl + K` focuses the intent input (preserving native macOS `Ctrl + K` inside text fields); `Esc` cancels voice or collapses the idle deck, and `Esc ×2` always triggers emergency stop.

## Speed, steering & takeover preferences

Open **Settings → Assistant Experience** to tune responsiveness and human control:

- **Model speed** (`Fast` / `Default` / `Detailed`) — Global brain tuning override adjusting capture resolution and reasoning budget across routes.
- **Type while working** (`Automatic` / `Pause`) — In `Automatic` mode, clicking or typing inside the HUD steers the running task without pausing it; `Esc` is **never** exempted and always stops.
- **AI cursor speed** (`Slow` / `Normal` / `Fast`) — Controls cursor cadence and post-action settle delay (`220ms` / `120ms` / `60ms`).
- **Takeover sensitivity** (`Standard` / `Sensitive` / `Assistive`) — Configures the cross-platform `InputArbiter` threshold (`Standard`: 3 moves / 250ms, `Sensitive`: 2 moves / 250ms, `Assistive`: 3 moves & 48px / 500ms).
- **Clear task memory** — One-click reset for run history, per-app notes, and paused prompts when idle.
