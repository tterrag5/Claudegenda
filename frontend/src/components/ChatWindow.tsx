import { useEffect, useRef, useState, type ClipboardEvent } from 'react';
import {
  ArrowUp,
  File as FileIcon,
  FolderOpen,
  MessageCircle,
  MessageSquarePlus,
  Paperclip,
  Square,
  X,
} from 'lucide-react';
import type { ChatTurn, FileTextPayload, ImageDataPayload, Proposal } from '../types';
import { encodeImageForAi, extractPdfText } from '../utils';
import { useClampScroll } from '../useClampScroll';
import { api, listenEvent } from '../api';

/** The one conversation with the AI: Ask AI and Review both use it. Lives in App while Agenda runs. */
export interface ChatSession {
  id: string;
  /** Set from the first message, or "Review · <date>". */
  title: string;
  updatedAt: number;
  history: ChatTurn[];
  proposals: Proposal[];
  /** Unticked proposals are `false`; anything missing counts as ticked. */
  selected: Record<string, boolean>;
  /** Files already sent in this chat; they go along with every later message too. */
  files: File[];
  /** Files attached in the message box, not sent yet. */
  pending: File[];
  /** Review suggestions loaded into this chat; those not applied are dismissed on Apply. */
  reviewIds: string[];
}

export const emptyChat = (title = ''): ChatSession => ({
  id: `chat_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`,
  title,
  updatedAt: Date.now(),
  history: [],
  proposals: [],
  selected: {},
  files: [],
  pending: [],
  reviewIds: [],
});

const SECTIONS: [string, string[]][] = [
  ['Add', ['add_group', 'add_task', 'add_event']],
  ['Calendar feeds', ['add_feed', 'delete_feed']],
  ['Change', ['edit_group', 'edit_task', 'edit_event', 'set_check_times']],
  ['Delete', ['delete_task', 'delete_event', 'delete_group']],
];

const MAX_TEXT_FILE = 2_000_000; // bytes; bigger files are skipped
const MAX_TOTAL_TEXT = 600_000; // characters sent per message
const MAX_IMAGES = 12;
const SKIP_DIRS = ['.git', 'node_modules', '__pycache__', '.venv', 'target', 'dist', 'build'];

const pathOf = (f: File) => (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;

/** Folder picks bring junk along (VCS, dependencies, hidden files); leave those out. */
function wanted(f: File): boolean {
  const parts = pathOf(f).split('/');
  return !parts.some((p, i) => (i < parts.length - 1 && SKIP_DIRS.includes(p)) || p.startsWith('.'));
}

/** Files the user copied in a file manager arrive as `file://` URIs, not as files. */
function copiedFileUris(data: DataTransfer): string[] {
  const lists = [data.getData('text/uri-list'), data.getData('x-special/gnome-copied-files'), data.getData('text/plain')];
  for (const raw of lists) {
    const lines = raw
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith('#') && l !== 'copy' && l !== 'cut');
    if (lines.length && lines.every((l) => l.startsWith('file://'))) return lines;
  }
  return [];
}

function fileFromBase64(path: string, b64: string): File {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  const f = new File([bytes], path.split('/').pop() || path);
  if (path.includes('/')) Object.defineProperty(f, 'webkitRelativePath', { value: path });
  return f;
}

/** Screenshots paste as "image.png" every time; give each one its own name. */
function namePasted(f: File, n: number): File {
  if (!/^image\.\w+$/.test(f.name) && f.name) return f;
  const ext = (f.type.split('/')[1] || 'png').replace('jpeg', 'jpg');
  return new File([f], `Pasted image ${n}.${ext}`, { type: f.type });
}

async function looksBinary(f: File): Promise<boolean> {
  const head = new Uint8Array(await f.slice(0, 4096).arrayBuffer());
  return head.includes(0);
}

