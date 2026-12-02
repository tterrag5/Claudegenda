import { useEffect, useRef, useState } from 'react';
import {
  ChevronDown,
  Maximize2,
  Minimize2,
  Moon,
  Plus,
  RefreshCw,
  Settings,
  Sun,
  X,
} from 'lucide-react';
import type { ChecksStatus } from '../types';
import { api, isTauri } from '../api';
import { fmtDateNice, todayIso } from '../utils';

interface TopBarProps {
  theme: 'dark' | 'light';
  fakeMode?: boolean;
  onToggleTheme: () => void;
  onOpenAdd: () => void;
  pendingReviewCount: number;
  onOpenReview: () => void;
  onOpenSettings: () => void;
  checks: ChecksStatus | null;
  onRunCheck: () => void;
  onSaveCheckTimes: (times: string[]) => Promise<void>;
}

/** Top bar: Check (with check times and status), Review, Add, theme and Settings. */
export function TopBar({
  theme,
  fakeMode,
  onToggleTheme,
  onOpenAdd,
  pendingReviewCount,
  onOpenReview,
  onOpenSettings,
  checks,
  onRunCheck,
  onSaveCheckTimes,
}: TopBarProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [newTime, setNewTime] = useState('08:00');
  const [isFullscreen, setIsFullscreen] = useState(false);
  const popRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (popRef.current && !popRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', onDocClick);
    return () => document.removeEventListener('mousedown', onDocClick);
  }, []);

  const times = checks?.times ?? [];
  const lastRun = checks?.runs?.[0];
  const lastLabel = lastRun
    ? new Date(lastRun.startedAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
    : 'Never';

  const toggleAuto = async (on: boolean) => {
    await onSaveCheckTimes(on ? ['08:00', '14:00'] : []);
  };

  const addTime = async () => {
    if (!newTime) return;
    await onSaveCheckTimes([...times, newTime]);
  };

  const removeTime = async (t: string) => {
    await onSaveCheckTimes(times.filter((x) => x !== t));
  };

  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="topbar-left" data-tauri-drag-region>
        <span className="brand" data-tauri-drag-region>
          Agenda
        </span>
        <span className="today-label" data-tauri-drag-region>
          {fmtDateNice(todayIso())}
        </span>
        {fakeMode && (
          <span
            style={{
              fontSize: 11,
              fontWeight: 600,
              padding: '2px 7px',
              borderRadius: 6,
              background: 'rgba(245, 158, 11, 0.16)',
              color: 'var(--warn)',
              border: '1px solid var(--warn)',
            }}
            title="Launched with --fake-ai; AI answers are mocked"
          >
            Fake AI mode
          </span>
        )}
      </div>

      <div className="topbar-actions">
        <button className="btn btn-primary" onClick={onOpenAdd}>
          <Plus size={14} /> Add
        </button>

        {pendingReviewCount > 0 && (
          <button className="btn btn-warn" onClick={onOpenReview}>
            Review ({pendingReviewCount})
          </button>
        )}

        <div className="popover-wrap" ref={popRef}>
          <div style={{ display: 'inline-flex' }}>
            <button
              className="btn"
              style={{
                borderTopRightRadius: 0,
                borderBottomRightRadius: 0,
                width: 112,
                justifyContent: 'center',
              }}
              onClick={onRunCheck}
              disabled={checks?.running}
              title="Check email & calendar feeds now"
            >
              <RefreshCw size={13} className={checks?.running ? 'spin' : ''} />
              {checks?.running ? 'Checking…' : 'Check'}
            </button>
            <button
              className="btn"
              style={{
                borderTopLeftRadius: 0,
                borderBottomLeftRadius: 0,
                borderLeft: 0,
                padding: '6px 6px',
              }}
              onClick={() => setMenuOpen((o) => !o)}
              title="Auto-check schedule"
              aria-label="Auto-check schedule"
            >
              <ChevronDown size={13} />
            </button>
          </div>

          {menuOpen && (
            <div className="popover">
              <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 8 }}>
                <span style={{ fontWeight: 600, fontSize: 12.5 }}>Checks</span>
                <span style={{ fontSize: 11.5, color: 'var(--muted)' }}>Last: {lastLabel}</span>
              </div>
              <label
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  marginBottom: 8,
                  fontSize: 12.5,
                  cursor: 'pointer',
                }}
              >
                <span>Check automatically</span>
                <input
                  type="checkbox"
                  checked={times.length > 0}
                  onChange={(e) => toggleAuto(e.target.checked)}
                />
              </label>

              {times.length > 0 && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                  <div className="chip-row">
                    {times.map((t) => (
                      <span key={t} className="chip-btn" style={{ cursor: 'default' }}>
                        {t}
                        <button
                          onClick={() => removeTime(t)}
                          style={{
                            border: 0,
                            background: 'transparent',
                            padding: 0,
                            cursor: 'pointer',
                            color: 'var(--muted)',
                            display: 'inline-flex',
                          }}
                          title="Remove time"
                        >
                          <X size={12} />
                        </button>
                      </span>
                    ))}
                  </div>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <input
                      type="time"
                      className="input"
                      value={newTime}
                      onChange={(e) => setNewTime(e.target.value)}
                      style={{ padding: '4px 8px', fontSize: 12 }}
                    />
                    <button className="btn" onClick={addTime}>
                      Add
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}
        </div>

        <button
          className="btn btn-icon"
          onClick={onToggleTheme}
          title={theme === 'dark' ? 'Switch to Warm Paper' : 'Switch to Calm Dark'}
          aria-label="Toggle theme"
        >
          {theme === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
        </button>

        <button
          className="btn btn-icon"
          onClick={onOpenSettings}
          title="Settings"
          aria-label="Settings"
        >
          <Settings size={14} />
        </button>

        {isTauri() && (
          <div style={{ display: 'inline-flex', gap: 2, marginLeft: 4 }}>
            <button
              className="btn btn-icon btn-ghost"
              onClick={async () => {
                const next = await api.winToggleFullscreen();
                setIsFullscreen(next);
              }}
              title={isFullscreen ? 'Exit fullscreen' : 'Fullscreen'}
              aria-label={isFullscreen ? 'Exit fullscreen' : 'Fullscreen'}
            >
              {isFullscreen ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
            </button>
            <button
              className="btn btn-icon btn-ghost"
              onClick={() => api.winHide()}
              title="Hide to tray"
              aria-label="Hide to tray"
            >
              <X size={13} />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}

