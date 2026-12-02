import type {
  Account,
  AccountPreset,
  AiCliDetect,
  AiConfig,
  AssistantApplied,
  AssistantResult,
  ChatTurn,
  ChecksStatus,
  EmailMessage,
  Feed,
  FileTextPayload,
  Group,
  ImageDataPayload,
  Proposal,
  ReviewLoad,
  ScheduleItem,
  Suggestion,
  Task,
} from './types';

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
      };
      event: {
        listen: <T>(event: string, cb: (ev: { payload: T }) => void) => Promise<() => void>;
      };
      window: {
        getCurrentWindow: () => {
          minimize: () => Promise<void>;
          toggleMaximize: () => Promise<void>;
          close: () => Promise<void>;
        };
      };
    };
  }
}

export function isTauri(): boolean {
  return Boolean(window.__TAURI__?.core?.invoke);
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!window.__TAURI__?.core?.invoke) {
    throw new Error(`Tauri runtime unavailable for command: ${cmd}`);
  }
  return window.__TAURI__.core.invoke<T>(cmd, args);
}

export async function listenEvent<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  if (!window.__TAURI__?.event?.listen) {
    return () => {};
  }
  return window.__TAURI__.event.listen<T>(event, (ev) => handler(ev.payload));
}

export const api = {
  // Groups
  groupsList: () => invoke<Group[]>('groups_list'),
  groupUpsert: (group: Group) => invoke<Group>('group_upsert', { group }),
  groupDelete: (id: string) => invoke<void>('group_delete', { id }),

  // Tasks
  tasksList: () => invoke<Task[]>('tasks_list'),
  taskUpsert: (task: Task) => invoke<Task>('task_upsert', { task }),
  taskToggle: (id: string, completed: boolean) =>
    invoke<void>('task_toggle', { id, completed }),
  taskDelete: (id: string) => invoke<void>('task_delete', { id }),

  // Schedule
  scheduleList: () => invoke<ScheduleItem[]>('schedule_list'),
  scheduleUpsert: (item: ScheduleItem) => invoke<ScheduleItem>('schedule_upsert', { item }),
  scheduleDelete: (id: string) => invoke<void>('schedule_delete', { id }),

  // Suggestions / Review
  suggestionsList: (state?: string) => invoke<Suggestion[]>('suggestions_list', { state }),
  suggestionApply: (id: string) => invoke<void>('suggestion_apply', { id }),
  suggestionDismiss: (ids: string[]) => invoke<void>('suggestion_dismiss', { ids }),
  suggestionsApplyAll: (ids: string[]) => invoke<number>('suggestions_apply_all', { ids }),

  // Settings & Backup
  settingsGetAll: () => invoke<Record<string, any>>('settings_get_all'),
  settingSet: (key: string, value: unknown) => invoke<void>('setting_set', { key, value }),
  exportBackup: () => invoke<string>('export_backup'),
  importBackup: (rawJson: string) => invoke<void>('import_backup', { rawJson }),
  updateInstall: () => invoke<void>('update_install'),
  readPastedFiles: (uris: string[]) =>
    invoke<{ name: string; dataB64: string }[]>('read_pasted_files', { uris }),
  saveFile: (filename: string, data: string) =>
    invoke<string>('save_file', { filename, data }),
  openExternal: (url: string) => invoke<void>('open_external', { url }),
  autostartGet: () => invoke<boolean>('autostart_get'),
  autostartSet: (on: boolean) => invoke<boolean>('autostart_set', { on }),

  // Checks
  checksStatus: () => invoke<ChecksStatus>('checks_status'),
  checksSetTimes: (times: string[]) => invoke<string[]>('checks_set_times', { times }),
  checksSetThreshold: (threshold: number) =>
    invoke<number>('checks_set_threshold', { threshold }),
  checksRun: () => invoke<boolean>('checks_run'),

  // AI
  aiGetConfig: () => invoke<AiConfig>('ai_get_config'),
  aiSetConfig: (config: AiConfig) => invoke<AiConfig>('ai_set_config', { config }),
  aiSetApiKey: (provider: string, key: string) =>
    invoke<void>('ai_set_api_key', { provider, key }),
  aiHasApiKey: (provider: string) => invoke<boolean>('ai_has_api_key', { provider }),
  aiDetectClis: () => invoke<AiCliDetect>('ai_detect_clis'),
  aiTest: () =>
    invoke<{ ok: boolean; elapsedMs: number; tokens?: number; reply: string }>('ai_test'),
  assistantRun: (input: {
    message: string;
    images: ImageDataPayload[];
    fileTexts: FileTextPayload[];
    history: ChatTurn[];
    proposals: Proposal[];
  }) => invoke<AssistantResult>('assistant_run', { input }),
  assistantApply: (proposals: Proposal[], dismiss: string[]) =>
    invoke<AssistantApplied>('assistant_apply', { proposals, dismiss }),
  assistantReviewLoad: (existing: Proposal[]) =>
    invoke<ReviewLoad>('assistant_review_load', { existing }),
  assistantCancel: () => invoke<void>('assistant_cancel'),
  chatsList: () =>
    invoke<{ id: string; title: string; updatedAt: number; data: unknown }[]>('chats_list'),
  chatSave: (chat: { id: string; title: string; updatedAt: number; data: unknown }) =>
    invoke<void>('chat_save', { chat }),
  chatDelete: (id: string) => invoke<void>('chat_delete', { id }),
  plannerRun: (date?: string) =>
    invoke<{ date: string; summary: string; suggestions: Suggestion[]; tokens?: number }>(
      'planner_run',
      { date },
    ),

  // Secrets & Feeds
  secretsCheck: () => invoke<{ ok: boolean; message?: string }>('secrets_check'),
  feedsList: () => invoke<Feed[]>('feeds_list'),
  feedAdd: (label: string, link: string, groupId: string | null) =>
    invoke<Feed>('feed_add', { label, link, groupId }),
  feedSetGroup: (id: string, groupId: string | null) =>
    invoke<void>('feed_set_group', { id, groupId }),
  feedUpdate: (id: string, enabled: boolean) =>
    invoke<void>('feed_update', { id, enabled }),
  feedRemove: (id: string) => invoke<void>('feed_remove', { id }),
  feedTest: (id: string) =>
    invoke<{ ok: boolean; events?: number; message?: string }>('feed_test', { id }),

  // Email Accounts
  accountsList: () =>
    invoke<{ accounts: Account[]; presets: AccountPreset[] }>('accounts_list'),
  accountAdd: (account: {
    label?: string;
    address: string;
    provider: string;
    host?: string;
    port?: number;
    password: string;
  }) => invoke<Account>('account_add', { account }),
  accountUpdate: (id: string, changes: Record<string, unknown>) =>
    invoke<void>('account_update', { id, changes }),
  accountRemove: (id: string) => invoke<void>('account_remove', { id }),
  accountGuess: (address: string) =>
    invoke<{ provider?: string; blocked?: boolean; message?: string }>('account_guess', {
      address,
    }),
  accountTest: (id: string) =>
    invoke<{ ok: boolean; message?: string }>('account_test', { id }),
  accountRecent: (id: string) => invoke<EmailMessage[]>('account_recent', { id }),

  // Window controls (for borderless mode)
  winToggleFullscreen: () => invoke<boolean>('win_toggle_fullscreen'),
  winHide: () => invoke<void>('win_hide'),
};

