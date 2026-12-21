import type { DiagnosticReport, MacPermissions, PlatformCapabilities } from './types';

export type PrivacyPane = 'screen' | 'accessibility' | 'input';

export interface ReadinessItem {
  id: 'screen_recording' | 'accessibility' | 'listen_events' | 'post_events';
  labelKey: string;
  pane: PrivacyPane;
  granted: boolean;
}

export interface ReadinessSummary {
  grantedCount: number;
  totalCount: number;
  missingCount: number;
  allGranted: boolean;
  items: ReadinessItem[];
}

export function computeReadinessSummary(perms: MacPermissions | null): ReadinessSummary {
  const items: ReadinessItem[] = [
    {
      id: 'screen_recording',
      labelKey: 'readiness.screen',
      pane: 'screen',
      granted: Boolean(perms?.screen_recording),
    },
    {
      id: 'accessibility',
      labelKey: 'readiness.ax',
      pane: 'accessibility',
      granted: Boolean(perms?.accessibility),
    },
    {
      id: 'listen_events',
      labelKey: 'readiness.listen',
      pane: 'input',
      granted: Boolean(perms?.listen_events),
    },
    {
      id: 'post_events',
      labelKey: 'readiness.post',
      pane: 'accessibility',
      granted: Boolean(perms?.post_events),
    },
  ];
  const grantedCount = items.filter((i) => i.granted).length;
  const totalCount = items.length;
  return {
    grantedCount,
    totalCount,
    missingCount: totalCount - grantedCount,
    allGranted: grantedCount === totalCount,
    items,
  };
}

export type PermissionGuideStepId = 'accessibility' | 'input' | 'screen';

export interface PermissionGuideStep {
  id: PermissionGuideStepId;
  pane: PrivacyPane;
  titleKey: string;
  hintKey: string;
  requiresRelaunch: boolean;
  granted: boolean;
}

/**
 * Returns guided macOS permission steps ordered for lowest friction:
 * instant-effect panes first, restart-required Screen Recording last.
 */
export function computePermissionGuideSteps(
  perms: MacPermissions | null,
): PermissionGuideStep[] {
  return [
    {
      id: 'accessibility',
      pane: 'accessibility',
      titleKey: 'readiness.guide.stepAxTitle',
      hintKey: 'readiness.guide.stepAxHint',
      requiresRelaunch: false,
      granted: Boolean(perms?.accessibility && perms?.post_events),
    },
    {
      id: 'input',
      pane: 'input',
      titleKey: 'readiness.guide.stepInputTitle',
      hintKey: 'readiness.guide.stepInputHint',
      requiresRelaunch: false,
      granted: Boolean(perms?.listen_events),
    },
    {
      id: 'screen',
      pane: 'screen',
      titleKey: 'readiness.guide.stepScreenTitle',
      hintKey: 'readiness.guide.stepScreenHint',
      requiresRelaunch: true,
      granted: Boolean(perms?.screen_recording),
    },
  ];
}

export function nextMissingGuideStep(
  perms: MacPermissions | null,
): PermissionGuideStep | null {
  return computePermissionGuideSteps(perms).find((step) => !step.granted) ?? null;
}

export function guideStepForPane(pane: PrivacyPane): PermissionGuideStepId {
  switch (pane) {
    case 'accessibility':
      return 'accessibility';
    case 'input':
      return 'input';
    case 'screen':
      return 'screen';
  }
}

export interface DiagnosticCounts {
  passCount: number;
  warnCount: number;
  failCount: number;
  ok: boolean;
}

export function isDiagnosticReport(value: unknown): value is DiagnosticReport {
  if (!value || typeof value !== 'object') return false;
  const obj = value as Record<string, unknown>;
  if (typeof obj.ok !== 'boolean' || !Array.isArray(obj.checks)) return false;
  if (
    typeof obj.version !== 'string' ||
    typeof obj.os !== 'string' ||
    typeof obj.arch !== 'string' ||
    typeof obj.generated_at !== 'string'
  ) {
    return false;
  }
  return obj.checks.every((item) => {
    if (!item || typeof item !== 'object') return false;
    const chk = item as Record<string, unknown>;
    return (
      typeof chk.name === 'string' &&
      typeof chk.detail === 'string' &&
      (chk.status === 'pass' || chk.status === 'warn' || chk.status === 'fail')
    );
  });
}

