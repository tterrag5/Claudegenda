import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import type { Group, Task } from '../types';
import { daysBetweenIso, fmtDateNice, fmtTime, nextRepeatIso, todayIso, weekdayShort } from '../utils';

interface TodayCardProps {
  tasks: Task[];
  groups: Group[];
  /** The calendar's group filter: `'all'` or a group id. */
  groupFilter: string;
  onToggleTask: (id: string, completed: boolean) => void;
  onEditTask: (task: Task) => void;
}

const SOON_DAYS = 7;
const OLDER_THAN_DAYS = 30;
const DONE_DAYS = 14;
const DAY_MS = 24 * 60 * 60 * 1000;

type SectionId = 'late' | 'soon' | 'later' | 'older' | 'undated' | 'done';

const DEFAULT_OPEN: Record<SectionId, boolean> = {
  late: true,
  soon: true,
  later: false,
  older: false,
  undated: false,
  done: false,
};

const STORE_KEY = 'agenda.taskSections';

function loadOpen(): Record<SectionId, boolean> {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (raw) return { ...DEFAULT_OPEN, ...JSON.parse(raw) };
  } catch {
    // Storage can be unavailable; the defaults are fine.
  }
  return DEFAULT_OPEN;
}

interface Due {
  task: Task;
  /** The date that counts: the due date, or a repeating task's next occurrence. */
  due: string;
  /** Days from today; negative when late. */
  diff: number;
}

function byDue(a: Due, b: Due): number {
  if (a.due !== b.due) return a.due.localeCompare(b.due);
  const at = a.task.startTime || '99:99';
  const bt = b.task.startTime || '99:99';
  if (at !== bt) return at.localeCompare(bt);
  return a.task.title.localeCompare(b.task.title);
}

function plural(n: number, word: string) {
  return `${n} ${word}${n === 1 ? '' : 's'}`;
}

function monthDay(iso: string) {
  return fmtDateNice(iso).replace(/^\w+,?\s*/, '');
}

/** Short, relative "when" for a task row. */
function whenLabel(d: Due): { text: string; tone?: 'danger' | 'accent' } {
  if (d.diff < 0) return { text: `${plural(-d.diff, 'day')} late · ${monthDay(d.due)}`, tone: 'danger' };
  if (d.diff === 0) return { text: 'Today', tone: 'accent' };
  if (d.diff === 1) return { text: 'Tomorrow', tone: 'accent' };
  if (d.diff < SOON_DAYS) return { text: `${weekdayShort(d.due)} · ${monthDay(d.due)}` };
  return { text: `${monthDay(d.due)} · in ${plural(d.diff, 'day')}` };
}

