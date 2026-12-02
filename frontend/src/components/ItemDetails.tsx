import { MessageCircle, Pencil, X } from 'lucide-react';
import type { Group, ScheduleItem, Task } from '../types';
import { fmtDateNice, fmtTime } from '../utils';

export type Viewing = { task: Task } | { schedule: ScheduleItem };

interface ItemDetailsProps {
  item: Viewing;
  groups: Group[];
  onEdit: () => void;
  onAsk: () => void;
  onClose: () => void;
}

const KIND_LABEL: Record<string, string> = {
  class: 'Class',
  event: 'Event',
  block: 'Time block',
  tag: 'Day tag',
};

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div style={{ display: 'grid', gridTemplateColumns: '84px 1fr', gap: 10, fontSize: 13 }}>
      <span style={{ color: 'var(--muted)', fontWeight: 600, fontSize: 12 }}>{label}</span>
      <span>{value}</span>
    </div>
  );
}

/** Read-only view of a task or scheduled item; editing is a separate step. */
export function ItemDetails({ item, groups, onEdit, onAsk, onClose }: ItemDetailsProps) {
  const isTask = 'task' in item;
  const title = isTask ? item.task.title : item.schedule.title;
  const groupId = isTask ? item.task.groupId : item.schedule.groupId;
  const group = groups.find((g) => g.id === groupId);
  const notes = (isTask ? item.task.notes : item.schedule.notes) ?? '';
  const repeat = isTask ? item.task.repeatRule : item.schedule.repeatRule;
  const fromFeed = (isTask ? item.task.sourceKey : item.schedule.sourceKey)?.startsWith('fd_');

  let when = '';
  let time = '';
  if (isTask) {
    const t = item.task;
    when = t.dueDate ? `Due ${fmtDateNice(t.dueDate)}` : 'No due date';
    time = t.startTime ? `${fmtTime(t.startTime)}${t.durationMin ? ` · ${t.durationMin} min` : ''}` : '';
  } else {
    const s = item.schedule;
    when = s.weekdays?.length ? `Every ${s.weekdays.join(', ')}` : s.date ? fmtDateNice(s.date) : '';
    time = s.startTime ? `${fmtTime(s.startTime)} – ${fmtTime(s.endTime)}` : s.kind === 'tag' ? '' : 'All day';
  }

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" style={{ width: 'min(520px, 94vw)' }} onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div style={{ display: 'flex', flexDirection: 'column', gap: 2, minWidth: 0 }}>
            <span style={{ fontSize: 11.5, color: 'var(--muted)', fontWeight: 600 }}>
              {isTask ? (item.task.completed ? 'Task · done' : 'Task') : KIND_LABEL[item.schedule.kind] ?? 'Event'}
            </span>
            <span style={{ fontWeight: 700, fontSize: 15 }}>{title}</span>
          </div>
          <button type="button" className="btn btn-icon btn-ghost" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          {when && <Row label="When" value={when} />}
          {time && <Row label="Time" value={time} />}
          {repeat && <Row label="Repeats" value={repeat} />}
          {group && <Row label="Group" value={group.name} />}
          {fromFeed && <Row label="From" value="A calendar feed" />}
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4, marginTop: 4 }}>
            <span style={{ color: 'var(--muted)', fontWeight: 600, fontSize: 12 }}>Notes</span>
            {notes.trim() ? (
              <div style={{ fontSize: 13, lineHeight: 1.5, whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>
                {notes}
              </div>
            ) : (
              <span style={{ fontSize: 13, color: 'var(--muted)' }}>
                No notes. Ask AI to find out what this is.
              </span>
            )}
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onAsk}>
            <MessageCircle size={13} /> Ask AI about this
          </button>
          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="btn" onClick={onClose}>
              Close
            </button>
            <button type="button" className="btn btn-primary" style={{ width: 88, justifyContent: 'center' }} onClick={onEdit}>
              <Pencil size={13} /> Edit
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
