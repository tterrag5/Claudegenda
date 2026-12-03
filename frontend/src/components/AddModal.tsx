import { useRef, useState } from 'react';
import { Sparkles, Trash2, X } from 'lucide-react';
import type { Group, ScheduleItem, Task } from '../types';
import { addDaysIso, todayIso } from '../utils';
import { useClampScroll } from '../useClampScroll';
import { Select } from './Select';

interface AddModalProps {
  groups: Group[];
  initialDate?: string | null;
  editingTask?: Task | null;
  editingSchedule?: ScheduleItem | null;
  onClose: () => void;
  onSaveTask: (task: Task) => Promise<void>;
  onDeleteTask: (id: string) => Promise<void>;
  onSaveSchedule: (item: ScheduleItem) => Promise<void>;
  onDeleteSchedule: (id: string) => Promise<void>;
  /** Hands a request (and any attached files) to the chat window. */
  onAsk: (message: string, files: File[]) => void;
  onOpenGroupsSettings: () => void;
}

const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const REPEAT_OPTIONS = [
  { value: 'none', label: 'Never' },
  { value: 'daily', label: 'Daily' },
  { value: 'weekdays', label: 'Weekdays' },
  { value: 'weekly', label: 'Weekly' },
  { value: 'monthly', label: 'Monthly' },
  { value: 'yearly', label: 'Yearly' },
];

