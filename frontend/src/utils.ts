import type { ImageDataPayload, ScheduleItem, Task } from './types';

export function todayIso(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

export function parseIsoDate(iso: string): Date {
  const [y, m, d] = iso.split('-').map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
}

export function formatIsoDate(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

export function addDaysIso(iso: string, days: number): string {
  const d = parseIsoDate(iso);
  d.setDate(d.getDate() + days);
  return formatIsoDate(d);
}

export function daysBetweenIso(fromIso: string, toIso: string): number {
  const [fy, fm, fd] = fromIso.split('-').map(Number);
  const [ty, tm, td] = toIso.split('-').map(Number);
  const utcFrom = Date.UTC(fy, (fm || 1) - 1, fd || 1);
  const utcTo = Date.UTC(ty, (tm || 1) - 1, td || 1);
  return Math.round((utcTo - utcFrom) / 86_400_000);
}

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'] as const;

export function weekdayShort(iso: string): string {
  return WEEKDAYS[parseIsoDate(iso).getDay()];
}

export function fmtDateNice(iso: string): string {
  const d = parseIsoDate(iso);
  return d.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
}

export function fmtTime(hhmm: string | null | undefined): string {
  if (!hhmm) return '';
  const [hs, ms] = hhmm.split(':');
  const h = Number(hs);
  const m = Number(ms);
  if (Number.isNaN(h) || Number.isNaN(m)) return hhmm;
  const ampm = h >= 12 ? 'PM' : 'AM';
  const h12 = h % 12 === 0 ? 12 : h % 12;
  return `${h12}:${String(m).padStart(2, '0')} ${ampm}`;
}

export function hmToMin(hhmm: string): number {
  const [h, m] = hhmm.split(':').map(Number);
  return (h || 0) * 60 + (m || 0);
}

export function addMinutesHm(hhmm: string, mins: number): string {
  const total = Math.min(23 * 60 + 59, hmToMin(hhmm) + mins);
  const h = Math.floor(total / 60);
  const m = total % 60;
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}`;
}

function daysInMonth(year: number, monthZeroIdx: number): number {
  return new Date(year, monthZeroIdx + 1, 0).getDate();
}

export function matchesRepeat(
  baseIso: string | null | undefined,
  repeatRule: string | null | undefined,
  targetIso: string,
): boolean {
  if (!baseIso) return false;
  if (targetIso === baseIso) return true;
  if (targetIso < baseIso) return false;
  const rule = repeatRule?.trim().toLowerCase();
  if (!rule || rule === 'none') return false;

  const base = parseIsoDate(baseIso);
  const target = parseIsoDate(targetIso);

  switch (rule) {
    case 'daily':
      return true;
    case 'weekdays': {
      const day = target.getDay();
      return day !== 0 && day !== 6;
    }
    case 'weekly':
      return target.getDay() === base.getDay();
    case 'monthly': {
      const max = daysInMonth(target.getFullYear(), target.getMonth());
      return target.getDate() === Math.min(base.getDate(), max);
    }
    case 'yearly': {
      const max = daysInMonth(target.getFullYear(), base.getMonth());
      return (
        target.getMonth() === base.getMonth() &&
        target.getDate() === Math.min(base.getDate(), max)
      );
    }
    default:
      return false;
  }
}

export function nextRepeatIso(
  baseIso: string,
  repeatRule: string | null | undefined,
  fromIso: string,
): string | null {
  const rule = repeatRule?.trim().toLowerCase();
  if (!rule || rule === 'none') {
    return baseIso >= fromIso ? baseIso : null;
  }
  for (let i = 0; i <= 366; i++) {
    const candidate = addDaysIso(fromIso, i);
    if (matchesRepeat(baseIso, rule, candidate)) {
      return candidate;
    }
  }
  return null;
}

function occursOn(it: ScheduleItem, iso: string): boolean {
  if (it.weekdays && it.weekdays.length > 0) {
    const wd = weekdayShort(iso);
    return it.weekdays.some((w) => w.toLowerCase() === wd.toLowerCase());
  }
  return it.date ? matchesRepeat(it.date, it.repeatRule, iso) : false;
}

/** Day tags such as "A Day" for one date. */
export function dayTagsForDate(items: ScheduleItem[], iso: string): ScheduleItem[] {
  return items.filter((it) => it.kind === 'tag' && occursOn(it, iso));
}

/** Classes, events and blocks for one date (day tags excluded). */
export function scheduleItemsForDate(items: ScheduleItem[], iso: string): ScheduleItem[] {
  const wd = weekdayShort(iso);
  return items
    .filter((it) => it.kind !== 'tag')
    .filter((it) => {
      if (it.weekdays && it.weekdays.length > 0) {
        return it.weekdays.some((w) => w.toLowerCase() === wd.toLowerCase());
      }
      if (it.date) {
        return matchesRepeat(it.date, it.repeatRule, iso);
      }
      return false;
    })
    .sort((a, b) => {
      const aAllDay = !a.startTime;
      const bAllDay = !b.startTime;
      if (aAllDay !== bAllDay) return aAllDay ? -1 : 1;
      return a.startTime.localeCompare(b.startTime);
    });
}

export function tasksForDate(tasks: Task[], iso: string): Task[] {
  return tasks.filter((t) => {
    if (!t.dueDate) return false;
    if (t.completed) return t.dueDate === iso;
    return matchesRepeat(t.dueDate, t.repeatRule, iso);
  });
}

export async function extractPdfText(file: File): Promise<string> {
  const pdfjs = (window as any).pdfjsLib;
  if (!pdfjs) {
    throw new Error('PDF reader unavailable.');
  }
  pdfjs.GlobalWorkerOptions.workerSrc = './vendor/pdf.worker.min.js';
  const buf = await file.arrayBuffer();
  const doc = await pdfjs.getDocument({ data: buf }).promise;
  const pages = Math.min(doc.numPages, 60);
  const parts: string[] = [];
  for (let i = 1; i <= pages; i++) {
    const page = await doc.getPage(i);
    const content = await page.getTextContent();
    const text = content.items.map((it: any) => it.str || '').join(' ');
    if (text.trim()) parts.push(`[Page ${i}]\n${text}`);
  }
  return parts.join('\n\n');
}

export async function encodeImageForAi(file: File): Promise<ImageDataPayload> {
  const bmp = await createImageBitmap(file).catch(() => {
    throw new Error(`Can't read ${file.name} — save as JPEG or PNG and try again.`);
  });
  const maxSide = 1800;
  const side = Math.max(bmp.width, bmp.height);
  const scale = side > maxSide ? maxSide / side : 1;
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bmp.width * scale));
  canvas.height = Math.max(1, Math.round(bmp.height * scale));
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('Canvas unavailable.');
  ctx.fillStyle = '#ffffff';
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(bmp, 0, 0, canvas.width, canvas.height);
  bmp.close?.();
  const url = canvas.toDataURL('image/jpeg', 0.86);
  return {
    mediaType: 'image/jpeg',
    data: url.slice(url.indexOf(',') + 1),
  };
}

/**
 * Side-by-side columns for overlapping time ranges (minutes). Items that overlap, directly or
 * through a chain, share their group's width; each gets the first free column.
 */
export function overlapColumns(ranges: { start: number; end: number }[]): { col: number; cols: number }[] {
  const order = ranges.map((_, i) => i).sort((a, b) => ranges[a].start - ranges[b].start || ranges[b].end - ranges[a].end);
  const out = ranges.map(() => ({ col: 0, cols: 1 }));
  let group: number[] = [];
  let colEnds: number[] = [];
  let groupEnd = -Infinity;
  const close = () => {
    for (const i of group) out[i].cols = colEnds.length;
    group = [];
    colEnds = [];
  };
  for (const i of order) {
    const { start, end } = ranges[i];
    if (start >= groupEnd) {
      close();
      groupEnd = -Infinity;
    }
    let col = colEnds.findIndex((e) => e <= start);
    if (col === -1) {
      col = colEnds.length;
      colEnds.push(end);
    } else {
      colEnds[col] = end;
    }
    out[i].col = col;
    group.push(i);
    groupEnd = Math.max(groupEnd, end);
  }
  close();
  return out;
}