export function summarizeDiagnostics(report: DiagnosticReport): DiagnosticCounts {
  let passCount = 0;
  let warnCount = 0;
  let failCount = 0;
  for (const check of report.checks) {
    if (check.status === 'pass') passCount += 1;
    else if (check.status === 'warn') warnCount += 1;
    else failCount += 1;
  }
  return { passCount, warnCount, failCount, ok: report.ok === true && failCount === 0 };
}

export interface PlatformCapabilityBadge {
  id: 'pointer' | 'background' | 'clipboard' | 'capture' | 'inputTap' | 'activation';
  labelKey: string;
  supported: boolean;
}

export function isPlatformCapabilities(value: unknown): value is PlatformCapabilities {
  if (!value || typeof value !== 'object') return false;
  const obj = value as Record<string, unknown>;
  if (obj.platform !== 'macos' && obj.platform !== 'windows' && obj.platform !== 'linux') {
    return false;
  }
  const flags = [
    'supports_background_click',
    'supports_window_activation',
    'supports_physical_pointer',
    'supports_clipboard_readback',
    'supports_global_input_tap',
    'supports_window_capture',
  ];
  if (!flags.every((k) => typeof obj[k] === 'boolean')) return false;
  if (
    obj.display_server !== undefined &&
    obj.display_server !== null &&
    (typeof obj.display_server !== 'string' ||
      obj.display_server.length > 64 ||
      Array.from(obj.display_server).some((c) => {
        const cp = c.codePointAt(0) ?? 0;
        return cp < 0x20 || cp === 0x7f || (cp >= 0x80 && cp <= 0x9f) || isInvisibleOrBidi(cp);
      }))
  ) {
    return false;
  }
  return true;
}

export function summarizePlatformCapabilities(
  caps: PlatformCapabilities,
): PlatformCapabilityBadge[] {
  return [
    { id: 'pointer', labelKey: 'readiness.cap.pointer', supported: caps.supports_physical_pointer },
    {
      id: 'background',
      labelKey: 'readiness.cap.background',
      supported: caps.supports_background_click,
    },
    {
      id: 'clipboard',
      labelKey: 'readiness.cap.clipboard',
      supported: caps.supports_clipboard_readback,
    },
    { id: 'capture', labelKey: 'readiness.cap.capture', supported: caps.supports_window_capture },
    { id: 'inputTap', labelKey: 'readiness.cap.inputTap', supported: caps.supports_global_input_tap },
    {
      id: 'activation',
      labelKey: 'readiness.cap.activation',
      supported: caps.supports_window_activation,
    },
  ];
}

function isInvisibleOrBidi(cp: number): boolean {
  return (
    cp === 0x00ad ||
    cp === 0x034f ||
    cp === 0x180e ||
    (cp >= 0x200b && cp <= 0x200f) ||
    (cp >= 0x202a && cp <= 0x202e) ||
    (cp >= 0x2060 && cp <= 0x2064) ||
    (cp >= 0x2066 && cp <= 0x2069) ||
    cp === 0xfeff ||
    (cp >= 0xe0000 && cp <= 0xe007f)
  );
}

export function formatDiagnosticError(err: unknown): string {
  let raw: string;
  if (err instanceof Error) {
    raw = err.message;
  } else if (typeof err === 'string') {
    raw = err;
  } else if (err && typeof err === 'object' && 'message' in err && typeof err.message === 'string') {
    raw = err.message;
  } else {
    raw = 'Unknown error';
  }
  const out: string[] = [];
  let prevSpace = true;
  let count = 0;
  for (const ch of raw) {
    if (count >= 240) break;
    const cp = ch.codePointAt(0) ?? 0;
    if (cp === 0x09 || cp === 0x0a || cp === 0x0d) {
      if (!prevSpace) {
        out.push(' ');
        prevSpace = true;
        count += 1;
      }
      continue;
    }
    if (cp < 0x20 || (cp >= 0x7f && cp <= 0x9f) || isInvisibleOrBidi(cp)) {
      continue;
    }
    if (ch === ' ') {
      if (!prevSpace) {
        out.push(' ');
        prevSpace = true;
        count += 1;
      }
      continue;
    }
    out.push(ch);
    prevSpace = false;
    count += 1;
  }
  const result = out.join('').trim();
  return result || 'Unknown error';
}