/** Images go as images, PDFs as their text, anything else readable as text; the rest is skipped. */
async function readFiles(files: File[]) {
  const images: ImageDataPayload[] = [];
  const fileTexts: FileTextPayload[] = [];
  const skipped: string[] = [];
  let total = 0;
  for (const f of files) {
    const name = pathOf(f);
    const lower = name.toLowerCase();
    try {
      if (f.type.startsWith('image/') || /\.(png|jpe?g|webp|gif|bmp|heic)$/.test(lower)) {
        if (images.length >= MAX_IMAGES) {
          skipped.push(`${name} (more than ${MAX_IMAGES} images)`);
          continue;
        }
        images.push(await encodeImageForAi(f));
        continue;
      }
      let content: string;
      if (lower.endsWith('.pdf') || f.type === 'application/pdf') {
        content = await extractPdfText(f);
      } else if (f.size > MAX_TEXT_FILE) {
        skipped.push(`${name} (too big)`);
        continue;
      } else if (await looksBinary(f)) {
        skipped.push(`${name} (not text)`);
        continue;
      } else {
        content = await f.text();
      }
      if (total + content.length > MAX_TOTAL_TEXT) {
        skipped.push(`${name} (too much text in one message)`);
        continue;
      }
      total += content.length;
      fileTexts.push({ name, content });
    } catch (e: any) {
      skipped.push(`${name} (${String(e?.message || e)})`);
    }
  }
  return { images, fileTexts, skipped };
}

export const isEmptyChat = (c: ChatSession) =>
  c.history.length === 0 && c.proposals.length === 0 && c.files.length === 0 && c.pending.length === 0;

interface ChatWindowProps {
  /** All saved chats, newest first, for the list on the left. */
  chats: ChatSession[];
  onSelectChat: (id: string) => void;
  onNewChat: () => void;
  onDeleteChat: (id: string) => void;
  session: ChatSession;
  setSession: (update: (s: ChatSession) => ChatSession) => void;
  /** A message to send as soon as the window opens (from Add or an item's "Ask AI"). */
  queued: string | null;
  onQueuedTaken: () => void;
  onApplied: () => Promise<void>;
  onClose: () => void;
}

