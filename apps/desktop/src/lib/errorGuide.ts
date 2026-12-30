import type { AgentRunResult, TranslateFn } from './types';

export type PrivacyPane = 'screen' | 'accessibility' | 'input' | 'microphone' | 'speech';

export type OutputActionSpec =
  | { kind: 'privacy'; pane: PrivacyPane; labelKey: string }
  | { kind: 'open-settings'; labelKey: string };

export interface GuidedMessage {
  tone: 'info' | 'error';
  text: string;
  action: OutputActionSpec | null;
}

const openSettingsAction = (labelKey = 'command.openModelSettings'): OutputActionSpec => ({
  kind: 'open-settings',
  labelKey,
});

const privacyAction = (
  platform: string | undefined,
  pane: PrivacyPane,
  labelKey: string,
): OutputActionSpec | null => (platform === 'macos' ? { kind: 'privacy', pane, labelKey } : null);

/**
 * Matches known runtime/wiring/permission error strings to a localized, actionable
 * guidance message. Returns `null` when the string does not match any known rule.
 */
export function matchKnownErrorGuide(
  raw: unknown,
  platform: string | undefined,
  t: TranslateFn,
): GuidedMessage | null {
  const lower = String(raw).toLowerCase();

  if (lower.includes('no model provider configured')) {
    return { tone: 'error', text: t('command.noProvider'), action: openSettingsAction() };
  }
  if (lower.includes('screen recording permission')) {
    return {
      tone: 'error',
      text: t('command.errScreenPermission'),
      action: privacyAction(platform, 'screen', 'command.openScreenSettings'),
    };
  }
  if (
    (lower.includes('accessibility') || lower.includes('post-event') || lower.includes('post_events')) &&
    (lower.includes('permission') || lower.includes('required'))
  ) {
    return {
      tone: 'error',
      text: t('command.errAccessibilityPermission'),
      action: privacyAction(platform, 'accessibility', 'command.openAccessibilitySettings'),
    };
  }
  if (lower.includes('input monitoring') || lower.includes('listen_events')) {
    return {
      tone: 'error',
      text: t('command.errInputPermission'),
      action: privacyAction(platform, 'input', 'command.openInputSettings'),
    };
  }
  if (lower.includes('microphone') && (lower.includes('permission') || lower.includes('denied'))) {
    return {
      tone: 'error',
      text: t('command.errMicrophonePermission'),
      action: privacyAction(platform, 'microphone', 'command.openMicrophoneSettings'),
    };
  }
  if (lower.includes('speech recognition') && (lower.includes('permission') || lower.includes('denied'))) {
    return {
      tone: 'error',
      text: t('command.errSpeechPermission'),
      action: privacyAction(platform, 'speech', 'command.openSpeechSettings'),
    };
  }
  if (lower.includes('delivered only silence')) {
    return {
      tone: 'error',
      text: t('command.errMicSilent'),
      action: privacyAction(platform, 'microphone', 'command.openMicrophoneSettings'),
    };
  }
  if (lower.includes('invalid model command')) {
    return {
      tone: 'error',
      text: t('command.errInvalidModelCommand'),
      action: openSettingsAction(),
    };
  }
  if (
    lower.includes('secure password field') ||
    (lower.includes('grounding failed') && lower.includes('secure'))
  ) {
    return {
      tone: 'error',
      text: t('command.errSecureFieldBlocked'),
      action: null,
    };
  }
  if (lower.includes('grounding failed')) {
    return {
      tone: 'error',
      text: t('command.errGroundingFailed'),
      action: privacyAction(platform, 'accessibility', 'command.openAccessibilitySettings'),
    };
  }
  if (lower.includes('no_target_app')) {
    return { tone: 'error', text: t('command.errNoTargetApp'), action: null };
  }
  if (lower.includes('off_target_window')) {
    return { tone: 'error', text: t('command.errOffTargetWindow'), action: null };
  }
  if (
    lower.includes('drive mode lacks consent') ||
    lower.includes('mode `drive` disallowed by governance policy') ||
    lower.includes('explicit local consent and policy approval') ||
    (lower.includes('drive mode') && lower.includes('policy permission'))
  ) {
    return { tone: 'error', text: t('command.errDriveConsent'), action: null };
  }
  if (lower.includes('mutating commands are disabled in guide mode')) {
    return { tone: 'error', text: t('command.errGuideReadOnly'), action: null };
  }
  if (
    lower.includes('integrity boundary') ||
    (lower.includes('uipi') && (lower.includes('elevated') || lower.includes('protected')))
  ) {
    return { tone: 'error', text: t('command.errWindowsUipi'), action: null };
  }
  if (
    lower.includes('wayland') &&
    (lower.includes('remotedesktop') || lower.includes('eis'))
  ) {
    return { tone: 'error', text: t('command.errWaylandInput'), action: null };
  }
  if (
    lower.includes('grim') &&
    (lower.includes('failed') ||
      lower.includes('timed out') ||
      lower.includes('spawn') ||
      lower.includes('decode') ||
      lower.includes('capture helper'))
  ) {
    return { tone: 'error', text: t('command.errWaylandCapture'), action: null };
  }
  if (
    lower.includes('open exited with status') ||
    lower.includes('shellexecutew failed') ||
    lower.includes('xdg-open') ||
    lower.includes('linux app launcher')
  ) {
    return { tone: 'error', text: t('command.errOpenAppFailed'), action: null };
  }
  if (
    lower.includes('connection refused') ||
    lower.includes('failed to connect') ||
    lower.includes('timed out') ||
    lower.includes('dns error') ||
    /\bstatus (?:401|403|404|5\d{2})\b/.test(lower) ||
    lower.includes('provider error')
  ) {
    return {
      tone: 'error',
      text: t('command.errProviderUnreachable'),
      action: openSettingsAction(),
    };
  }
  return null;
}

