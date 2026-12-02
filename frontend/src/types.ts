export interface Group {
  id: string;
  name: string;
  color: string;
  sortOrder: number;
}

export interface Task {
  id: string;
  title: string;
  dueDate: string | null;
  startTime: string | null;
  durationMin: number | null;
  groupId: string | null;
  repeatRule: string | null;
  notify: boolean;
  notes: string | null;
  completed: boolean;
  completedAt: number | null;
  sourceKey: string | null;
  createdAt: number;
  updatedAt: number;
}

/** `tag` labels a whole day (e.g. "A Day"); it is shown as a badge, never as an event. */
export type ScheduleKind = 'class' | 'event' | 'block' | 'tag';

export interface ScheduleItem {
  id: string;
  title: string;
  kind: ScheduleKind;
  groupId: string | null;
  date: string | null;
  weekdays: string[] | null;
  startTime: string;
  endTime: string;
  repeatRule: string | null;
  notify: boolean;
  notes: string | null;
  sourceKey: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface Suggestion {
  id: string;
  source: 'email' | 'feed' | 'web' | 'planner' | 'import' | string;
  sourceLabel: string;
  sourceUrl: string | null;
  action:
    | 'add_task'
    | 'update_task'
    | 'complete_task'
    | 'cancel_task'
    | 'add_event'
    | 'update_event'
    | 'add_block'
    | string;
  targetId: string | null;
  payload: Record<string, any>;
  evidence: string | null;
  confidence: number;
  state: 'pending' | 'applied' | 'dismissed' | 'replaced' | string;
  createdAt: number;
}

export interface Run {
  id: number;
  kind: string;
  startedAt: number;
  endedAt: number | null;
  summary: string | null;
  error: string | null;
}

export interface ChecksStatus {
  times: string[];
  next: number | null;
  threshold: number;
  incoming: number;
  running: boolean;
  runs: Run[];
}

export type AiProvider = 'claude_cli' | 'gemini_cli' | 'gemini_api' | 'anthropic_api';

export interface AiConfig {
  provider: AiProvider;
  model: string | null;
}

export interface AiCliDetect {
  claudeCli: string | null;
  geminiCli: string | null;
  fakeMode: boolean;
}

export interface Feed {
  id: string;
  label: string;
  enabled: boolean;
  lastCheck: number | null;
  lastError: string | null;
  syncedOnce: boolean;
  groupId: string | null;
}

export interface Account {
  id: string;
  label: string;
  address: string;
  provider: string;
  method: string;
  host: string;
  port: number;
  enabled: boolean;
  watched: string[];
  lastCheck: number | null;
  lastError: string | null;
  status: string;
}

export interface AccountPreset {
  provider: string;
  url: string;
  note: string;
}

export interface EmailMessage {
  uid: number;
  from: string;
  subject: string;
  date: string;
  messageId: string;
  text: string;
}

export interface ImageDataPayload {
  mediaType: string;
  data: string;
}

export interface FileTextPayload {
  name: string;
  content: string;
}

/** One change the AI proposes; nothing happens until the user applies it. */
export interface Proposal {
  id: string;
  action: string;
  targetId?: string | null;
  data: unknown;
  summary: string;
  before?: string | null;
  /** The Review item (found by Check) this came from. */
  suggestionId?: string | null;
  /** Where Check found it, e.g. "Campus Events · Tue Dec 8". */
  source?: string | null;
}

export interface ReviewLoad {
  proposals: Proposal[];
  skipped: string[];
}

export interface AssistantResult {
  reply: string;
  proposals: Proposal[];
}

export interface AssistantApplied {
  applied: number;
  errors: string[];
}

export interface ChatTurn {
  role: 'user' | 'assistant';
  content: string;
  /** Names of files attached with this message. */
  attachments?: string[];
}