/** The AI chat: saved chats on the left, the conversation, and proposed changes the user ticks and applies. */
export function ChatWindow({
  chats,
  onSelectChat,
  onNewChat,
  onDeleteChat,
  session,
  setSession,
  queued,
  onQueuedTaken,
  onApplied,
  onClose,
}: ChatWindowProps) {
  const [input, setInput] = useState('');
  const [working, setWorking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<string[]>([]);
  const [error, setError] = useState('');
  const [attachOpen, setAttachOpen] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const endRef = useRef<HTMLDivElement | null>(null);
  const boxRef = useRef<HTMLTextAreaElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const threadRef = useRef<HTMLDivElement | null>(null);
  const sideRef = useRef<HTMLDivElement | null>(null);
  useClampScroll(listRef);
  useClampScroll(threadRef);
  useClampScroll(sideRef);
  const { history, proposals, selected, files, pending } = session;

  useEffect(() => {
    endRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [history.length, progress.length, working]);

  useEffect(() => {
    let alive = true;
    let off = () => {};
    listenEvent<string>('assistant-progress', (line) => {
      setProgress((prev) => [...prev, line]);
    }).then((u) => {
      if (alive) off = u;
      else u();
    });
    return () => {
      alive = false;
      off();
    };
  }, []);

  // The message box grows with its text, up to a limit.
  useEffect(() => {
    const el = boxRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  }, [input]);

  const say = (role: ChatTurn['role'], content: string) =>
    setSession((s) => ({ ...s, history: [...s.history, { role, content }] }));

  const addFiles = (list: FileList | File[] | null) => {
    const picked = Array.from(list ?? []).filter(wanted);
    if (picked.length) setSession((s) => ({ ...s, pending: [...s.pending, ...picked] }));
    setAttachOpen(false);
  };

  const pasteCount = useRef(0);
  const onPaste = (e: ClipboardEvent) => {
    const uris = copiedFileUris(e.clipboardData);
    if (uris.length) {
      e.preventDefault();
      api
        .readPastedFiles(uris)
        .then((got) => addFiles(got.map((g) => fileFromBase64(g.name, g.dataB64))))
        .catch((err) => say('assistant', `Couldn't read the pasted files: ${String(err?.message || err)}`));
      return;
    }
    const files = Array.from(e.clipboardData.files);
    if (files.length) {
      e.preventDefault();
      addFiles(files.map((f) => namePasted(f, ++pasteCount.current)));
    }
  };

  // Every turn sends the attached files again, so later replies can refer to them.
  const send = async (message: string) => {
    const text = message.trim();
    if (working || (!text && pending.length === 0)) return;
    setError('');
    setWorking(true);
    setProgress([]);
    setInput('');
    const priorHistory = history;
    const allFiles = [...files, ...pending];
    const names = pending.map((f) => pathOf(f));
    const shown = text || `Attached ${pending.length} file${pending.length === 1 ? '' : 's'}`;
    setSession((s) => ({
      ...s,
      title: s.title || shown.replace(/\s+/g, ' ').slice(0, 48),
      files: allFiles,
      pending: [],
      history: [
        ...s.history,
        { role: 'user', content: text, attachments: names.length ? names : undefined },
      ],
    }));
    try {
      const { images, fileTexts, skipped } = await readFiles(allFiles);
      if (skipped.length > 0) setProgress([`Skipped ${skipped.length} file(s): ${skipped.slice(0, 4).join(', ')}${skipped.length > 4 ? '…' : ''}`]);
      const res = await api.assistantRun({
        message: text || 'Add what is in the attached files.',
        images,
        fileTexts,
        history: priorHistory.map((t) => ({
          role: t.role,
          content: t.attachments?.length
            ? `${t.content}\n[Attached: ${t.attachments.join(', ')}]`.trim()
            : t.content,
        })),
        proposals,
      });
      setSession((s) => ({
        ...s,
        proposals: res.proposals,
        history: [
          ...s.history,
          {
            role: 'assistant',
            content: skipped.length
              ? `${res.reply}\n\n(Skipped ${skipped.length} attached file${skipped.length === 1 ? '' : 's'}: ${skipped.join(', ')})`
              : res.reply,
          },
        ],
      }));
    } catch (e: any) {
      const msg = String(e?.message || e);
      say('assistant', msg === 'Stopped.' ? 'Stopped.' : `Error: ${msg}`);
    } finally {
      setWorking(false);
    }
  };

  useEffect(() => {
    if (queued !== null) {
      onQueuedTaken();
      if (queued.trim()) void send(queued);
    }
    // Only on open: the queued message comes from the window that opened the chat.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const close = () => {
    if (working) void api.assistantCancel();
    onClose();
  };

  const chosen = proposals.filter((p) => selected[p.id] !== false);

  const apply = async () => {
    if (chosen.length === 0) return;
    setBusy(true);
    setError('');
    try {
      const kept = new Set(chosen.map((p) => p.suggestionId).filter(Boolean));
      const dismiss = session.reviewIds.filter((id) => !kept.has(id));
      const res = await api.assistantApply(chosen, dismiss);
      await onApplied();
      const failed = (p: Proposal) => res.errors.some((e) => e.startsWith(`${p.summary}:`));
      setSession((s) => ({
        ...s,
        // Unticked ones stay for more discussion; their Review items were settled above.
        proposals: s.proposals.filter((p) => !chosen.includes(p) || failed(p)),
        reviewIds: [],
        history: [
          ...s.history,
          {
            role: 'assistant',
            content:
              `Applied ${res.applied} change${res.applied === 1 ? '' : 's'}.` +
              (dismiss.length > 0
                ? ` Dismissed ${dismiss.length} Review item${dismiss.length === 1 ? '' : 's'}.`
                : ''),
          },
        ],
      }));
      if (res.errors.length > 0) setError(`Some changes didn't apply:\n${res.errors.join('\n')}`);
    } catch (e: any) {
      setError(String(e?.message || e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={close}>
      <div
        className="modal chat-modal"
        onClick={(e) => {
          e.stopPropagation();
          setAttachOpen(false);
        }}
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          addFiles(e.dataTransfer.files);
        }}
      >
        <div className="modal-header">
          <span style={{ fontWeight: 700, fontSize: 15 }}>Chat</span>
          <div style={{ display: 'flex', gap: 6 }}>
            <button type="button" className="btn btn-icon btn-ghost" onClick={close}>
              <X size={16} />
            </button>
          </div>
        </div>

        <div className="chat-body">
          <nav className="chat-list">
            <button
              type="button"
              className="btn"
              style={{ width: '100%', justifyContent: 'center' }}
              disabled={working || busy || isEmptyChat(session)}
              onClick={() => {
                setError('');
                onNewChat();
              }}
            >
              <MessageSquarePlus size={13} /> New chat
            </button>
            <div className="chat-list-items" ref={listRef}>
              {chats
                .filter((c) => !isEmptyChat(c) || c.id === session.id)
                .map((c) => (
                  <div
                    key={c.id}
                    className={`chat-list-item ${c.id === session.id ? 'active' : ''}`}
                    title={c.title || 'New chat'}
                  >
                    <button
                      type="button"
                      className="chat-list-open"
                      disabled={working || busy}
                      onClick={() => {
                        setConfirmDelete(null);
                        setError('');
                        onSelectChat(c.id);
                      }}
                    >
                      <span className="chat-list-title">{c.title || 'New chat'}</span>
                      <span className="chat-list-date">
                        {new Date(c.updatedAt).toLocaleDateString([], { month: 'short', day: 'numeric' })}
                        {c.proposals.length > 0 ? ` · ${c.proposals.length} pending` : ''}
                      </span>
                    </button>
                    <button
                      type="button"
                      className={`chat-list-del ${confirmDelete === c.id ? 'confirm' : ''}`}
                      disabled={working || busy}
                      title={confirmDelete === c.id ? 'Click again to delete' : 'Delete chat'}
                      onClick={() => {
                        if (confirmDelete === c.id) {
                          setConfirmDelete(null);
                          onDeleteChat(c.id);
                        } else {
                          setConfirmDelete(c.id);
                        }
                      }}
                    >
                      {confirmDelete === c.id ? 'Delete?' : <X size={12} />}
                    </button>
                  </div>
                ))}
            </div>
          </nav>
          <div className="chat-main">
            <div className="chat-thread" ref={threadRef}>
              {history.length === 0 && !working && (
                <div className="chat-empty">
                  <div style={{ fontWeight: 700, fontSize: 15 }}>What do you need?</div>
                  <div>
                    Ask about your agenda, add a class schedule, find a school calendar, or move, fix and
                    remove things. Attach files or a whole folder with the paperclip, or paste or drop them in. Changes wait on the
                    right until you apply them.
                  </div>
                </div>
              )}
              {history.map((turn, idx) => (
                <div key={idx} className={`chat-msg ${turn.role}`}>
                  {turn.attachments && turn.attachments.length > 0 && (
                    <div className="chat-msg-files">
                      {turn.attachments.slice(0, 6).map((n) => (
                        <span key={n} className="chat-msg-file" title={n}>
                          <FileIcon size={11} /> {n.split('/').pop()}
                        </span>
                      ))}
                      {turn.attachments.length > 6 && (
                        <span className="chat-msg-file">+{turn.attachments.length - 6} more</span>
                      )}
                    </div>
                  )}
                  {turn.content}
                </div>
              ))}
              {working && (
                <div className="chat-msg assistant working">
                  {progress.length === 0
                    ? 'Thinking…'
                    : progress.slice(-5).map((line, i) => <div key={i}>{line}</div>)}
                </div>
              )}
              <div ref={endRef} />
            </div>

            {error && <div className="chat-error">{error}</div>}

            <div className="chat-composer">
              {pending.length > 0 && (
                <div className="chip-row" style={{ padding: '2px 2px 6px' }}>
                  {pending.slice(0, 8).map((f, idx) => (
                    <span key={`${pathOf(f)}-${idx}`} className="chip-btn" title={pathOf(f)}>
                      <FileIcon size={11} />
                      <span style={{ maxWidth: 160, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        {f.name}
                      </span>
                      <button
                        type="button"
                        disabled={working}
                        onClick={() =>
                          setSession((s) => ({ ...s, pending: s.pending.filter((_, i) => i !== idx) }))
                        }
                        className="chip-x"
                        aria-label={`Remove ${f.name}`}
                      >
                        <X size={11} />
                      </button>
                    </span>
                  ))}
                  {pending.length > 8 && (
                    <button
                      type="button"
                      className="chip-btn"
                      disabled={working}
                      onClick={() => setSession((s) => ({ ...s, pending: [] }))}
                    >
                      +{pending.length - 8} more · remove all
                    </button>
                  )}
                </div>
              )}
              <div className="chat-composer-row">
                <div style={{ position: 'relative' }} onClick={(e) => e.stopPropagation()}>
                  <button
                    type="button"
                    className="btn btn-icon"
                    title="Attach files or a folder"
                    disabled={working}
                    onClick={() => setAttachOpen((v) => !v)}
                  >
                    <Paperclip size={15} />
                  </button>
                  {attachOpen && (
                    <div className="chat-attach-menu">
                      <label>
                        <FileIcon size={13} /> Files…
                        <input
                          type="file"
                          multiple
                          style={{ display: 'none' }}
                          onChange={(e) => {
                            addFiles(e.target.files);
                            e.target.value = '';
                          }}
                        />
                      </label>
                      <label>
                        <FolderOpen size={13} /> Folder…
                        <input
                          type="file"
                          multiple
                          webkitdirectory=""
                          style={{ display: 'none' }}
                          onChange={(e) => {
                            addFiles(e.target.files);
                            e.target.value = '';
                          }}
                        />
                      </label>
                    </div>
                  )}
                </div>
                <textarea
                  ref={boxRef}
                  autoFocus
                  rows={1}
                  className="chat-input"
                  placeholder="Message the AI…  (Shift+Enter for a new line)"
                  value={input}
                  disabled={busy}
                  onChange={(e) => setInput(e.target.value)}
                  onPaste={onPaste}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && !e.shiftKey) {
                      e.preventDefault();
                      void send(input);
                    }
                  }}
                />
                {working ? (
                  <button
                    type="button"
                    className="btn btn-icon chat-send"
                    title="Stop"
                    onClick={() => void api.assistantCancel()}
                  >
                    <Square size={13} />
                  </button>
                ) : (
                  <button
                    type="button"
                    className="btn btn-primary btn-icon chat-send"
                    title="Send"
                    disabled={busy || (!input.trim() && pending.length === 0)}
                    onClick={() => void send(input)}
                  >
                    <ArrowUp size={15} />
                  </button>
                )}
              </div>
            </div>
          </div>

          <aside className="chat-side">
            <div className="chat-side-head">
              <span>Proposed changes</span>
              <span style={{ color: 'var(--muted)', fontWeight: 500 }}>
                {proposals.length > 0 ? `${chosen.length}/${proposals.length}` : ''}
              </span>
            </div>
            <div className="chat-side-list" ref={sideRef}>
              {proposals.length === 0 ? (
                <div style={{ fontSize: 12.5, color: 'var(--muted)', padding: 4 }}>
                  Nothing yet. What the AI wants to add, change or delete shows up here for you to tick.
                </div>
              ) : (
                SECTIONS.map(([heading, actions]) => {
                  const items = proposals.filter((p) => actions.includes(p.action));
                  if (items.length === 0) return null;
                  return (
                    <div key={heading} style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span className="chat-side-label">{heading}</span>
                      {items.map((p) => {
                        const notes = (p.data as { notes?: string } | null)?.notes;
                        return (
                          <div key={p.id} className="chat-change">
                            <input
                              type="checkbox"
                              className="task-check"
                              checked={selected[p.id] !== false}
                              disabled={working || busy}
                              onChange={(e) => {
                                const on = e.target.checked;
                                setSession((s) => ({ ...s, selected: { ...s.selected, [p.id]: on } }));
                              }}
                            />
                            <div style={{ minWidth: 0, flex: 1 }}>
                              <div
                                style={{
                                  fontWeight: 600,
                                  fontSize: 12.5,
                                  color: p.action.startsWith('delete_') ? 'var(--danger)' : undefined,
                                }}
                              >
                                {p.summary}
                              </div>
                              {p.before && !p.action.startsWith('delete_') && (
                                <div className="chat-change-meta">Now: {p.before}</div>
                              )}
                              {p.source && <div className="chat-change-meta">From {p.source}</div>}
                              {notes && <div className="chat-change-notes">{notes}</div>}
                            </div>
                            <button
                              type="button"
                              className="btn btn-icon btn-ghost"
                              disabled={working || busy}
                              title="Ask the AI what this is"
                              onClick={() =>
                                void send(
                                  `What is ${p.id} (${p.summary})? Look it up if you need to, tell me briefly, and put a short explanation in its notes.`,
                                )
                              }
                            >
                              <MessageCircle size={14} />
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  );
                })
              )}
            </div>
            <div className="chat-side-foot">
              <button
                type="button"
                className="btn btn-primary"
                style={{ width: '100%', justifyContent: 'center' }}
                disabled={busy || working || chosen.length === 0}
                onClick={apply}
              >
                {busy ? 'Applying…' : `Apply ${chosen.length || ''} selected`.replace('  ', ' ')}
              </button>
            </div>
          </aside>
        </div>
      </div>
    </div>
  );
}
