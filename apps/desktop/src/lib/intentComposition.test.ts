import { describe, expect, it } from 'vitest';
import { defersIntentSubmit } from './intentComposition';

describe('IME command submission', () => {
  it('does not execute candidate confirmation on WebKit or during composition', () => {
    expect(defersIntentSubmit({ key: 'Enter', isComposing: false, keyCode: 229 }, false)).toBe(true);
    expect(defersIntentSubmit({ key: 'Enter', isComposing: true, keyCode: 13 }, false)).toBe(true);
    expect(defersIntentSubmit({ key: 'Enter', isComposing: false, keyCode: 13 }, true)).toBe(true);
  });
  it('permits a subsequent independent Enter after composition has ended', () => {
    expect(defersIntentSubmit({ key: 'Enter', isComposing: false, keyCode: 13 }, false)).toBe(false);
    expect(defersIntentSubmit({ key: 'a', isComposing: false, keyCode: 229 }, true)).toBe(false);
  });
  it('does not block non-Enter keys even when composition is active', () => {
    expect(defersIntentSubmit({ key: 'Escape', isComposing: true, keyCode: 27 }, true)).toBe(false);
    expect(defersIntentSubmit({ key: 'Tab', isComposing: true, keyCode: 9 }, false)).toBe(false);
  });
});
