import { describe, expect, it } from 'vitest';
import { nextLocaleOptionIndex } from './LocalePicker';

describe('nextLocaleOptionIndex', () => {
  it('wraps ArrowDown and ArrowUp across options', () => {
    expect(nextLocaleOptionIndex(0, 'ArrowDown', 5)).toBe(1);
    expect(nextLocaleOptionIndex(4, 'ArrowDown', 5)).toBe(0);
    expect(nextLocaleOptionIndex(0, 'ArrowUp', 5)).toBe(4);
    expect(nextLocaleOptionIndex(3, 'ArrowUp', 5)).toBe(2);
  });

  it('jumps to Home and End', () => {
    expect(nextLocaleOptionIndex(3, 'Home', 5)).toBe(0);
    expect(nextLocaleOptionIndex(1, 'End', 5)).toBe(4);
  });

  it('returns null for empty counts or unhandled keys', () => {
    expect(nextLocaleOptionIndex(0, 'ArrowDown', 0)).toBeNull();
    expect(nextLocaleOptionIndex(0, 'Enter', 5)).toBeNull();
    expect(nextLocaleOptionIndex(0, 'Tab', 5)).toBeNull();
  });

  it('handles out-of-range starting index safely', () => {
    expect(nextLocaleOptionIndex(-1, 'ArrowDown', 5)).toBe(1);
    expect(nextLocaleOptionIndex(99, 'ArrowUp', 5)).toBe(4);
    expect(nextLocaleOptionIndex(0, 'ArrowDown', 1)).toBe(0);
  });
});
