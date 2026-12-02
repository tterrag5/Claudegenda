import { useCallback, useEffect, useRef, useState } from 'react';
import { api, isTauri, listenEvent } from './api';
import { UpdateBar } from './components/UpdateBar';
import { AddModal } from './components/AddModal';
import { CalendarCard } from './components/CalendarCard';
import { ChatWindow, emptyChat, isEmptyChat, type ChatSession } from './components/ChatWindow';
import { ItemDetails, type Viewing } from './components/ItemDetails';
import { ScheduleCard } from './components/ScheduleCard';
import { SettingsModal, type SettingsTab } from './components/SettingsModal';
import { TodayCard } from './components/TodayCard';
import { TopBar } from './components/TopBar';
import { WhiskersCard } from './components/WhiskersCard';
import type { ChecksStatus, Group, ScheduleItem, Suggestion, Task } from './types';
import { matchesRepeat, todayIso } from './utils';

/** The whole window: top bar, the cards, and whichever modal or chat is open. Owns the app data and saved chats. */
export function App() {
  const [theme, setTheme] = useState<'dark' | 'light'>('dark');
  const [scheduleView, setScheduleView] = useState<'list' | 'timeline'>('list');
  const [selectedDate, setSelectedDate] = useState<string>(todayIso());

  const [groups, setGroups] = useState<Group[]>([
    { id: 'grp_school', name: 'School', color: '#60a5fa', sortOrder: 0 },
    { id: 'grp_work', name: 'Work', color: '#f59e0b', sortOrder: 1 },
    { id: 'grp_personal', name: 'Personal', color: '#34d399', sortOrder: 2 },
  ]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [schedule, setSchedule] = useState<ScheduleItem[]>([]);
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  const [checks, setChecks] = useState<ChecksStatus | null>(null);

  const [addOpen, setAddOpen] = useState(false);
  const [addDate, setAddDate] = useState<string | null>(null);
  const [editingTask, setEditingTask] = useState<Task | null>(null);
  const [editingSchedule, setEditingSchedule] = useState<ScheduleItem | null>(null);

  const [groupFilter, setGroupFilter] = useState('all');
  const [chatOpen, setChatOpen] = useState(false);
  // Saved chats, newest first; `chatId` is the one on screen.
  const [chats, setChats] = useState<ChatSession[]>([]);
  const [chatId, setChatId] = useState('');
  const [chatQueued, setChatQueued] = useState<string | null>(null);
  const [viewing, setViewing] = useState<Viewing | null>(null);
  const chatsRef = useRef(chats);
  chatsRef.current = chats;
  const chatIdRef = useRef(chatId);
  chatIdRef.current = chatId;
  const savedAt = useRef<Record<string, number>>({});

  const updateChat = useCallback((id: string, update: (c: ChatSession) => ChatSession) => {
    setChats((list) => list.map((c) => (c.id === id ? { ...update(c), updatedAt: Date.now() } : c)));
  }, []);

  /** The chat to show: the current one, or a new one when `fresh` (an empty current chat is reused). */
  const ensureChat = (fresh: boolean, title = ''): string => {
    const cur = chatsRef.current.find((c) => c.id === chatIdRef.current);
    if (cur && (!fresh || isEmptyChat(cur))) {
      if (title && !cur.title) updateChat(cur.id, (c) => ({ ...c, title }));
      return cur.id;
    }
    const c = emptyChat(title);
    chatsRef.current = [c, ...chatsRef.current];
    setChats((list) => [c, ...list]);
    chatIdRef.current = c.id;
    setChatId(c.id);
    return c.id;
  };

  // Load saved chats once; save changed, non-empty chats shortly after they change.
  useEffect(() => {
    if (!isTauri()) return;
    api
      .chatsList()
      .then((list) => {
        const loaded = list.map((c) => {
          savedAt.current[c.id] = c.updatedAt;
          const d = (c.data ?? {}) as Partial<ChatSession>;
          return {
            id: c.id,
            title: c.title,
            updatedAt: c.updatedAt,
            history: d.history ?? [],
            proposals: d.proposals ?? [],
            selected: d.selected ?? {},
            reviewIds: d.reviewIds ?? [],
            files: [],
            pending: [],
          } as ChatSession;
        });
        setChats((cur) => [...cur.filter((c) => !loaded.some((l) => l.id === c.id)), ...loaded]);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    const t = setTimeout(() => {
      for (const c of chats) {
        if (isEmptyChat(c) || savedAt.current[c.id] === c.updatedAt) continue;
        savedAt.current[c.id] = c.updatedAt;
        void api
          .chatSave({
            id: c.id,
            title: c.title || 'New chat',
            updatedAt: c.updatedAt,
            data: { history: c.history, proposals: c.proposals, selected: c.selected, reviewIds: c.reviewIds },
          })
          .catch(() => {});
      }
    }, 600);
    return () => clearTimeout(t);
  }, [chats]);

  const openChat = (fresh: boolean, message: string | null = null) => {
    ensureChat(fresh);
    setChatQueued(message);
    setChatOpen(true);
  };

  /** Opens a new chat (named after today) with everything Check found. */
  const openReview = async () => {
    if (isTauri()) {
      const pending = await api.suggestionsList('pending').catch(() => []);
      if (!pending.some((x) => x.source !== 'planner')) {
        if (!chatsRef.current.some((c) => c.id === chatIdRef.current) && chatsRef.current.length > 0) {
          setChatId(chatsRef.current[0].id);
          chatIdRef.current = chatsRef.current[0].id;
        }
        openChat(false);
        return;
      }
    }
    const id = ensureChat(true, `Review · ${new Date().toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' })}`);
    setChatOpen(true);
    if (!isTauri()) return;
    try {
      const existing = chatsRef.current.find((c) => c.id === id)?.proposals ?? [];
      const res = await api.assistantReviewLoad(existing);
      updateChat(id, (c) => {
        const known = new Set(c.proposals.map((p) => p.id));
        const added = res.proposals.filter((p) => !known.has(p.id));
        const ids = added.map((p) => p.suggestionId).filter((x): x is string => Boolean(x));
        let intro =
          added.length === 0
            ? 'Nothing new from Check to review.'
            : `Check found ${added.length} thing${added.length === 1 ? '' : 's'} in your email and calendars (on the right, ticked). Ask me about any of them, or untick what you don't want. Apply adds the ticked ones and dismisses the rest.`;
        if (res.skipped.length > 0) {
          intro += `\n\nSkipped ${res.skipped.length} already in your agenda or unusable:\n${res.skipped.join('\n')}`;
        }
        return {
          ...c,
          proposals: res.proposals,
          reviewIds: [...c.reviewIds, ...ids],
          history: [...c.history, { role: 'assistant', content: intro }],
        };
      });
      await loadAll();
    } catch (e: any) {
      updateChat(id, (c) => ({
        ...c,
        history: [...c.history, { role: 'assistant', content: `Couldn't load Review: ${String(e?.message || e)}` }],
      }));
    }
  };
  const openReviewRef = useRef(openReview);
  openReviewRef.current = openReview;
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>('general');
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState('');
  const [fakeMode, setFakeMode] = useState(false);

  const loadAll = useCallback(async () => {
    if (!isTauri()) return;
    const [g, t, s, sg, ck, st, clis] = await Promise.all([
      api.groupsList(),
      api.tasksList(),
      api.scheduleList(),
      api.suggestionsList('pending'),
      api.checksStatus(),
      api.settingsGetAll(),
      api.aiDetectClis().catch(() => null),
    ]);
    setGroups(g);
    setTasks(t);
    setSchedule(s);
    setSuggestions(sg);
    setChecks(ck);
    if (clis) setFakeMode(Boolean(clis.fakeMode));
    if (st?.general?.theme === 'light' || st?.general?.theme === 'dark') {
      setTheme(st.general.theme);
    }
    if (st?.general?.scheduleView === 'list' || st?.general?.scheduleView === 'timeline') {
      setScheduleView(st.general.scheduleView);
    }
  }, []);

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
  }, [theme]);

  useEffect(() => {
    loadAll();
    let unlistenCheck = () => {};
    let unlistenReview = () => {};
    let unlistenApplyAll = () => {};

    listenEvent('check-finished', () => {
      loadAll();
    }).then((u) => {
      unlistenCheck = u;
    });
    listenEvent('open-review', () => {
      void openReviewRef.current();
    }).then((u) => {
      unlistenReview = u;
    });
    listenEvent('review-apply-all', async () => {
      const pending = await api.suggestionsList('pending');
      const sure = pending
        .filter((s) => s.source !== 'planner' && s.confidence >= 0.75)
        .map((s) => s.id);
      if (sure.length > 0) {
        await api.suggestionsApplyAll(sure);
        await loadAll();
      }
    }).then((u) => {
      unlistenApplyAll = u;
    });

    return () => {
      unlistenCheck();
      unlistenReview();
      unlistenApplyAll();
    };
  }, [loadAll]);

  const saveGeneral = async (nextTheme: 'dark' | 'light', nextView: 'list' | 'timeline') => {
    if (isTauri()) {
      await api.settingSet('general', { theme: nextTheme, scheduleView: nextView });
    }
  };

  const handleToggleTheme = () => {
    const next = theme === 'dark' ? 'light' : 'dark';
    setTheme(next);
    saveGeneral(next, scheduleView);
  };

  const handleChangeTheme = (t: 'dark' | 'light') => {
    setTheme(t);
    saveGeneral(t, scheduleView);
  };

  const handleChangeScheduleView = (m: 'list' | 'timeline') => {
    setScheduleView(m);
    saveGeneral(theme, m);
  };

  const handleToggleTask = async (id: string, completed: boolean) => {
    if (isTauri()) {
      await api.taskToggle(id, completed);
      await loadAll();
    } else {
      setTasks((prev) => prev.map((t) => (t.id === id ? { ...t, completed } : t)));
    }
  };

  const handleSaveTask = async (t: Task) => {
    if (isTauri()) {
      await api.taskUpsert(t);
      await loadAll();
    } else {
      setTasks((prev) => [
        ...prev.filter((x) => x.id !== t.id),
        { ...t, id: t.id || `tsk_${Date.now()}` },
      ]);
    }
  };

  const handleDeleteTask = async (id: string) => {
    if (isTauri()) {
      await api.taskDelete(id);
      await loadAll();
    } else {
      setTasks((prev) => prev.filter((x) => x.id !== id));
    }
  };

  const handleSaveSchedule = async (item: ScheduleItem) => {
    if (isTauri()) {
      await api.scheduleUpsert(item);
      await loadAll();
    } else {
      setSchedule((prev) => [
        ...prev.filter((x) => x.id !== item.id),
        { ...item, id: item.id || `sch_${Date.now()}` },
      ]);
    }
  };

  const handleDeleteSchedule = async (id: string) => {
    if (isTauri()) {
      await api.scheduleDelete(id);
      await loadAll();
    } else {
      setSchedule((prev) => prev.filter((x) => x.id !== id));
    }
  };

  const today = todayIso();
  const dueCount = tasks.filter(
    (t) => !t.completed && t.dueDate && matchesRepeat(t.dueDate, t.repeatRule, today),
  ).length;
  const overdueCount = tasks.filter((t) => !t.completed && t.dueDate && t.dueDate < today).length;
  const reviewSuggestions = suggestions.filter((s) => s.source !== 'planner');
  const plannerSuggestions = suggestions.filter((s) => s.source === 'planner');

  return (
    <div className="app-shell">
      <TopBar
        theme={theme}
        fakeMode={fakeMode}
        onToggleTheme={handleToggleTheme}
        onOpenAdd={() => {
          setEditingTask(null);
          setEditingSchedule(null);
          setAddDate(selectedDate);
          setAddOpen(true);
        }}
        pendingReviewCount={reviewSuggestions.length}
        onOpenReview={() => void openReview()}
        onOpenSettings={() => {
          setSettingsTab('general');
          setSettingsOpen(true);
        }}
        checks={checks}
        onRunCheck={async () => {
          if (!isTauri()) return;
          await api.checksRun();
          setChecks(await api.checksStatus());
        }}
        onSaveCheckTimes={async (times) => {
          if (!isTauri()) return;
          await api.checksSetTimes(times);
          setChecks(await api.checksStatus());
        }}
      />
      <UpdateBar />

      <main className="bento-grid">
        <section className="col-left">
          <WhiskersCard
            dueCount={dueCount}
            overdueCount={overdueCount}
            reviewCount={reviewSuggestions.length}
            onOpenReview={() => void openReview()}
          />
          <TodayCard
            tasks={tasks}
            groups={groups}
            groupFilter={groupFilter}
            onToggleTask={handleToggleTask}
            onEditTask={(t) => setViewing({ task: t })}
          />
        </section>

        <section className="col-center">
          <CalendarCard
            tasks={tasks}
            groupFilter={groupFilter}
            onGroupFilter={setGroupFilter}
            schedule={schedule}
            groups={groups}
            selectedDate={selectedDate}
            onSelectDate={setSelectedDate}
            onToggleTask={handleToggleTask}
            onEditTask={(t) => setViewing({ task: t })}
            onEditSchedule={(s) => setViewing({ schedule: s })}
            onAddToDate={(iso) => {
              setEditingTask(null);
              setEditingSchedule(null);
              setAddDate(iso);
              setAddOpen(true);
            }}
          />
        </section>

        <section className="col-right">
          <ScheduleCard
            dateIso={selectedDate}
            onChangeDate={setSelectedDate}
            mode={scheduleView}
            onChangeMode={handleChangeScheduleView}
            tasks={tasks}
            schedule={schedule}
            groups={groups}
            plannerSuggestions={plannerSuggestions}
            planning={planning}
            planError={planError}
            onPlanDay={async () => {
              if (!isTauri()) return;
              setPlanning(true);
              setPlanError('');
              try {
                await api.plannerRun(selectedDate);
                await loadAll();
              } catch (e: any) {
                setPlanError(String(e?.message || e));
              } finally {
                setPlanning(false);
              }
            }}
            onAcceptSuggestion={async (id) => {
              await api.suggestionApply(id);
              await loadAll();
            }}
            onDismissSuggestion={async (id) => {
              await api.suggestionDismiss([id]);
              await loadAll();
            }}
            onEditSchedule={(s) => setViewing({ schedule: s })}
            onEditTask={(t) => setViewing({ task: t })}
          />
        </section>
      </main>

      {addOpen && (
        <AddModal
          groups={groups}
          initialDate={addDate}
          editingTask={editingTask}
          editingSchedule={editingSchedule}
          onClose={() => {
            setAddOpen(false);
            setEditingTask(null);
            setEditingSchedule(null);
          }}
          onSaveTask={handleSaveTask}
          onDeleteTask={handleDeleteTask}
          onSaveSchedule={handleSaveSchedule}
          onDeleteSchedule={handleDeleteSchedule}
          onAsk={(message, files) => {
            setAddOpen(false);
            openChat(true, message);
            if (files.length) updateChat(chatIdRef.current, (c) => ({ ...c, pending: [...c.pending, ...files] }));
          }}
          onOpenGroupsSettings={() => {
            setAddOpen(false);
            setSettingsTab('groups');
            setSettingsOpen(true);
          }}
        />
      )}

      {chatOpen && chats.some((c) => c.id === chatId) && (
        <ChatWindow
          key={chatId}
          chats={chats}
          onSelectChat={(id) => {
            setChatQueued(null);
            setChatId(id);
          }}
          onNewChat={() => ensureChat(true)}
          onDeleteChat={(id) => {
            void api.chatDelete(id).catch(() => {});
            delete savedAt.current[id];
            const rest = chatsRef.current.filter((c) => c.id !== id);
            chatsRef.current = rest;
            setChats(rest);
            if (id === chatIdRef.current) {
              if (rest.length > 0) setChatId(rest[0].id);
              else ensureChat(true);
            }
          }}
          session={chats.find((c) => c.id === chatId)!}
          setSession={(update) => updateChat(chatId, update)}
          queued={chatQueued}
          onQueuedTaken={() => setChatQueued(null)}
          onApplied={async () => {
            await loadAll();
            if (isTauri()) setChecks(await api.checksStatus());
          }}
          onClose={() => setChatOpen(false)}
        />
      )}

      {viewing && (
        <ItemDetails
          item={viewing}
          groups={groups}
          onClose={() => setViewing(null)}
          onEdit={() => {
            if ('task' in viewing) {
              setEditingTask(viewing.task);
              setEditingSchedule(null);
            } else {
              setEditingSchedule(viewing.schedule);
              setEditingTask(null);
            }
            setViewing(null);
            setAddOpen(true);
          }}
          onAsk={() => {
            const it = 'task' in viewing ? viewing.task : viewing.schedule;
            const when = 'task' in viewing ? viewing.task.dueDate : viewing.schedule.date;
            setViewing(null);
            openChat(
              true,
              `What is "${it.title}"${when ? ` on ${when}` : ''} (id ${it.id})? Look it up if you need to, explain briefly, and propose adding a short explanation to its notes.`,
            );
          }}
        />
      )}

      {settingsOpen && (
        <SettingsModal
          initialTab={settingsTab}
          theme={theme}
          onChangeTheme={handleChangeTheme}
          scheduleView={scheduleView}
          onChangeScheduleView={handleChangeScheduleView}
          groups={groups}
          schedule={schedule}
          checks={checks}
          onRefreshData={loadAll}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </div>
  );
}

