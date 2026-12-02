import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from 'lucide-react';

export interface SelectOption {
  value: string;
  label: string;
  color?: string;
}

interface SelectProps {
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  width?: number | string;
  placeholder?: string;
  ariaLabel?: string;
}

interface MenuPos {
  top?: number;
  bottom?: number;
  left: number;
  minWidth: number;
}

/** Themed dropdown used everywhere instead of the native `<select>`. */
export function Select({
  value,
  options,
  onChange,
  width = '100%',
  placeholder = 'Select…',
  ariaLabel,
}: SelectProps) {
  const [open, setOpen] = useState(false);
  const [menuPos, setMenuPos] = useState<MenuPos | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const computePos = (): MenuPos | null => {
    const rect = btnRef.current?.getBoundingClientRect();
    if (!rect) return null;
    const spaceBelow = window.innerHeight - rect.bottom;
    const spaceAbove = rect.top;
    const minWidth = rect.width;
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - minWidth - 8));
    if (spaceBelow < 230 && spaceAbove > spaceBelow) {
      return { bottom: window.innerHeight - rect.top + 5, left, minWidth };
    }
    return { top: rect.bottom + 5, left, minWidth };
  };

  useEffect(() => {
    if (!open) return;
    const onDocMouseDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (wrapRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false);
    };
    const onResize = () => setOpen(false);
    const onScroll = (e: Event) => {
      if (menuRef.current?.contains(e.target as Node)) return;
      setOpen(false);
    };
    document.addEventListener('mousedown', onDocMouseDown);
    document.addEventListener('keydown', onKeyDown);
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      document.removeEventListener('mousedown', onDocMouseDown);
      document.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onScroll, true);
    };
  }, [open]);

  const current = options.find((o) => o.value === value);

  return (
    <div className="cselect" ref={wrapRef} style={{ width }}>
      <button
        ref={btnRef}
        type="button"
        className={`cselect-btn ${open ? 'open' : ''}`}
        aria-label={ariaLabel}
        aria-expanded={open}
        onClick={() => {
          if (open) {
            setOpen(false);
          } else {
            const pos = computePos();
            if (pos) {
              setMenuPos(pos);
              setOpen(true);
            }
          }
        }}
      >
        <span className="cselect-val">
          {current?.color && <span className="dot" style={{ background: current.color }} />}
          <span className="cselect-label">{current?.label ?? placeholder}</span>
        </span>
        <ChevronDown size={13} className="cselect-chev" />
      </button>

      {open &&
        menuPos &&
        createPortal(
          <div
            ref={menuRef}
            className="cselect-menu"
            role="listbox"
            style={{ position: 'fixed', ...menuPos }}
          >
            {options.map((opt) => {
              const active = opt.value === value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={`cselect-opt ${active ? 'active' : ''}`}
                  onClick={() => {
                    onChange(opt.value);
                    setOpen(false);
                  }}
                >
                  <span className="cselect-val">
                    {opt.color && <span className="dot" style={{ background: opt.color }} />}
                    <span className="cselect-label">{opt.label}</span>
                  </span>
                  {active && <Check size={13} style={{ color: 'var(--accent)', flexShrink: 0 }} />}
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </div>
  );
}

