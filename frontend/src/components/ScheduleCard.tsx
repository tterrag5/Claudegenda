import { useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import { Bell, ChevronLeft, ChevronRight, Repeat, Sparkles } from 'lucide-react';
import type { Group, ScheduleItem, Suggestion, Task } from '../types';
import {
  addDaysIso,
  addMinutesHm,
  dayTagsForDate,
  fmtDateNice,
  overlapColumns,
  fmtTime,
  hmToMin,
  scheduleItemsForDate,
  tasksForDate,
  todayIso,
} from '../utils';
import { useClampScroll } from '../useClampScroll';

interface ScheduleCardProps {
  dateIso: string;
  onChangeDate: (iso: string) => void;
  mode: 'list' | 'timeline';
  onChangeMode: (mode: 'list' | 'timeline') => void;
  tasks: Task[];
  schedule: ScheduleItem[];
  groups: Group[];
  plannerSuggestions: Suggestion[];
  planning: boolean;
  planError?: string;
  onPlanDay: () => void;
  onAcceptSuggestion: (id: string) => void;
  onDismissSuggestion: (id: string) => void;
  onEditSchedule: (item: ScheduleItem) => void;
  onEditTask: (task: Task) => void;
}

interface Entry {
  id: string;
  title: string;
  startTime: string;
  endTime: string;
  allDay: boolean;
  subtitle: string;
  color: string;
  notify: boolean;
  repeats: boolean;
  onClick: () => void;
}

/** The picked day's schedule, as a list or a 24-hour timeline. Overlapping events sit side by side. */
export function ScheduleCard({
  dateIso,
  onChangeDate,
  mode,
  onChangeMode,
  tasks,
  schedule,
  groups,
  plannerSuggestions,
  planning,
  planError,
  onPlanDay,
  onAcceptSuggestion,
  onDismissSuggestion,
  onEditSchedule,
  onEditTask,
}: ScheduleCardProps) {
  const today = todayIso();
  const groupMap = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);

  const untimedOpenTasks = tasks.filter((t) => !t.completed && !t.startTime);

  const entries: Entry[] = useMemo(() => {
    const list: Entry[] = [];
    for (const s of scheduleItemsForDate(schedule, dateIso)) {
      const grp = s.groupId ? groupMap.get(s.groupId) : undefined;
      list.push({
        id: s.id,
        title: s.title,
        startTime: s.startTime,
        endTime: s.endTime,
        allDay: !s.startTime,
        subtitle: grp ? `${grp.name} · ${s.kind}` : s.kind,
        color: grp?.color || 'var(--accent)',
        notify: s.notify,
        repeats: Boolean(s.repeatRule || (s.weekdays && s.weekdays.length > 0)),
        onClick: () => onEditSchedule(s),
      });
    }
    for (const t of tasksForDate(tasks, dateIso)) {
      if (!t.completed && t.startTime) {
        const grp = t.groupId ? groupMap.get(t.groupId) : undefined;
        list.push({
          id: t.id,
          title: t.title,
          startTime: t.startTime,
          endTime: addMinutesHm(t.startTime, t.durationMin ?? 45),
          allDay: false,
          subtitle: grp ? `${grp.name} · task` : 'task',
          color: grp?.color || 'var(--accent)',
          notify: t.notify,
          repeats: Boolean(t.repeatRule),
          onClick: () => onEditTask(t),
        });
      }
    }
    return list.sort((a, b) => {
      if (a.allDay !== b.allDay) return a.allDay ? -1 : 1;
      return a.startTime.localeCompare(b.startTime);
    });
  }, [schedule, tasks, dateIso, groupMap, onEditSchedule, onEditTask]);

  const allDayEntries = entries.filter((e) => e.allDay);
  const timedEntries = entries.filter((e) => !e.allDay);
  const columns = overlapColumns(
    timedEntries.map((e) => {
      const start = hmToMin(e.startTime);
      return { start, end: Math.max(start + 24, hmToMin(e.endTime)) };
    }),
  );

  const dayPlans = plannerSuggestions.filter(
    (s) => s.state === 'pending' && s.payload?.date === dateIso,
  );

  const now = new Date();
  const nowHm = `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`;
  const nowMin = hmToMin(nowHm);
  const showNow = dateIso === today;
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const firstStart = timedEntries.length ? Math.min(...timedEntries.map((e) => hmToMin(e.startTime))) : null;

  // Reset scroll to the top when opening or switching days in List view, and clamp after any
  // render so WebKit doesn't keep an out-of-range scrollTop when content shrinks.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (mode === 'list') el.scrollTop = 0;
  }, [mode, dateIso]);
  useClampScroll(scrollRef);

  // The timeline covers the whole day; open it just before the first event, or around now on
  // today (whichever is earlier), else at 7 AM.
  useEffect(() => {
    const el = scrollRef.current;
    const wrap = wrapRef.current;
    if (mode !== 'timeline' || !el || !wrap) return;
    const marks = [firstStart ?? 7 * 60, ...(showNow ? [nowMin - 60] : [])];
    const target = Math.max(0, Math.min(...marks) - 20);
    const wrapTop = wrap.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop;
    el.scrollTop = wrapTop + target;
    // Only when the day or view changes, not on every clock tick.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dateIso, mode, firstStart]);

  return (
    <div className="card" style={{ flex: 1, gap: 10 }}>
      {/* Fixed-position arrows on the left so clicking never shifts them */}
      <div className="card-header">
        <div style={{ display: 'flex', alignItems: 'center', gap: 5, minWidth: 0, flex: 1 }}>
          <button
            className="btn btn-icon"
            onClick={() => onChangeDate(addDaysIso(dateIso, -1))}
            title="Previous day"
          >
            <ChevronLeft size={13} />
          </button>
          <button
            className="btn btn-icon"
            onClick={() => onChangeDate(addDaysIso(dateIso, 1))}
            title="Next day"
          >
            <ChevronRight size={13} />
          </button>
          <span
            className="card-title"
            style={{
              marginLeft: 3,
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {dateIso === today ? "Today's Schedule" : fmtDateNice(dateIso)}
          </span>
        </div>

        <div className="seg">
          <button
            className={mode === 'list' ? 'active' : ''}
            style={{ width: 50, padding: '4px 0', textAlign: 'center' }}
            onClick={() => onChangeMode('list')}
          >
            List
          </button>
          <button
            className={mode === 'timeline' ? 'active' : ''}
            style={{ width: 68, padding: '4px 0', textAlign: 'center' }}
            onClick={() => onChangeMode('timeline')}
          >
            Timeline
          </button>
        </div>
      </div>

      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, minHeight: 28 }}>
        <span style={{ fontSize: 12, color: 'var(--muted)', whiteSpace: 'nowrap' }}>
          {fmtDateNice(dateIso)}
          {dayTagsForDate(schedule, dateIso).map((t) => (
            <span key={t.id} className="day-tag" title={t.title}>
              {t.title}
            </span>
          ))}
          {dateIso !== today && (
            <button
              className="btn-ghost"
              style={{
                marginLeft: 6,
                fontSize: 11.5,
                padding: '1px 6px',
                cursor: 'pointer',
                color: 'var(--accent)',
                borderRadius: 4,
              }}
              onClick={() => onChangeDate(today)}
            >
              Today
            </button>
          )}
        </span>

        {untimedOpenTasks.length > 0 && dateIso === today && (
          <button
            className="btn"
            style={{
              padding: '4px 9px',
              fontSize: 11.5,
              width: 96,
              justifyContent: 'center',
            }}
            onClick={onPlanDay}
            disabled={planning}
            title="Suggest study blocks in today's open gaps"
          >
            <Sparkles size={12} /> {planning ? 'Planning…' : 'Plan'}
          </button>
        )}
      </div>

      {planError && (
        <div style={{ fontSize: 12, color: 'var(--danger)', flexShrink: 0 }}>
          {planError}
        </div>
      )}

      {/* All-day events banner (shown in both List & Timeline modes) */}
      {allDayEntries.length > 0 && mode === 'timeline' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4, flexShrink: 0 }}>
          {allDayEntries.map((e) => (
            <div
              key={e.id}
              className="sched-block"
              style={{ borderLeftColor: e.color, padding: '5px 8px' }}
              onClick={e.onClick}
            >
              <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 12 }}>
                <span style={{ fontWeight: 600 }}>{e.title}</span>
                <span style={{ color: 'var(--muted)' }}>All day</span>
              </div>
            </div>
          ))}
        </div>
      )}

      <div className="card-scroll" key={mode} ref={scrollRef}>
        {mode === 'list' ? (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            {entries.length === 0 && dayPlans.length === 0 ? (
              <div style={{ color: 'var(--muted)', fontSize: 12.5, padding: '12px 4px' }}>
                No classes, shifts, or events on this day.
              </div>
            ) : (
              entries.map((e) => (
                <div
                  key={e.id}
                  className="sched-block"
                  style={{ borderLeftColor: e.color }}
                  onClick={e.onClick}
                >
                  <div style={{ display: 'flex', justifyContent: 'space-between', gap: 8 }}>
                    <span style={{ fontWeight: 600, fontSize: 13 }}>{e.title}</span>
                    <span style={{ fontSize: 11.5, color: 'var(--muted)', whiteSpace: 'nowrap' }}>
                      {e.allDay ? 'All day' : `${fmtTime(e.startTime)}–${fmtTime(e.endTime)}`}
                    </span>
                  </div>
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      fontSize: 11.5,
                      color: 'var(--muted)',
                      marginTop: 2,
                    }}
                  >
                    <span>{e.subtitle}</span>
                    <span style={{ display: 'inline-flex', gap: 5, alignItems: 'center' }}>
                      {e.repeats && <Repeat size={11} />}
                      {e.notify && <Bell size={11} />}
                    </span>
                  </div>
                </div>
              ))
            )}

            {dayPlans.map((s) => (
              <div key={s.id} className="sched-sugg">
                <div style={{ display: 'flex', justifyContent: 'space-between', gap: 8 }}>
                  <span style={{ fontWeight: 600, fontSize: 12.5 }}>
                    ✦ {String(s.payload.title || 'Suggested block')}
                  </span>
                  <span style={{ fontSize: 11.5, color: 'var(--muted)', whiteSpace: 'nowrap' }}>
                    {fmtTime(s.payload.startTime)}–{fmtTime(s.payload.endTime)}
                  </span>
                </div>
                {s.evidence && (
                  <div style={{ fontSize: 11.5, color: 'var(--muted)', marginTop: 2 }}>
                    {s.evidence}
                  </div>
                )}
                <div style={{ display: 'flex', gap: 6, marginTop: 8 }}>
                  <button
                    className="btn btn-primary"
                    style={{ padding: '3px 10px', fontSize: 11.5 }}
                    onClick={() => onAcceptSuggestion(s.id)}
                  >
                    Accept
                  </button>
                  <button
                    className="btn"
                    style={{ padding: '3px 10px', fontSize: 11.5 }}
                    onClick={() => onDismissSuggestion(s.id)}
                  >
                    Dismiss
                  </button>
                </div>
              </div>
            ))}
          </div>
        ) : (
          <div className="timeline-wrap" ref={wrapRef}>
            {Array.from({ length: 24 }, (_, idx) => {
              const hour = idx;
              const label =
                hour === 0 ? '12 AM' : hour === 12 ? '12 PM' : hour > 12 ? `${hour - 12} PM` : `${hour} AM`;
              return (
                <div key={hour} className="timeline-hour" style={{ top: idx * 60 }}>
                  <span className="timeline-hour-label">{label}</span>
                </div>
              );
            })}

            {showNow && (
              <div
                style={{
                  position: 'absolute',
                  left: 46,
                  right: 0,
                  top: nowMin,
                  height: 2,
                  background: 'var(--danger)',
                  zIndex: 3,
                  pointerEvents: 'none',
                }}
              />
            )}

            {timedEntries.map((e, i) => {
              const top = hmToMin(e.startTime);
              const height = Math.max(24, hmToMin(e.endTime) - hmToMin(e.startTime));
              const { col, cols } = columns[i];
              return (
                <div
                  key={e.id}
                  className="timeline-item"
                  style={{
                    top,
                    height,
                    borderLeftColor: e.color,
                    // Overlapping events sit side by side (54px = hour labels + right gap).
                    left: `calc(50px + (100% - 54px) * ${col} / ${cols})`,
                    width: `calc((100% - 54px) / ${cols} - ${cols > 1 ? 3 : 0}px)`,
                    right: 'auto',
                  }}
                  onClick={e.onClick}
                  title={`${e.title} (${fmtTime(e.startTime)}–${fmtTime(e.endTime)})`}
                >
                  <div style={{ fontWeight: 600, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                    {e.title}
                  </div>
                  {height >= 38 && (
                    <div style={{ fontSize: 10.5, color: 'var(--muted)' }}>
                      {fmtTime(e.startTime)}–{fmtTime(e.endTime)}
                    </div>
                  )}
                </div>
              );
            })}

            {dayPlans.map((s) => {
              const st = String(s.payload.startTime || '16:00');
              const et = String(s.payload.endTime || '17:00');
              const top = hmToMin(st);
              const height = Math.max(36, hmToMin(et) - hmToMin(st));
              return (
                <div
                  key={s.id}
                  className="timeline-item"
                  style={{
                    top,
                    height,
                    border: '1.5px dashed var(--accent)',
                    background: 'var(--accent-soft)',
                  }}
                >
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 4 }}>
                    <span style={{ fontWeight: 600, fontSize: 11.5 }}>
                      ✦ {String(s.payload.title || 'Block')}
                    </span>
                    <div style={{ display: 'flex', gap: 4 }}>
                      <button
                        className="btn btn-primary"
                        style={{ padding: '1px 6px', fontSize: 10.5 }}
                        onClick={() => onAcceptSuggestion(s.id)}
                      >
                        ✓
                      </button>
                      <button
                        className="btn"
                        style={{ padding: '1px 6px', fontSize: 10.5 }}
                        onClick={() => onDismissSuggestion(s.id)}
                      >
                        ×
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