/** Task list in collapsible sections (late, due soon, due later, no date, done), following the group filter. */
export function TodayCard({ tasks, groups, groupFilter, onToggleTask, onEditTask }: TodayCardProps) {
  const [open, setOpen] = useState<Record<SectionId, boolean>>(loadOpen);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const today = todayIso();
  const groupMap = new Map(groups.map((g) => [g.id, g]));
  const repeats = (t: Task) => Boolean(t.repeatRule && t.repeatRule !== 'none');

  const toggle = (id: SectionId) =>
    setOpen((prev) => {
      const next = { ...prev, [id]: !prev[id] };
      try {
        localStorage.setItem(STORE_KEY, JSON.stringify(next));
      } catch {
        // Not remembered this time; harmless.
      }
      return next;
    });

  const shown = tasks.filter((t) => groupFilter === 'all' || t.groupId === groupFilter);
  const openTasks = shown.filter((t) => !t.completed);

  const dated: Due[] = openTasks
    .filter((t) => t.dueDate)
    .map((t) => {
      // A repeating task is never late: it shows its next occurrence.
      const due =
        repeats(t) && t.dueDate! < today
          ? nextRepeatIso(t.dueDate!, t.repeatRule, today) ?? t.dueDate!
          : t.dueDate!;
      return { task: t, due, diff: daysBetweenIso(today, due) };
    })
    .sort(byDue);

  const late = dated.filter((d) => d.diff < 0 && d.diff >= -OLDER_THAN_DAYS);
  const older = dated.filter((d) => d.diff < -OLDER_THAN_DAYS);
  const soon = dated.filter((d) => d.diff >= 0 && d.diff <= SOON_DAYS);
  const later = dated.filter((d) => d.diff > SOON_DAYS);
  const undated = openTasks.filter((t) => !t.dueDate).sort((a, b) => a.title.localeCompare(b.title));
  const done = shown
    .filter((t) => t.completed && (t.completedAt ?? 0) >= Date.now() - DONE_DAYS * DAY_MS)
    .sort((a, b) => (b.completedAt ?? 0) - (a.completedAt ?? 0));

  const openCount = openTasks.length;

  // When a section closes and the list gets shorter, WebKit keeps the old scroll offset even
  // after the scrollbar is gone, hiding the top with no way back. Pull it back into range.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const max = Math.max(0, el.scrollHeight - el.clientHeight);
    if (el.scrollTop > max) el.scrollTop = max;
  });

  const row = (t: Task, when?: { text: string; tone?: 'danger' | 'accent' }) => {
    const grp = t.groupId ? groupMap.get(t.groupId) : undefined;
    return (
      <div key={t.id} className={`task-row ${t.completed ? 'done' : ''}`} onClick={() => onEditTask(t)}>
        <input
          type="checkbox"
          className="task-check"
          checked={t.completed}
          onClick={(e) => e.stopPropagation()}
          onChange={(e) => onToggleTask(t.id, e.target.checked)}
        />
        <div style={{ minWidth: 0, flex: 1 }}>
          <div
            style={{
              fontWeight: 500,
              fontSize: 13,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
              textDecoration: t.completed ? 'line-through' : undefined,
            }}
            title={t.title}
          >
            {t.title}
          </div>
          <div className="task-meta">
            {when && (
              <span
                style={{
                  color: when.tone === 'danger' ? 'var(--danger)' : when.tone === 'accent' ? 'var(--accent)' : undefined,
                  fontWeight: when.tone ? 600 : undefined,
                }}
              >
                {when.text}
              </span>
            )}
            {t.startTime && <span>{fmtTime(t.startTime)}</span>}
            {grp && (
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                <span className="dot" style={{ background: grp.color }} />
                {grp.name}
              </span>
            )}
            {repeats(t) && <span>Repeats {t.repeatRule}</span>}
          </div>
        </div>
      </div>
    );
  };

  const section = (id: SectionId, title: string, count: number, body: ReactNode, danger = false) => {
    if (count === 0) return null;
    return (
      <div key={id} className="task-section">
        <button type="button" className="task-section-head" onClick={() => toggle(id)} aria-expanded={open[id]}>
          {open[id] ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          <span style={{ color: danger ? 'var(--danger)' : undefined }}>{title}</span>
          <span className="task-section-count">{count}</span>
        </button>
        {open[id] && <div className="task-section-body">{body}</div>}
      </div>
    );
  };

  return (
    <div className="card" style={{ flex: 1 }}>
      <div className="card-header" style={{ marginBottom: 8 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
          <span className="card-title">Tasks</span>
          <span style={{ fontSize: 11.5, color: 'var(--muted)' }}>({openCount})</span>
        </div>
        {groupFilter !== 'all' && groupMap.get(groupFilter) && (
          <span style={{ fontSize: 11.5, color: 'var(--muted)', display: 'inline-flex', alignItems: 'center', gap: 4 }}>
            <span className="dot" style={{ background: groupMap.get(groupFilter)!.color }} />
            {groupMap.get(groupFilter)!.name} only
          </span>
        )}
      </div>

      <div ref={scrollRef} className="card-scroll" style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
        {openCount === 0 && done.length === 0 ? (
          <div style={{ color: 'var(--muted)', fontSize: 12.5, padding: '12px 4px' }}>
            No tasks. Use + Add or the chat to add some.
          </div>
        ) : (
          <>
            {section('late', 'Late', late.length, late.map((d) => row(d.task, whenLabel(d))), true)}
            {section('soon', 'Due soon', soon.length, soon.map((d) => row(d.task, whenLabel(d))))}
            {section('later', 'Due later', later.length, later.map((d) => row(d.task, whenLabel(d))))}
            {section('undated', 'No due date', undated.length, undated.map((t) => row(t)))}
            {section('older', `Late over ${OLDER_THAN_DAYS} days`, older.length, older.map((d) => row(d.task, whenLabel(d))))}
            {section('done', 'Done', done.length, done.map((t) => row(t)))}
          </>
        )}
      </div>
    </div>
  );
}
