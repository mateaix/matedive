interface BrandIconProps {
  active?: boolean;
  className?: string;
  label?: string;
}

/** Native SVG layers crossfade; no blur, bloom, pulse, or scale touches the logo. */
export function BrandIcon({ active = false, className = '', label }: BrandIconProps) {
  return (
    <span
      className={`brand-icon ${active ? 'is-active' : ''} ${className}`}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    >
      <img
        className="brand-icon__image brand-icon__idle"
        src="/brand/matedive-idle.svg"
        alt=""
        draggable={false}
      />
      <img
        className="brand-icon__image brand-icon__active"
        src="/brand/matedive-active.svg"
        alt=""
        draggable={false}
      />
    </span>
  );
}
