import { describe, expect, it } from 'vitest';
import capabilities from '../../src-tauri/capabilities/default.json';
import tauriConf from '../../src-tauri/tauri.conf.json';
import { computePercent, formatBytes } from './updater';

describe('Tauri v2 auto-updater configuration and helpers', () => {
  it('configures signed updater artifacts, pubkey, GitHub endpoint, and passive Windows mode', () => {
    expect(tauriConf.bundle.createUpdaterArtifacts).toBe(true);
    expect(tauriConf.plugins.updater.pubkey.length).toBeGreaterThan(40);
    expect(tauriConf.plugins.updater.requireSignedVersion).toBe(true);
    expect(tauriConf.plugins.updater.endpoints[0]).toBe(
      'https://github.com/mateaix/matedive/releases/latest/download/latest.json',
    );
    expect(tauriConf.plugins.updater.windows.installMode).toBe('passive');
    expect(capabilities.permissions).not.toContain('updater:default');
  });

  it('formats byte sizes cleanly', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(-5)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(2048)).toBe('2 KB');
    expect(formatBytes(15 * 1024 * 1024 + 512 * 1024)).toBe('15.5 MB');
  });

  it('computes bounded download percentages safely', () => {
    expect(computePercent(100, null)).toBeNull();
    expect(computePercent(100, 0)).toBeNull();
    expect(computePercent(0, 100)).toBe(0);
    expect(computePercent(25, 100)).toBe(25);
    expect(computePercent(250, 100)).toBe(100);
    expect(computePercent(Number.NaN, 100)).toBeNull();
  });
});
