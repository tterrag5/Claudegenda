import { useEffect, useRef, useState } from 'react';
import { ExternalLink, Pencil, Plus, Trash2, X } from 'lucide-react';
import type {
  Account,
  AccountPreset,
  AiCliDetect,
  AiConfig,
  AiProvider,
  ChecksStatus,
  EmailMessage,
  Feed,
  Group,
  ScheduleItem,
} from '../types';
import { api, isTauri } from '../api';
import { useClampScroll } from '../useClampScroll';
import { Select } from './Select';

export type SettingsTab = 'general' | 'groups' | 'ai' | 'feeds' | 'email' | 'checks';

interface SettingsModalProps {
  initialTab?: SettingsTab;
  theme: 'dark' | 'light';
  onChangeTheme: (t: 'dark' | 'light') => void;
  scheduleView: 'list' | 'timeline';
  onChangeScheduleView: (m: 'list' | 'timeline') => void;
  groups: Group[];
  schedule: ScheduleItem[];
  checks: ChecksStatus | null;
  onRefreshData: () => Promise<void>;
  onClose: () => void;
}

const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const GROUP_COLORS = ['#60a5fa', '#34d399', '#f59e0b', '#f87171', '#a78bfa', '#ec4899'];

/** Settings, in tabs: general, groups, AI provider, calendar feeds, email accounts, checks and backup. */
export function SettingsModal({
  initialTab = 'general',
  theme,
  onChangeTheme,
  scheduleView,
  onChangeScheduleView,
  groups,
  schedule,
  checks,
  onRefreshData,
  onClose,
}: SettingsModalProps) {
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const [statusMsg, setStatusMsg] = useState('');
  const bodyRef = useRef<HTMLDivElement | null>(null);
  useClampScroll(bodyRef);

  // General
  const [autostart, setAutostart] = useState(false);

  // Groups & Recurring Schedule
  const [newGroupName, setNewGroupName] = useState('');
  const [newGroupColor, setNewGroupColor] = useState(GROUP_COLORS[0]);
  const [newClassTitle, setNewClassTitle] = useState('');
  const [newClassGroup, setNewClassGroup] = useState('');
  const [newClassDays, setNewClassDays] = useState<string[]>(['Mon', 'Wed', 'Fri']);
  const [newClassStart, setNewClassStart] = useState('09:00');
  const [newClassEnd, setNewClassEnd] = useState('10:15');

  // AI
  const [aiConfig, setAiConfig] = useState<AiConfig>({ provider: 'claude_cli', model: null });
  const [cliDetect, setCliDetect] = useState<AiCliDetect | null>(null);
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [hasKey, setHasKey] = useState(false);
  const [aiTestResult, setAiTestResult] = useState('');
  const [aiTesting, setAiTesting] = useState(false);

  // Feeds
  const [feeds, setFeeds] = useState<Feed[]>([]);
  const [feedLabel, setFeedLabel] = useState('');
  const [feedLink, setFeedLink] = useState('');
  const [feedGroup, setFeedGroup] = useState('');

  // Email Accounts
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [presets, setPresets] = useState<AccountPreset[]>([]);
  const [editingAcctId, setEditingAcctId] = useState<string | null>(null);
  const [acctLabel, setAcctLabel] = useState('');
  const [acctAddr, setAcctAddr] = useState('');
  const [acctProvider, setAcctProvider] = useState('gmail');
  const [acctHost, setAcctHost] = useState('');
  const [acctPort, setAcctPort] = useState('993');
  const [acctPass, setAcctPass] = useState('');
  const [acctHint, setAcctHint] = useState('');
  const [recentMail, setRecentMail] = useState<{ label: string; msgs: EmailMessage[] } | null>(null);
  const [secretsOk, setSecretsOk] = useState<{ ok: boolean; message?: string }>({ ok: true });

  const resetAccountForm = () => {
    setEditingAcctId(null);
    setAcctLabel('');
    setAcctAddr('');
    setAcctProvider('gmail');
    setAcctHost('');
    setAcctPort('993');
    setAcctPass('');
    setAcctHint('');
  };

  // Checks & Backup
  const [thresholdInput, setThresholdInput] = useState(String(checks?.threshold ?? 10));

  const loadSettingsPanels = async () => {
    if (!isTauri()) return;
    try {
      const [asOn, cfg, clis, fd, ac, sec] = await Promise.all([
        api.autostartGet().catch(() => false),
        api.aiGetConfig(),
        api.aiDetectClis(),
        api.feedsList(),
        api.accountsList(),
        api.secretsCheck(),
      ]);
      setAutostart(asOn);
      setAiConfig(cfg);
      setCliDetect(clis);
      setFeeds(fd);
      setAccounts(ac.accounts);
      setPresets(ac.presets);
      setSecretsOk(sec);
      if (cfg.provider === 'gemini_api' || cfg.provider === 'anthropic_api') {
        setHasKey(await api.aiHasApiKey(cfg.provider));
      }
    } catch {
      // ignore if browser-only
    }
  };

  useEffect(() => {
    loadSettingsPanels();
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    if (aiConfig.provider === 'gemini_api' || aiConfig.provider === 'anthropic_api') {
      api.aiHasApiKey(aiConfig.provider).then(setHasKey).catch(() => {});
    }
  }, [aiConfig.provider]);

  const recurringClasses = schedule.filter((s) => s.weekdays && s.weekdays.length > 0);

  const saveAiConfig = async (next: AiConfig) => {
    setAiConfig(next);
    setStatusMsg('');
    try {
      await api.aiSetConfig(next);
      setStatusMsg('AI settings saved.');
    } catch (e: any) {
      setStatusMsg(String(e));
    }
  };

  const saveApiKey = async () => {
    if (!apiKeyInput.trim()) return;
    try {
      await api.aiSetApiKey(aiConfig.provider, apiKeyInput);
      setApiKeyInput('');
      setHasKey(true);
      setStatusMsg('API key saved in OS keyring.');
    } catch (e: any) {
      setStatusMsg(String(e));
    }
  };

  const runAiTest = async () => {
    setAiTesting(true);
    setAiTestResult('');
    try {
      const res = await api.aiTest();
      setAiTestResult(`Connected (${res.elapsedMs} ms): ${res.reply}`);
    } catch (e: any) {
      setAiTestResult(`Error: ${String(e)}`);
    } finally {
      setAiTesting(false);
    }
  };

  const handleGuessEmail = async (addr: string) => {
    setAcctAddr(addr);
    setAcctHint('');
    if (!addr.includes('@') || !isTauri()) return;
    const g = await api.accountGuess(addr);
    if (g.blocked && g.message) {
      setAcctHint(g.message);
    } else if (g.provider) {
      setAcctProvider(g.provider);
    } else {
      setAcctProvider('other');
    }
  };

  const currentPreset = presets.find((p) => p.provider === acctProvider);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span style={{ fontWeight: 700, fontSize: 15, flexShrink: 0 }}>Settings</span>
          <div style={{ flex: 1, display: 'flex', justifyContent: 'flex-end', minWidth: 0 }}>
            {statusMsg && (
              <span
                style={{
                  padding: '3px 10px',
                  borderRadius: 99,
                  background: 'var(--accent-soft)',
                  color: 'var(--text)',
                  fontSize: 12,
                  maxWidth: 480,
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
                title={statusMsg}
              >
                {statusMsg}
              </span>
            )}
          </div>
          <button className="btn btn-icon btn-ghost" style={{ flexShrink: 0 }} onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="settings-split">
          <nav className="settings-nav">
            {(
              [
                ['general', 'General'],
                ['groups', 'Groups & Schedule'],
                ['ai', 'AI Provider'],
                ['feeds', 'Calendar Feeds'],
                ['email', 'Email Accounts'],
                ['checks', 'Checks & Backup'],
              ] as [SettingsTab, string][]
            ).map(([id, label]) => (
              <button
                key={id}
                className={tab === id ? 'active' : ''}
                onClick={() => {
                  setTab(id);
                  setStatusMsg('');
                }}
              >
                {label}
              </button>
            ))}
          </nav>

          <div className="modal-body" key={tab} ref={bodyRef}>
            {tab === 'general' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <div>
                    <div style={{ fontWeight: 600 }}>Theme</div>
                    <div style={{ fontSize: 12, color: 'var(--muted)' }}>
                      Calm Dark for low-glare background use, or Warm Paper light mode.
                    </div>
                  </div>
                  <div className="seg">
                    <button
                      className={theme === 'dark' ? 'active' : ''}
                      style={{ width: 96, padding: '4px 0', textAlign: 'center' }}
                      onClick={() => onChangeTheme('dark')}
                    >
                      Calm Dark
                    </button>
                    <button
                      className={theme === 'light' ? 'active' : ''}
                      style={{ width: 96, padding: '4px 0', textAlign: 'center' }}
                      onClick={() => onChangeTheme('light')}
                    >
                      Warm Paper
                    </button>
                  </div>
                </div>

                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <div>
                    <div style={{ fontWeight: 600 }}>Default schedule view</div>
                    <div style={{ fontSize: 12, color: 'var(--muted)' }}>
                      Chronological list or hour-by-hour visual timeline.
                    </div>
                  </div>
                  <div className="seg">
                    <button
                      className={scheduleView === 'list' ? 'active' : ''}
                      style={{ width: 72, padding: '4px 0', textAlign: 'center' }}
                      onClick={() => onChangeScheduleView('list')}
                    >
                      List
                    </button>
                    <button
                      className={scheduleView === 'timeline' ? 'active' : ''}
                      style={{ width: 72, padding: '4px 0', textAlign: 'center' }}
                      onClick={() => onChangeScheduleView('timeline')}
                    >
                      Timeline
                    </button>
                  </div>
                </div>

                <label style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', cursor: 'pointer' }}>
                  <div>
                    <div style={{ fontWeight: 600 }}>Start Agenda at login</div>
                    <div style={{ fontSize: 12, color: 'var(--muted)' }}>
                      Launches hidden in the background so notifications and checks run.
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={autostart}
                    onChange={async (e) => {
                      const next = await api.autostartSet(e.target.checked);
                      setAutostart(next);
                    }}
                  />
                </label>
              </div>
            )}

            {tab === 'groups' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 18 }}>
                <div>
                  <div style={{ fontWeight: 700, marginBottom: 8 }}>Groups</div>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBottom: 10 }}>
                    {groups.map((g) => (
                      <div
                        key={g.id}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          padding: '7px 10px',
                          background: 'var(--card-2)',
                          borderRadius: 8,
                        }}
                      >
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                          <span className="dot" style={{ background: g.color }} />
                          <span style={{ fontWeight: 500 }}>{g.name}</span>
                        </div>
                        <button
                          className="btn btn-icon btn-ghost"
                          onClick={async () => {
                            await api.groupDelete(g.id);
                            await onRefreshData();
                          }}
                          title="Delete group"
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    ))}
                  </div>

                  <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                    <input
                      className="input"
                      placeholder="New group name (e.g. Calculus II)"
                      value={newGroupName}
                      onChange={(e) => setNewGroupName(e.target.value)}
                    />
                    <div style={{ display: 'flex', gap: 4 }}>
                      {GROUP_COLORS.map((c) => (
                        <button
                          key={c}
                          type="button"
                          onClick={() => setNewGroupColor(c)}
                          style={{
                            width: 18,
                            height: 18,
                            flexShrink: 0,
                            borderRadius: '50%',
                            background: c,
                            border: newGroupColor === c ? '2px solid var(--text)' : '1px solid transparent',
                            cursor: 'pointer',
                          }}
                        />
                      ))}
                    </div>
                    <button
                      className="btn btn-primary"
                      onClick={async () => {
                        if (!newGroupName.trim()) return;
                        await api.groupUpsert({
                          id: '',
                          name: newGroupName.trim(),
                          color: newGroupColor,
                          sortOrder: groups.length,
                        });
                        setNewGroupName('');
                        await onRefreshData();
                      }}
                    >
                      <Plus size={13} /> Add
                    </button>
                  </div>
                </div>

                <div style={{ borderTop: '1px solid var(--border)', paddingTop: 14 }}>
                  <div style={{ fontWeight: 700, marginBottom: 8 }}>Recurring Weekly Classes / Shifts</div>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBottom: 10 }}>
                    {recurringClasses.map((s) => (
                      <div
                        key={s.id}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          padding: '7px 10px',
                          background: 'var(--card-2)',
                          borderRadius: 8,
                        }}
                      >
                        <div>
                          <div style={{ fontWeight: 600 }}>{s.title}</div>
                          <div style={{ fontSize: 11.5, color: 'var(--muted)' }}>
                            {s.weekdays?.join(', ')} · {s.startTime}–{s.endTime}
                          </div>
                        </div>
                        <button
                          className="btn btn-icon btn-ghost"
                          onClick={async () => {
                            await api.scheduleDelete(s.id);
                            await onRefreshData();
                          }}
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    ))}
                  </div>

                  <div style={{ display: 'flex', flexDirection: 'column', gap: 8, background: 'var(--card-2)', padding: 10, borderRadius: 10 }}>
                    <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 8 }}>
                      <input
                        className="input"
                        placeholder="Class or shift name"
                        value={newClassTitle}
                        onChange={(e) => setNewClassTitle(e.target.value)}
                      />
                      <Select
                        value={newClassGroup}
                        onChange={setNewClassGroup}
                        width={140}
                        options={[
                          { value: '', label: 'No group' },
                          ...groups.map((g) => ({ value: g.id, label: g.name, color: g.color })),
                        ]}
                        ariaLabel="Class group"
                      />
                    </div>
                    <div className="chip-row">
                      {WEEKDAYS.map((d) => {
                        const on = newClassDays.includes(d);
                        return (
                          <button
                            key={d}
                            type="button"
                            className={`chip-btn ${on ? 'active' : ''}`}
                            style={{ width: 44, padding: '4px 0', justifyContent: 'center' }}
                            onClick={() =>
                              setNewClassDays((prev) =>
                                on ? prev.filter((x) => x !== d) : [...prev, d],
                              )
                            }
                          >
                            {d}
                          </button>
                        );
                      })}
                    </div>
                    <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                      <input
                        type="time"
                        className="input"
                        value={newClassStart}
                        onChange={(e) => setNewClassStart(e.target.value)}
                      />
                      <span style={{ color: 'var(--muted)' }}>to</span>
                      <input
                        type="time"
                        className="input"
                        value={newClassEnd}
                        onChange={(e) => setNewClassEnd(e.target.value)}
                      />
                      <button
                        className="btn btn-primary"
                        onClick={async () => {
                          if (!newClassTitle.trim() || newClassDays.length === 0) return;
                          await api.scheduleUpsert({
                            id: '',
                            title: newClassTitle.trim(),
                            kind: 'class',
                            groupId: newClassGroup || null,
                            date: null,
                            weekdays: newClassDays,
                            startTime: newClassStart,
                            endTime: newClassEnd,
                            repeatRule: null,
                            notify: false,
                            notes: null,
                            sourceKey: null,
                            createdAt: 0,
                            updatedAt: 0,
                          });
                          setNewClassTitle('');
                          await onRefreshData();
                        }}
                      >
                        Add
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            )}

            {tab === 'ai' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                {cliDetect?.fakeMode && (
                  <div
                    style={{
                      padding: '8px 10px',
                      borderRadius: 8,
                      border: '1px solid var(--warn)',
                      color: 'var(--warn)',
                      fontSize: 12.5,
                    }}
                  >
                    Agenda was launched with <code>--fake-ai</code>, so AI calls return mock test data. Restart without <code>--fake-ai</code> to use real AI.
                  </div>
                )}
                <div>
                  <label style={{ fontWeight: 600, display: 'block', marginBottom: 6 }}>
                    AI Backend
                  </label>
                  <Select
                    value={aiConfig.provider}
                    onChange={(val) =>
                      saveAiConfig({ ...aiConfig, provider: val as AiProvider })
                    }
                    options={[
                      { value: 'claude_cli', label: 'Claude Code CLI (local subscription)' },
                      { value: 'gemini_cli', label: 'Gemini CLI (local CLI)' },
                      { value: 'gemini_api', label: 'Gemini API (API key)' },
                      { value: 'anthropic_api', label: 'Anthropic API (API key)' },
                    ]}
                    ariaLabel="AI Backend"
                  />
                </div>

                {aiConfig.provider === 'claude_cli' && (
                  <div style={{ fontSize: 12.5, color: 'var(--muted)' }}>
                    Detected CLI:{' '}
                    <strong style={{ color: 'var(--text)' }}>
                      {cliDetect?.claudeCli ?? 'Not found on PATH'}
                    </strong>
                  </div>
                )}

                {aiConfig.provider === 'gemini_cli' && (
                  <div style={{ fontSize: 12.5, color: 'var(--muted)' }}>
                    Detected CLI:{' '}
                    <strong style={{ color: 'var(--text)' }}>
                      {cliDetect?.geminiCli ?? 'Not found on PATH'}
                    </strong>
                  </div>
                )}

                {(aiConfig.provider === 'gemini_api' || aiConfig.provider === 'anthropic_api') && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                    <div style={{ fontSize: 12.5, color: 'var(--muted)' }}>
                      Key status:{' '}
                      <strong style={{ color: hasKey ? 'var(--ok)' : 'var(--warn)' }}>
                        {hasKey ? 'Saved in OS keyring' : 'Not set'}
                      </strong>
                    </div>
                    <div style={{ display: 'flex', gap: 8 }}>
                      <input
                        type="password"
                        className="input"
                        placeholder={hasKey ? 'Replace saved API key…' : 'Paste API key…'}
                        value={apiKeyInput}
                        onChange={(e) => setApiKeyInput(e.target.value)}
                      />
                      <button className="btn btn-primary" onClick={saveApiKey}>
                        Save key
                      </button>
                    </div>
                  </div>
                )}

                <div>
                  <label style={{ fontWeight: 600, display: 'block', marginBottom: 6 }}>
                    Model override (optional)
                  </label>
                  <div style={{ display: 'flex', gap: 8 }}>
                    <input
                      className="input"
                      placeholder={
                        aiConfig.provider === 'gemini_api'
                          ? 'Default: gemini-2.5-flash'
                          : aiConfig.provider === 'anthropic_api'
                            ? 'Default: claude-sonnet-4-20250514'
                            : 'Leave blank for CLI default'
                      }
                      value={aiConfig.model ?? ''}
                      onChange={(e) =>
                        setAiConfig({ ...aiConfig, model: e.target.value || null })
                      }
                    />
                    <button className="btn" onClick={() => saveAiConfig(aiConfig)}>
                      Save
                    </button>
                  </div>
                </div>

                <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                  <button
                    className="btn btn-primary"
                    style={{ width: 96, justifyContent: 'center', flexShrink: 0 }}
                    onClick={runAiTest}
                    disabled={aiTesting}
                  >
                    {aiTesting ? 'Testing…' : 'Test AI'}
                  </button>
                  {aiTestResult && <span style={{ fontSize: 12, minWidth: 0 }}>{aiTestResult}</span>}
                </div>
              </div>
            )}

            {tab === 'feeds' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div style={{ fontSize: 12.5, color: 'var(--muted)' }}>
                  Paste `.ics` or `webcal://` links from Canvas, Blackboard, work, or Google Calendar. Pick a group so its items show under that group. Links are kept in the OS keyring; new items appear in Review.
                </div>

                {feeds.map((f) => (
                  <div
                    key={f.id}
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      padding: 10,
                      borderRadius: 8,
                      background: 'var(--card-2)',
                    }}
                  >
                    <div>
                      <div style={{ fontWeight: 600 }}>{f.label}</div>
                      <div style={{ fontSize: 11.5, color: f.lastError ? 'var(--danger)' : 'var(--muted)' }}>
                        {f.lastError ?? (f.lastCheck ? 'Synced OK' : 'Not checked yet')}
                      </div>
                    </div>
                    <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                      <Select
                        value={f.groupId ?? ''}
                        onChange={async (val) => {
                          await api.feedSetGroup(f.id, val || null);
                          await loadSettingsPanels();
                          await onRefreshData();
                        }}
                        width={130}
                        options={[
                          { value: '', label: 'No group' },
                          ...groups.map((g) => ({ value: g.id, label: g.name, color: g.color })),
                        ]}
                        ariaLabel="Group for this feed"
                      />
                      <input
                        type="checkbox"
                        checked={f.enabled}
                        onChange={async (e) => {
                          await api.feedUpdate(f.id, e.target.checked);
                          await loadSettingsPanels();
                        }}
                      />
                      <button
                        className="btn"
                        onClick={async () => {
                          const r = await api.feedTest(f.id);
                          setStatusMsg(
                            r.ok ? `Feed OK (${r.events} events found).` : `Feed error: ${r.message}`,
                          );
                          await loadSettingsPanels();
                        }}
                      >
                        Test
                      </button>
                      <button
                        className="btn btn-icon btn-ghost"
                        onClick={async () => {
                          await api.feedRemove(f.id);
                          await loadSettingsPanels();
                        }}
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>
                ))}

                <div style={{ display: 'flex', flexDirection: 'column', gap: 8, background: 'var(--card-2)', padding: 12, borderRadius: 10 }}>
                  <input
                    className="input"
                    placeholder="Label (e.g. Canvas)"
                    value={feedLabel}
                    onChange={(e) => setFeedLabel(e.target.value)}
                  />
                  <input
                    className="input"
                    placeholder="https://... or webcal://..."
                    value={feedLink}
                    onChange={(e) => setFeedLink(e.target.value)}
                  />
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                  <Select
                    value={feedGroup}
                    onChange={setFeedGroup}
                    width={140}
                    options={[
                      { value: '', label: 'No group' },
                      ...groups.map((g) => ({ value: g.id, label: g.name, color: g.color })),
                    ]}
                    ariaLabel="Group for the new feed"
                  />
                  <button
                    className="btn btn-primary"
                    onClick={async () => {
                      try {
                        await api.feedAdd(feedLabel, feedLink, feedGroup || null);
                        setFeedLabel('');
                        setFeedLink('');
                        setFeedGroup('');
                        await loadSettingsPanels();
                      } catch (e: any) {
                        setStatusMsg(String(e));
                      }
                    }}
                  >
                    Add feed
                  </button>
                  </div>
                </div>
              </div>
            )}

            {tab === 'email' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                {!secretsOk.ok && (
                  <div style={{ color: 'var(--danger)', fontSize: 12.5 }}>
                    {secretsOk.message}
                  </div>
                )}

                {accounts.map((a) => (
                  <div
                    key={a.id}
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      padding: 10,
                      borderRadius: 8,
                      background: 'var(--card-2)',
                      border: editingAcctId === a.id ? '1px solid var(--accent)' : '1px solid transparent',
                    }}
                  >
                    <div>
                      <div style={{ fontWeight: 600 }}>{a.label}</div>
                      <div style={{ fontSize: 11.5, color: a.lastError ? 'var(--danger)' : 'var(--muted)' }}>
                        {a.address} · {a.lastError ?? a.status}
                      </div>
                    </div>
                    <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                      <input
                        type="checkbox"
                        checked={a.enabled}
                        onChange={async (e) => {
                          await api.accountUpdate(a.id, { enabled: e.target.checked });
                          await loadSettingsPanels();
                        }}
                      />
                      <button
                        className="btn"
                        onClick={async () => {
                          const r = await api.accountTest(a.id);
                          setStatusMsg(r.ok ? 'IMAP sign-in OK.' : `Error: ${r.message}`);
                          await loadSettingsPanels();
                        }}
                      >
                        Test
                      </button>
                      <button
                        className="btn"
                        onClick={async () => {
                          try {
                            const msgs = await api.accountRecent(a.id);
                            setRecentMail({ label: a.label, msgs });
                          } catch (e: any) {
                            setStatusMsg(String(e));
                          }
                        }}
                      >
                        Recent
                      </button>
                      <button
                        className="btn btn-icon btn-ghost"
                        title="Edit account"
                        onClick={() => {
                          setEditingAcctId(a.id);
                          setAcctLabel(a.label);
                          setAcctAddr(a.address);
                          setAcctProvider(a.provider);
                          setAcctHost(a.host || '');
                          setAcctPort(String(a.port || 993));
                          setAcctPass('');
                          setAcctHint('');
                        }}
                      >
                        <Pencil size={13} />
                      </button>
                      <button
                        className="btn btn-icon btn-ghost"
                        title="Delete account"
                        onClick={async () => {
                          await api.accountRemove(a.id);
                          if (editingAcctId === a.id) resetAccountForm();
                          await loadSettingsPanels();
                        }}
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>
                ))}

                {recentMail && (
                  <div style={{ background: 'var(--card-2)', padding: 10, borderRadius: 8 }}>
                    <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 6 }}>
                      <strong style={{ fontSize: 12.5 }}>Recent mail ({recentMail.label})</strong>
                      <button className="btn btn-icon btn-ghost" onClick={() => setRecentMail(null)}>
                        <X size={13} />
                      </button>
                    </div>
                    {recentMail.msgs.map((m) => (
                      <div key={m.uid} style={{ fontSize: 12, padding: '3px 0', borderTop: '1px solid var(--border)' }}>
                        <strong>{m.subject || '(No subject)'}</strong> — <span style={{ color: 'var(--muted)' }}>{m.from}</span>
                      </div>
                    ))}
                  </div>
                )}

                <div style={{ display: 'flex', flexDirection: 'column', gap: 8, background: 'var(--card-2)', padding: 12, borderRadius: 10 }}>
                  <div style={{ fontWeight: 600, fontSize: 13 }}>
                    {editingAcctId ? 'Edit IMAP Account' : 'Add IMAP Account'}
                  </div>
                  <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
                    <input
                      className="input"
                      placeholder="Email address"
                      value={acctAddr}
                      onChange={(e) => handleGuessEmail(e.target.value)}
                    />
                    <input
                      className="input"
                      placeholder="Label (optional)"
                      value={acctLabel}
                      onChange={(e) => setAcctLabel(e.target.value)}
                    />
                  </div>
                  {acctHint && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{acctHint}</div>}
                  <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
                    <Select
                      value={acctProvider}
                      onChange={setAcctProvider}
                      options={[
                        { value: 'gmail', label: 'Gmail (App Password)' },
                        { value: 'yahoo', label: 'Yahoo (App Password)' },
                        { value: 'icloud', label: 'iCloud (App Password)' },
                        { value: 'other', label: 'Other IMAP' },
                      ]}
                      ariaLabel="Email provider"
                    />
                    <input
                      type="password"
                      className="input"
                      placeholder={editingAcctId ? 'New app password (leave blank to keep current)' : 'App password'}
                      value={acctPass}
                      onChange={(e) => setAcctPass(e.target.value)}
                    />
                  </div>
                  {acctProvider === 'other' && (
                    <div style={{ display: 'grid', gridTemplateColumns: '2fr 1fr', gap: 8 }}>
                      <input
                        className="input"
                        placeholder="IMAP host (e.g. imap.school.edu)"
                        value={acctHost}
                        onChange={(e) => setAcctHost(e.target.value)}
                      />
                      <input
                        className="input"
                        placeholder="Port (993)"
                        value={acctPort}
                        onChange={(e) => setAcctPort(e.target.value)}
                      />
                    </div>
                  )}
                  {currentPreset && (
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', fontSize: 11.5, color: 'var(--muted)' }}>
                      <span>{currentPreset.note}</span>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ color: 'var(--accent)', display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }}
                        onClick={() => api.openExternal(currentPreset.url)}
                      >
                        Get app password <ExternalLink size={11} />
                      </button>
                    </div>
                  )}
                  <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                    {editingAcctId && (
                      <button type="button" className="btn" onClick={resetAccountForm}>
                        Cancel
                      </button>
                    )}
                    <button
                      className="btn btn-primary"
                      style={{ minWidth: 112, justifyContent: 'center' }}
                      onClick={async () => {
                        try {
                          if (editingAcctId) {
                            await api.accountUpdate(editingAcctId, {
                              label: acctLabel.trim() || acctAddr.trim(),
                              address: acctAddr.trim(),
                              provider: acctProvider,
                              ...(acctProvider === 'other'
                                ? { host: acctHost.trim(), port: Number(acctPort) || 993 }
                                : {}),
                              ...(acctPass.trim() ? { password: acctPass.trim() } : {}),
                            });
                            resetAccountForm();
                            setStatusMsg('Account updated.');
                          } else {
                            await api.accountAdd({
                              label: acctLabel || undefined,
                              address: acctAddr,
                              provider: acctProvider,
                              host: acctProvider === 'other' ? acctHost : undefined,
                              port: acctProvider === 'other' ? Number(acctPort) || 993 : undefined,
                              password: acctPass,
                            });
                            resetAccountForm();
                            setStatusMsg('Account added.');
                          }
                          await loadSettingsPanels();
                        } catch (e: any) {
                          setStatusMsg(String(e));
                        }
                      }}
                    >
                      {editingAcctId ? 'Save changes' : 'Add account'}
                    </button>
                  </div>
                </div>
              </div>
            )}

            {tab === 'checks' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <span style={{ fontSize: 12.5 }}>Extra check after</span>
                  <input
                    type="number"
                    min={1}
                    max={500}
                    className="input"
                    style={{ width: 80 }}
                    value={thresholdInput}
                    onChange={(e) => setThresholdInput(e.target.value)}
                  />
                  <span style={{ fontSize: 12.5 }}>new emails</span>
                  <button
                    className="btn"
                    onClick={async () => {
                      await api.checksSetThreshold(Number(thresholdInput) || 10);
                      setStatusMsg('Threshold updated.');
                      await onRefreshData();
                    }}
                  >
                    Save
                  </button>
                </div>

                <div>
                  <div style={{ fontWeight: 700, marginBottom: 8 }}>Recent checks</div>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    {(checks?.runs ?? []).length === 0 ? (
                      <div style={{ fontSize: 12.5, color: 'var(--muted)' }}>No checks run yet.</div>
                    ) : (
                      checks!.runs.map((r) => (
                        <div
                          key={r.id}
                          style={{
                            display: 'grid',
                            gridTemplateColumns: '110px 80px 1fr',
                            gap: 10,
                            padding: '6px 8px',
                            background: 'var(--card-2)',
                            borderRadius: 6,
                            fontSize: 12,
                          }}
                        >
                          <span style={{ color: 'var(--muted)' }}>
                            {new Date(r.startedAt).toLocaleString([], {
                              month: 'short',
                              day: 'numeric',
                              hour: 'numeric',
                              minute: '2-digit',
                            })}
                          </span>
                          <span style={{ fontWeight: 600 }}>{r.kind}</span>
                          <span style={{ color: r.error ? 'var(--danger)' : 'var(--text)' }}>
                            {r.error ?? r.summary ?? 'Done'}
                          </span>
                        </div>
                      ))
                    )}
                  </div>
                </div>

                <div style={{ borderTop: '1px solid var(--border)', paddingTop: 14, display: 'flex', gap: 8 }}>
                  <button
                    className="btn"
                    onClick={async () => {
                      const json = await api.exportBackup();
                      const res = await api.saveFile('agenda-backup.json', json);
                      setStatusMsg(res === 'saved' ? 'Backup exported.' : 'Export cancelled.');
                    }}
                  >
                    Export backup (.json)
                  </button>

                  <label className="btn" style={{ cursor: 'pointer' }}>
                    Restore backup
                    <input
                      type="file"
                      accept=".json"
                      style={{ display: 'none' }}
                      onChange={async (e) => {
                        const f = e.target.files?.[0];
                        if (!f) return;
                        try {
                          await api.importBackup(await f.text());
                          await onRefreshData();
                          setStatusMsg('Backup restored.');
                        } catch (err: any) {
                          setStatusMsg(String(err));
                        }
                      }}
                    />
                  </label>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