/** Add or edit a task or a schedule item (class, event, time block, day tag). */
export function AddModal({
  groups,
  initialDate,
  editingTask,
  editingSchedule,
  onClose,
  onSaveTask,
  onDeleteTask,
  onSaveSchedule,
  onDeleteSchedule,
  onAsk,
  onOpenGroupsSettings,
}: AddModalProps) {
  const today = todayIso();
  const isEditing = Boolean(editingTask || editingSchedule);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  useClampScroll(bodyRef);

  const [itemKind, setItemKind] = useState<'task' | 'event'>(
    editingSchedule ? 'event' : 'task',
  );
  const [title, setTitle] = useState(
    editingTask?.title ?? editingSchedule?.title ?? '',
  );
  const [date, setDate] = useState<string>(
    editingTask?.dueDate ?? editingSchedule?.date ?? initialDate ?? today,
  );
  const [allDay, setAllDay] = useState<boolean>(
    editingSchedule ? !editingSchedule.startTime : false,
  );
  const [startTime, setStartTime] = useState(
    editingTask?.startTime ?? editingSchedule?.startTime ?? '',
  );
  const [endTime, setEndTime] = useState(editingSchedule?.endTime ?? '10:00');
  const [durationMin, setDurationMin] = useState<string>(
    editingTask?.durationMin ? String(editingTask.durationMin) : '',
  );
  const [groupId, setGroupId] = useState<string>(
    editingTask?.groupId ?? editingSchedule?.groupId ?? '',
  );
  const [repeatRule, setRepeatRule] = useState<string>(
    editingTask?.repeatRule ??
      (editingSchedule?.weekdays?.length
        ? 'weekly'
        : editingSchedule?.repeatRule ?? 'none'),
  );
  const [weekdays, setWeekdays] = useState<string[]>(
    editingSchedule?.weekdays ?? [],
  );
  const [notify, setNotify] = useState<boolean>(
    editingTask?.notify ?? editingSchedule?.notify ?? false,
  );
  const [notes, setNotes] = useState(
    editingTask?.notes ?? editingSchedule?.notes ?? '',
  );

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError('');
    const cleanTitle = title.trim();
    if (!cleanTitle) {
      setError('Enter a title.');
      return;
    }
    setBusy(true);
    try {
      if (itemKind === 'event') {
        const usingWeekdays = repeatRule === 'weekly' && weekdays.length > 0;
        if (!allDay && !startTime) {
          setError('Enter a start time or check "All day".');
          setBusy(false);
          return;
        }
        await onSaveSchedule({
          id: editingSchedule?.id ?? '',
          title: cleanTitle,
          kind: usingWeekdays ? 'class' : editingSchedule?.kind ?? 'event',
          groupId: groupId || null,
          date: usingWeekdays ? null : date || today,
          weekdays: usingWeekdays ? weekdays : null,
          startTime: allDay ? '' : startTime,
          endTime: allDay ? '' : endTime || startTime,
          repeatRule: usingWeekdays || repeatRule === 'none' ? null : repeatRule,
          notify: !allDay && Boolean(startTime) && notify,
          notes: notes.trim() || null,
          sourceKey: editingSchedule?.sourceKey ?? null,
          createdAt: editingSchedule?.createdAt ?? 0,
          updatedAt: 0,
        });
      } else {
        await onSaveTask({
          id: editingTask?.id ?? '',
          title: cleanTitle,
          dueDate: date || null,
          startTime: startTime || null,
          durationMin: durationMin ? Number(durationMin) : null,
          groupId: groupId || null,
          repeatRule: repeatRule === 'none' ? null : repeatRule,
          notify: Boolean(startTime) && notify,
          notes: notes.trim() || null,
          completed: editingTask?.completed ?? false,
          completedAt: editingTask?.completedAt ?? null,
          sourceKey: editingTask?.sourceKey ?? null,
          createdAt: editingTask?.createdAt ?? 0,
          updatedAt: 0,
        });
      }
      onClose();
    } catch (err: any) {
      setError(String(err?.message || err));
    } finally {
      setBusy(false);
    }
  };

  const canPickWeekdays = itemKind === 'event' && repeatRule === 'weekly';
  const usingWeekdays = canPickWeekdays && weekdays.length > 0;
  const isEventAllDay = itemKind === 'event' && allDay;
  const canNotify = !isEventAllDay && Boolean(startTime);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <form
        className="modal"
        onClick={(e) => e.stopPropagation()}
        onSubmit={handleSubmit}
      >
        <div className="modal-header">
          <span style={{ fontWeight: 700, fontSize: 15 }}>
            {editingTask
                ? 'Edit task'
                : editingSchedule
                  ? 'Edit scheduled item'
                  : 'Add to Agenda'}
          </span>
          <button type="button" className="btn btn-icon btn-ghost" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body" ref={bodyRef} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {(
            <>
              {(
                <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                  <input
                    autoFocus
                    type="text"
                    className="input"
                    placeholder="What do you need to add?"
                    value={title}
                    onChange={(e) => setTitle(e.target.value)}
                    style={{ fontSize: 14, padding: '9px 12px', flex: 1 }}
                  />
                  {!isEditing && (
                    <div className="seg">
                      <button
                        type="button"
                        className={itemKind === 'task' ? 'active' : ''}
                        style={{ width: 58, padding: '4px 0', textAlign: 'center' }}
                        onClick={() => setItemKind('task')}
                      >
                        Task
                      </button>
                      <button
                        type="button"
                        className={itemKind === 'event' ? 'active' : ''}
                        style={{ width: 58, padding: '4px 0', textAlign: 'center' }}
                        onClick={() => setItemKind('event')}
                      >
                        Event
                      </button>
                    </div>
                  )}
                </div>
              )}

              {(
                <>
                  {/* Date (dimmed when recurring on specific weekdays so layout stays steady) */}
                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 6,
                      opacity: usingWeekdays ? 0.45 : 1,
                      pointerEvents: usingWeekdays ? 'none' : 'auto',
                    }}
                  >
                    <label style={{ fontSize: 12, fontWeight: 600, color: 'var(--muted)' }}>
                      {itemKind === 'event' ? 'Date' : 'Due date'}
                      {usingWeekdays && ' (using weekdays)'}
                    </label>
                    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, alignItems: 'center' }}>
                      <button
                        type="button"
                        disabled={usingWeekdays}
                        className={`chip-btn ${date === today ? 'active' : ''}`}
                        onClick={() => setDate(today)}
                      >
                        Today
                      </button>
                      <button
                        type="button"
                        disabled={usingWeekdays}
                        className={`chip-btn ${date === addDaysIso(today, 1) ? 'active' : ''}`}
                        onClick={() => setDate(addDaysIso(today, 1))}
                      >
                        Tomorrow
                      </button>
                      <button
                        type="button"
                        disabled={usingWeekdays}
                        className={`chip-btn ${date === addDaysIso(today, 7) ? 'active' : ''}`}
                        onClick={() => setDate(addDaysIso(today, 7))}
                      >
                        Next week
                      </button>
                      {itemKind === 'task' && (
                        <button
                          type="button"
                          disabled={usingWeekdays}
                          className={`chip-btn ${date === '' ? 'active' : ''}`}
                          onClick={() => setDate('')}
                        >
                          No date
                        </button>
                      )}
                      <input
                        type="date"
                        className="input"
                        disabled={usingWeekdays}
                        value={date}
                        onChange={(e) => setDate(e.target.value)}
                        style={{ marginLeft: 'auto', width: 'auto', padding: '4px 8px', fontSize: 12 }}
                      />
                    </div>
                  </div>

                  {/* Time / Duration (All day inline on End time so switching Task ↔ Event never shifts) */}
                  <div
                    style={{
                      display: 'grid',
                      gridTemplateColumns: '1fr 1fr',
                      gap: 10,
                    }}
                  >
                    <div>
                      <label
                        className="field-label-row"
                        style={{ opacity: isEventAllDay ? 0.45 : 1 }}
                      >
                        Start time
                      </label>
                      <input
                        type="time"
                        className="input"
                        disabled={isEventAllDay}
                        value={startTime}
                        onChange={(e) => setStartTime(e.target.value)}
                        style={{ opacity: isEventAllDay ? 0.45 : 1 }}
                      />
                    </div>
                    {itemKind === 'event' ? (
                      <div>
                        <div className="field-label-row" style={{ justifyContent: 'space-between' }}>
                          <label
                            style={{
                              fontSize: 12,
                              fontWeight: 600,
                              color: 'var(--muted)',
                              opacity: isEventAllDay ? 0.45 : 1,
                            }}
                          >
                            End time
                          </label>
                          <label
                            style={{
                              display: 'inline-flex',
                              alignItems: 'center',
                              gap: 5,
                              fontSize: 11.5,
                              color: 'var(--text)',
                              cursor: 'pointer',
                            }}
                          >
                            <input
                              type="checkbox"
                              style={{ margin: 0 }}
                              checked={allDay}
                              onChange={(e) => setAllDay(e.target.checked)}
                            />
                            All day
                          </label>
                        </div>
                        <input
                          type="time"
                          className="input"
                          disabled={isEventAllDay}
                          value={endTime}
                          onChange={(e) => setEndTime(e.target.value)}
                          style={{ opacity: isEventAllDay ? 0.45 : 1 }}
                        />
                      </div>
                    ) : (
                      <div>
                        <label className="field-label-row">Duration (min)</label>
                        <input
                          type="number"
                          min={5}
                          max={480}
                          className="input"
                          placeholder="e.g. 45"
                          value={durationMin}
                          onChange={(e) => setDurationMin(e.target.value)}
                        />
                      </div>
                    )}
                  </div>

                  {/* Group */}
                  <div>
                    <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 6 }}>
                      <label style={{ fontSize: 12, fontWeight: 600, color: 'var(--muted)' }}>
                        Group
                      </label>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11.5, color: 'var(--accent)', cursor: 'pointer', padding: 0 }}
                        onClick={onOpenGroupsSettings}
                      >
                        Manage groups
                      </button>
                    </div>
                    <div className="chip-row">
                      <button
                        type="button"
                        className={`chip-btn ${groupId === '' ? 'active' : ''}`}
                        onClick={() => setGroupId('')}
                      >
                        None
                      </button>
                      {groups.map((g) => (
                        <button
                          key={g.id}
                          type="button"
                          className={`chip-btn ${groupId === g.id ? 'active' : ''}`}
                          onClick={() => setGroupId(g.id)}
                        >
                          <span className="dot" style={{ background: g.color }} />
                          {g.name}
                        </button>
                      ))}
                    </div>
                  </div>

                  {/* Repeat (both Tasks and Events!) + Notify */}
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                      <span style={{ color: 'var(--muted)', fontWeight: 600, fontSize: 12.5 }}>
                        Repeat
                      </span>
                      <Select
                        value={repeatRule}
                        onChange={(val) => {
                          setRepeatRule(val);
                          if (val !== 'weekly') setWeekdays([]);
                        }}
                        options={REPEAT_OPTIONS}
                        width={126}
                        ariaLabel="Repeat rule"
                      />
                    </div>

                    <label
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: 6,
                        fontSize: 12.5,
                        cursor: canNotify ? 'pointer' : 'default',
                        opacity: canNotify ? 1 : 0.45,
                      }}
                    >
                      <input
                        type="checkbox"
                        disabled={!canNotify}
                        checked={canNotify && notify}
                        onChange={(e) => setNotify(e.target.checked)}
                      />
                      Notify me at start time
                    </label>
                  </div>

                  {/* Optional weekday chips (kept mounted & dimmed when inactive so Repeat never shifts Notes) */}
                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 5,
                      opacity: canPickWeekdays ? 1 : 0.35,
                      pointerEvents: canPickWeekdays ? 'auto' : 'none',
                    }}
                  >
                    <span style={{ fontSize: 11.5, color: 'var(--muted)' }}>
                      Weekdays (for weekly classes/shifts):
                    </span>
                    <div className="chip-row">
                      {WEEKDAYS.map((d) => {
                        const on = canPickWeekdays && weekdays.includes(d);
                        return (
                          <button
                            key={d}
                            type="button"
                            disabled={!canPickWeekdays}
                            className={`chip-btn ${on ? 'active' : ''}`}
                            style={{ width: 44, padding: '4px 0', justifyContent: 'center' }}
                            onClick={() =>
                              setWeekdays((prev) =>
                                on ? prev.filter((x) => x !== d) : [...prev, d],
                              )
                            }
                          >
                            {d}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Notes */}
                  <div>
                    <label style={{ fontSize: 12, fontWeight: 600, color: 'var(--muted)', display: 'block', marginBottom: 4 }}>
                      Notes
                    </label>
                    <textarea
                      rows={2}
                      className="textarea"
                      placeholder="Optional details…"
                      value={notes}
                      onChange={(e) => setNotes(e.target.value)}
                    />
                  </div>
                </>
              )}
            </>
          )}

          {error && (
            <div style={{ color: 'var(--danger)', fontSize: 12.5, fontWeight: 500, whiteSpace: 'pre-line' }}>
              {error}
            </div>
          )}
        </div>

        {/* Handing the request to the chat; files are attached there. */}
        {!isEditing && (
          <div className="ai-tools-bar">
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
              <span style={{ fontSize: 12, color: 'var(--muted)' }}>
                Pasting a schedule, a syllabus or files? Let the AI do it.
              </span>
              <button
                type="button"
                className="btn"
                style={{ width: 104, justifyContent: 'center' }}
                onClick={() => onAsk(title, [])}
              >
                <Sparkles size={13} /> Ask AI
              </button>
            </div>
          </div>
        )}

        <div className="modal-footer">
          <div>
            {editingTask && (
              <button
                type="button"
                className="btn"
                style={{ color: 'var(--danger)' }}
                onClick={async () => {
                  await onDeleteTask(editingTask.id);
                  onClose();
                }}
              >
                <Trash2 size={13} /> Delete
              </button>
            )}
            {editingSchedule && (
              <button
                type="button"
                className="btn"
                style={{ color: 'var(--danger)' }}
                onClick={async () => {
                  await onDeleteSchedule(editingSchedule.id);
                  onClose();
                }}
              >
                <Trash2 size={13} /> Delete
              </button>
            )}
          </div>

          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="btn" onClick={onClose}>
              Cancel
            </button>
            {(
              <button
                type="submit"
                className="btn btn-primary"
                style={{ minWidth: 96, justifyContent: 'center' }}
                disabled={busy}
              >
                {busy
                  ? 'Working…'
                  : isEditing
                      ? 'Save'
                      : 'Add'}
              </button>
            )}
          </div>
        </div>
      </form>
    </div>
  );
}