/**
 * Classifies any thrown error into a user-friendly message with an optional quick-fix button.
 */
export function classifyErrorGuide(
  raw: unknown,
  platform: string | undefined,
  t: TranslateFn,
): GuidedMessage {
  return (
    matchKnownErrorGuide(raw, platform, t) ?? {
      tone: 'error',
      text: t('command.error', { error: String(raw) }),
      action: null,
    }
  );
}

/**
 * Formats an `AgentRunResult` into a friendly status/error message for the HUD overview.
 */
export function formatRunOutcome(
  res: AgentRunResult,
  currentMode: string | undefined,
  platform: string | undefined,
  t: TranslateFn,
): GuidedMessage {
  const reply = res.reply_text?.trim() ?? '';
  const isFailure = res.status === 'Denied' || res.status === 'Stopped' || res.status === 'Stuck';

  if (reply.length > 0 && res.status === 'Completed') {
    return { tone: 'info', text: reply, action: null };
  }

  if (isFailure) {
    const joined = res.summary_lines.join('; ');
    const guided = joined ? matchKnownErrorGuide(joined, platform, t) : null;
    if (guided) return guided;

    if (res.status === 'Stuck' && reply.length === 0 && res.summary_lines.length === 0) {
      return {
        tone: 'error',
        text: t('command.errModelEmptyReply'),
        action: openSettingsAction(),
      };
    }

    if (res.status === 'Stopped') {
      return {
        tone: 'info',
        text: reply.length > 0 ? reply : t('hud.stoppedGracefully'),
        action: null,
      };
    }
  }

  if (res.status === 'Completed' && reply.length === 0 && res.summary_lines.length > 0) {
    const runMode = res.mode ?? currentMode;
    const allowLineRe = /\s+\[Allow\]\s+executed=(true|false)$/;
    const allAllowed = res.summary_lines.every((line) => allowLineRe.test(line.trim()));
    if (allAllowed) {
      const brief = res.summary_lines
        .map((line) => line.trim().replace(allowLineRe, '').trim())
        .filter(Boolean)
        .join('; ');
      if (runMode === 'dry-run' && brief.length > 0) {
        return { tone: 'info', text: t('command.dryRunSimulated', { summary: brief }), action: null };
      }
      const allExecuted = res.summary_lines.every((line) => line.trim().endsWith('executed=true'));
      if (res.used_instant_channel && allExecuted && brief.length > 0) {
        return {
          tone: 'info',
          text: t('command.instantCompleted', { summary: brief }),
          action: null,
        };
      }
    }
  }

  const head = `${res.status} (${res.used_instant_channel ? 'instant' : `turns=${res.turns}`})`;
  const tail = res.summary_lines.length > 0 ? ` · ${res.summary_lines.join('; ')}` : '';
  return {
    tone: isFailure ? 'error' : 'info',
    text: reply.length > 0 ? `${reply}\n${head}${tail}` : `${head}${tail}`,
    action: null,
  };
}
