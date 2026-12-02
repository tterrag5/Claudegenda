import { useMemo, useState } from 'react';
import { ChevronLeft, ChevronRight, Plus } from 'lucide-react';
import type { Group, ScheduleItem, Task } from '../types';
import {
  addDaysIso,
  fmtDateNice,
  fmtTime,
  formatIsoDate,
  parseIsoDate,
  dayTagsForDate,
  scheduleItemsForDate,
  tasksForDate,
  todayIso,
} from '../utils';
import { Select } from './Select';

interface CalendarCardProps {
  tasks: Task[];
  schedule: ScheduleItem[];
  groups: Group[];
  selectedDate: string;
  onSelectDate: (iso: string) => void;
  onToggleTask: (id: string, completed: boolean) => void;
  onEditTask: (task: Task) => void;
  onEditSchedule: (item: ScheduleItem) => void;
  onAddToDate: (iso: string) => void;
  /** `'all'` or a group id; shared with the task list. */
  groupFilter: string;
  onGroupFilter: (value: string) => void;
}

/** Month calendar with each day's items and day tags, filtered by group. Click a day to pick it, an item to open it. */
export function CalendarCard({
  tasks,
  schedule,
  groups,
  selectedDate,
  onSelectDate,
  onToggleTask,
  onEditTask,
  onEditSchedule,
  onAddToDate,
  groupFilter,
  onGroupFilter: setGroupFilter,
}: CalendarCardProps) {
  const today = todayIso();
  const [view, setView] = useState<'month' | 'week'>('month');
  const [cursorIso, setCursorIso] = useState(today);

  const groupMap = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);

  const groupOptions = useMemo(
    () => [
      { value: 'all', label: 'All groups' },
      ...groups.map((g) => ({ value: g.id, label: g.name, color: g.color })),
    ],
    [groups],
  );

  const filteredTasks = useMemo(
    () =>
      groupFilter === 'all'
        ? tasks
        : tasks.filter((t) => t.groupId === groupFilter),
    [tasks, groupFilter],
  );

  const filteredSchedule = useMemo(
    () =>
      groupFilter === 'all'
        ? schedule
        : schedule.filter((s) => s.groupId === groupFilter),
    [schedule, groupFilter],
  );

  const monthData = useMemo(() => {
    const cur = parseIsoDate(cursorIso);
    const year = cur.getFullYear();
    const month = cur.getMonth();
    const first = new Date(year, month, 1);
    const last = new Date(year, month + 1, 0);
    const startOffset = first.getDay();
    const totalDays = startOffset + last.getDate();
    const rows = Math.ceil(totalDays / 7);
    const start = new Date(year, month, 1 - startOffset);
    const cells: { iso: string; day: number; inMonth: boolean }[] = [];
    for (let i = 0; i < rows * 7; i++) {
      const d = new Date(start);
      d.setDate(start.getDate() + i);
      cells.push({
        iso: formatIsoDate(d),
        day: d.getDate(),
        inMonth: d.getMonth() === month,
      });
    }
    const label = first.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
    return { cells, label };
  }, [cursorIso]);

  const weekData = useMemo(() => {
    const cur = parseIsoDate(cursorIso);
    const sun = new Date(cur);
    sun.setDate(cur.getDate() - cur.getDay());
    const days = Array.from({ length: 7 }, (_, i) => {
      const d = new Date(sun);
      d.setDate(sun.getDate() + i);
      return {
        iso: formatIsoDate(d),
        label: d.toLocaleDateString(undefined, { weekday: 'short', day: 'numeric' }),
      };
    });
    const firstLabel = parseIsoDate(days[0].iso).toLocaleDateString(undefined, {
      month: 'short',
      day: 'numeric',
    });
    const lastLabel = parseIsoDate(days[6].iso).toLocaleDateString(undefined, {
      month: 'short',
      day: 'numeric',
    });
    return { days, label: `${firstLabel} – ${lastLabel}` };
  }, [cursorIso]);

  const step = (dir: -1 | 1) => {
    if (view === 'month') {
      const d = parseIsoDate(cursorIso);
      d.setDate(1);
      d.setMonth(d.getMonth() + dir);
      setCursorIso(formatIsoDate(d));
    } else {
      setCursorIso(addDaysIso(cursorIso, dir * 7));
    }
  };

  const isCurrentPeriod =
    view === 'month'
      ? cursorIso.slice(0, 7) === today.slice(0, 7)
      : weekData.days.some((d) => d.iso === today);

  const selectedTasks = tasksForDate(filteredTasks, selectedDate);
  const selectedSchedule = scheduleItemsForDate(filteredSchedule, selectedDate);

  return (
    <div className="card" style={{ flex: 1, gap: 10 }}>
      {/* Fixed header: arrows + Today on the left stay anchored; title fills remaining flex space */}
      <div className="cal-header">
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
          <button className="btn btn-icon" onClick={() => step(-1)} title="Previous">
            <ChevronLeft size={14} />
          </button>
          <button className="btn btn-icon" onClick={() => step(1)} title="Next">
            <ChevronRight size={14} />
          </button>
          <button
            className="btn"
            style={{ padding: '4px 9px', fontSize: 12 }}
            disabled={isCurrentPeriod && selectedDate === today}
            onClick={() => {
              setCursorIso(today);
              onSelectDate(today);
            }}
          >
            Today
          </button>
          <span
            style={{
              fontWeight: 700,
              fontSize: 14.5,
              marginLeft: 4,
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {view === 'month' ? monthData.label : weekData.label}
          </span>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexShrink: 0 }}>
          <Select
            value={groupFilter}
            options={groupOptions}
            onChange={setGroupFilter}
            width={136}
            ariaLabel="Filter by group"
          />

          <div className="seg">
            <button
              className={view === 'month' ? 'active' : ''}
              style={{ width: 60, padding: '4px 0', textAlign: 'center' }}
              onClick={() => setView('month')}
            >
              Month
            </button>
            <button
              className={view === 'week' ? 'active' : ''}
              style={{ width: 60, padding: '4px 0', textAlign: 'center' }}
              onClick={() => setView('week')}
            >
              Week
            </button>
          </div>
        </div>
      </div>

      {view === 'month' ? (
        <>
          <div className="cal-weekdays">
            <div>Sun</div>
            <div>Mon</div>
            <div>Tue</div>
            <div>Wed</div>
            <div>Thu</div>
            <div>Fri</div>
            <div>Sat</div>
          </div>

          <div className="cal-month-grid">
            {monthData.cells.map((cell) => {
              const dayTasks = tasksForDate(filteredTasks, cell.iso);
              const daySched = scheduleItemsForDate(filteredSchedule, cell.iso).filter(
                (s) => s.kind !== 'class',
              );
              const chips = [
                ...daySched.map((s) => ({
                  id: `${s.id}-${cell.iso}`,
                  label: s.title,
                  color: (s.groupId && groupMap.get(s.groupId)?.color) || 'var(--accent)',
                  done: false,
                  open: () => onEditSchedule(s),
                })),
                ...dayTasks.map((t) => ({
                  id: `${t.id}-${cell.iso}`,
                  label: t.title,
                  color: (t.groupId && groupMap.get(t.groupId)?.color) || 'var(--accent)',
                  done: t.completed,
                  open: () => onEditTask(t),
                })),
              ];
              const maxShow = 3;
              const extra = chips.length - maxShow;
              return (
                <div
                  key={cell.iso}
                  className={[
                    'cal-cell',
                    !cell.inMonth ? 'other' : '',
                    cell.iso === today ? 'today' : '',
                    cell.iso === selectedDate ? 'selected' : '',
                  ]
                    .filter(Boolean)
                    .join(' ')}
                  onClick={() => onSelectDate(cell.iso)}
                >
                  <div className="cal-day-head">
                    <span>{cell.day}</span>
                    {dayTagsForDate(filteredSchedule, cell.iso).map((t) => (
                      <span key={t.id} className="day-tag" title={t.title}>
                        {t.title}
                      </span>
                    ))}
                  </div>
                  {chips.slice(0, maxShow).map((c) => (
                    <button
                      type="button"
                      key={c.id}
                      className={`cal-chip cal-chip-btn ${c.done ? 'done' : ''}`}
                      style={{ borderLeftColor: c.color }}
                      title={c.label}
                      onClick={(e) => {
                        e.stopPropagation();
                        onSelectDate(cell.iso);
                        c.open();
                      }}
                    >
                      {c.label}
                    </button>
                  ))}
                  {extra > 0 && (
                    <span style={{ fontSize: 10.5, color: 'var(--muted)', paddingLeft: 4 }}>
                      +{extra} more
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </>
      ) : (
        <div className="cal-week-grid">
          {weekData.days.map((d) => {
            const dayTasks = tasksForDate(filteredTasks, d.iso);
            const daySched = scheduleItemsForDate(filteredSchedule, d.iso);
            return (
              <div
                key={d.iso}
                className={[
                  'cal-week-col',
                  d.iso === today ? 'today' : '',
                  d.iso === selectedDate ? 'selected' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => onSelectDate(d.iso)}
              >
                <div className="cal-week-head">
                  {d.label}
                  {dayTagsForDate(filteredSchedule, d.iso).map((t) => (
                    <span key={t.id} className="day-tag" title={t.title}>
                      {t.title}
                    </span>
                  ))}
                </div>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 4, overflowY: 'auto' }}>
                  {daySched.map((s) => (
                    <div
                      key={`${s.id}-${d.iso}`}
                      className="cal-chip"
                      style={{
                        borderLeftColor:
                          (s.groupId && groupMap.get(s.groupId)?.color) || 'var(--accent)',
                      }}
                      title={
                        s.startTime
                          ? `${s.title} (${fmtTime(s.startTime)}–${fmtTime(s.endTime)})`
                          : `${s.title} (All day)`
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        onEditSchedule(s);
                      }}
                    >
                      {s.startTime && (
                        <span style={{ color: 'var(--muted)', marginRight: 4 }}>
                          {s.startTime}
                        </span>
                      )}
                      {s.title}
                    </div>
                  ))}
                  {dayTasks.map((t) => (
                    <div
                      key={`${t.id}-${d.iso}`}
                      className={`cal-chip ${t.completed ? 'done' : ''}`}
                      style={{
                        borderLeftColor:
                          (t.groupId && groupMap.get(t.groupId)?.color) || 'var(--accent)',
                      }}
                      title={t.title}
                      onClick={(e) => {
                        e.stopPropagation();
                        onEditTask(t);
                      }}
                    >
                      {t.title}
                    </div>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Selected Day Detail Bar */}
      <div className="day-detail">
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            marginBottom: 6,
          }}
        >
          <span style={{ fontWeight: 700, fontSize: 12.5 }}>
            {fmtDateNice(selectedDate)}
            {selectedDate === today ? ' (Today)' : ''}
            {dayTagsForDate(filteredSchedule, selectedDate).map((t) => (
              <span key={t.id} className="day-tag" title={t.title}>
                {t.title}
              </span>
            ))}
          </span>
          <button
            className="btn"
            style={{ padding: '3px 8px', fontSize: 11.5 }}
            onClick={() => onAddToDate(selectedDate)}
          >
            <Plus size={12} /> Add to day
          </button>
        </div>

        {selectedSchedule.length === 0 && selectedTasks.length === 0 ? (
          <div style={{ fontSize: 12, color: 'var(--muted)' }}>Nothing scheduled on this day.</div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            {selectedSchedule.map((s) => (
              <div
                key={s.id}
                onClick={() => onEditSchedule(s)}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  fontSize: 12,
                  cursor: 'pointer',
                  padding: '2px 4px',
                  borderRadius: 5,
                }}
              >
                <span
                  className="dot"
                  style={{
                    background:
                      (s.groupId && groupMap.get(s.groupId)?.color) || 'var(--accent)',
                  }}
                />
                <span style={{ color: 'var(--muted)', flexShrink: 0 }}>
                  {s.startTime ? `${fmtTime(s.startTime)}–${fmtTime(s.endTime)}` : 'All day'}
                </span>
                <span style={{ fontWeight: 500 }}>{s.title}</span>
              </div>
            ))}
            {selectedTasks.map((t) => (
              <div
                key={t.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  fontSize: 12,
                  padding: '2px 4px',
                }}
              >
                <input
                  type="checkbox"
                  checked={t.completed}
                  onChange={(e) => onToggleTask(t.id, e.target.checked)}
                  style={{ accentColor: 'var(--accent)', cursor: 'pointer' }}
                />
                <span
                  onClick={() => onEditTask(t)}
                  style={{
                    cursor: 'pointer',
                    textDecoration: t.completed ? 'line-through' : 'none',
                    opacity: t.completed ? 0.6 : 1,
                  }}
                >
                  {t.title}
                  {t.startTime ? ` · ${fmtTime(t.startTime)}` : ''}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
