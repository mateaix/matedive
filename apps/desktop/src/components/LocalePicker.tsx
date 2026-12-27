import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { Check, ChevronDown, Globe } from 'lucide-react';
import type { LocaleCode, LocaleOption } from '../i18n';

export interface LocalePickerProps {
  value: LocaleCode;
  options: readonly LocaleOption[];
  label: string;
  onChange: (next: LocaleCode) => void;
}

/** Pure keyboard index helper for listbox navigation across locale options. */
export function nextLocaleOptionIndex(
  currentIndex: number,
  key: string,
  count: number,
): number | null {
  if (count <= 0) return null;
  const clamped =
    currentIndex >= 0 && currentIndex < count ? currentIndex : 0;
  switch (key) {
    case 'ArrowDown':
      return (clamped + 1) % count;
    case 'ArrowUp':
      return (clamped - 1 + count) % count;
    case 'Home':
      return 0;
    case 'End':
      return count - 1;
    default:
      return null;
  }
}

export function LocalePicker({
  value,
  options,
  label,
  onChange,
}: LocalePickerProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const activeIndexRef = useRef(0);
  const listboxId = useId();

  const activeIndex = Math.max(
    0,
    options.findIndex((o) => o.code === value),
  );
  activeIndexRef.current = activeIndex;
  const activeOption = options[activeIndex] ?? options[0];

  const closeMenu = useCallback((restoreFocus: boolean) => {
    setOpen(false);
    if (restoreFocus) {
      triggerRef.current?.focus();
    }
  }, []);

  useEffect(() => {
    optionRefs.current.length = options.length;
  }, [options.length]);

  useEffect(() => {
    if (!open) return;
    optionRefs.current[activeIndexRef.current]?.focus();
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (target && rootRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onWindowBlur = () => setOpen(false);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        e.stopPropagation();
        closeMenu(true);
      }
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('blur', onWindowBlur);
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('blur', onWindowBlur);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [open, closeMenu]);

  if (!activeOption) return null;

  return (
    <div ref={rootRef} className="locale-picker">
      <button
        ref={triggerRef}
        type="button"
        className={`locale-picker-trigger${open ? ' is-open' : ''}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        aria-label={`${label}: ${activeOption.displayName}`}
        onClick={() => setOpen((prev) => !prev)}
        onKeyDown={(e) => {
          if (
            (e.key === 'ArrowDown' || e.key === 'ArrowUp') &&
            !e.nativeEvent.isComposing &&
            e.nativeEvent.keyCode !== 229
          ) {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        <Globe className="locale-picker-globe" aria-hidden="true" size={14} />
        <span className="locale-picker-value">{activeOption.displayName}</span>
        <ChevronDown
          className={`locale-picker-chevron${open ? ' is-open' : ''}`}
          aria-hidden="true"
          size={13}
        />
      </button>

      {open && (
        <ul
          id={listboxId}
          role="listbox"
          aria-label={label}
          className="locale-picker-menu"
        >
          {options.map((opt, idx) => {
            const selected = opt.code === value;
            return (
              <li key={opt.code} role="presentation">
                <button
                  ref={(el) => {
                    optionRefs.current[idx] = el;
                  }}
                  type="button"
                  role="option"
                  tabIndex={-1}
                  aria-selected={selected}
                  className={`locale-picker-option${selected ? ' is-selected' : ''}`}
                  onClick={() => {
                    onChange(opt.code);
                    closeMenu(true);
                  }}
                  onKeyDown={(e) => {
                    const nextIdx = nextLocaleOptionIndex(
                      idx,
                      e.key,
                      options.length,
                    );
                    if (nextIdx !== null) {
                      e.preventDefault();
                      optionRefs.current[nextIdx]?.focus();
                      return;
                    }
                    if (e.key === 'Tab') {
                      setOpen(false);
                    }
                  }}
                >
                  <span className="truncate">{opt.displayName}</span>
                  {selected && (
                    <Check
                      className="locale-picker-check"
                      aria-hidden="true"
                      size={13}
                      strokeWidth={2.4}
                    />
                  )}
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
