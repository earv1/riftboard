// Dedicated Decisions & Open Questions view (?decisions=1 or ?decisions=<dc_id>):
// backed by first-class `decisions/<dc_id>/` artifacts, completely separate from ticket columns.
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import {
  absoluteTime,
  answerDecision,
  cleanOptionLabel,
  createDecision,
  historyNow,
  isoFromFileStamp,
  relativeTime,
  type Card,
  type Decision,
  type DecisionKind,
  type DecisionOption,
  type DecisionStatus,
} from "./api.ts";
import { Markdown, type CardLinks } from "./markdown/index.tsx";

type KindFilter = "all" | DecisionKind;

export function DecisionsPage(props: {
  project: string;
  decisions: () => Decision[];
  loaded: () => boolean;
  cards: () => Card[];
  readOnly: () => boolean;
  withActivity: () => boolean;
  author: () => string;
  focusedId: () => string | null;
  links?: CardLinks;
  onBack: () => void;
  onChanged: () => void;
  onOpenCard: (id: string) => void;
  cardHref: (id: string) => string;
}) {
  const [statusFilter, setStatusFilter] = createSignal<DecisionStatus>("open");
  const [kindFilter, setKindFilter] = createSignal<KindFilter>("all");
  const [busyId, setBusyId] = createSignal<string | null>(null);
  const [drafts, setDrafts] = createSignal<Record<string, string>>({});
  const [notice, setNotice] = createSignal<string>("");
  const [error, setError] = createSignal<string>("");

  // Creation form state
  const [showNew, setShowNew] = createSignal(false);
  const [newKind, setNewKind] = createSignal<DecisionKind>("decision");
  const [newTitle, setNewTitle] = createSignal("");
  const [newMessage, setNewMessage] = createSignal("");
  const [newOptions, setNewOptions] = createSignal<string[]>(["", ""]);
  const [newRecommended, setNewRecommended] = createSignal<number | null>(1);
  const [newTicket, setNewTicket] = createSignal("");
  const [creating, setCreating] = createSignal(false);

  const cardsById = createMemo(() => {
    const map = new Map<string, Card>();
    for (const c of props.cards()) map.set(c.id, c);
    return map;
  });

  // When jumping to a specific decision id, ensure its status/kind tab is visible and scroll to it once.
  let lastFocusedId: string | null = null;
  createEffect(() => {
    const fid = props.focusedId();
    if (!fid) {
      lastFocusedId = null;
      return;
    }
    if (fid === lastFocusedId) return;
    const match = props.decisions().find((d) => d.meta.id === fid);
    if (!match) return;
    lastFocusedId = fid;
    setStatusFilter(match.status);
    setKindFilter((kf) => (kf !== "all" && kf !== match.meta.kind ? "all" : kf));
    requestAnimationFrame(() => {
      const el = document.querySelector(`[data-decision-id="${fid}"]`);
      if (el instanceof HTMLElement) el.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
  });

  const openCount = createMemo(() => props.decisions().filter((d) => d.status === "open").length);
  const answeredCount = createMemo(() => props.decisions().filter((d) => d.status === "answered").length);

  const statusScoped = createMemo(() => props.decisions().filter((d) => d.status === statusFilter()));
  const decisionsKindCount = createMemo(() => statusScoped().filter((d) => d.meta.kind === "decision").length);
  const questionsKindCount = createMemo(() => statusScoped().filter((d) => d.meta.kind === "question").length);

  const shown = createMemo(() => {
    const kf = kindFilter();
    const list = statusScoped().filter((d) => kf === "all" || d.meta.kind === kf);
    // Answered newest-updated first; open oldest-created first (FIFO queue).
    if (statusFilter() === "answered") {
      return [...list].sort((a, b) => (a.meta.updated_at < b.meta.updated_at ? 1 : a.meta.updated_at > b.meta.updated_at ? -1 : 0));
    }
    return list;
  });

  const draftOf = (id: string) => drafts()[id] ?? "";
  const setDraft = (id: string, val: string) => setDrafts((prev) => ({ ...prev, [id]: val }));

  const submitOption = async (d: Decision, opt: DecisionOption) => {
    if (props.readOnly() || busyId() !== null) return;
    setBusyId(d.meta.id);
    setError("");
    setNotice("");
    try {
      const note = draftOf(d.meta.id).trim() || undefined;
      const res = await answerDecision(props.project, d.meta.id, {
        author: props.author(),
        option: opt.number,
        text: note,
      });
      setDraft(d.meta.id, "");
      const ret = res.returnedTo && d.meta.ticket ? ` · returned ${d.meta.ticket} to ${res.returnedTo}` : "";
      setNotice(`Answered “${d.meta.title}”${ret}`);
      props.onChanged();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  };

  const submitText = async (e: Event, d: Decision) => {
    e.preventDefault();
    const text = draftOf(d.meta.id).trim();
    if (!text || props.readOnly() || busyId() !== null) return;
    setBusyId(d.meta.id);
    setError("");
    setNotice("");
    try {
      const res = await answerDecision(props.project, d.meta.id, {
        author: props.author(),
        text,
      });
      setDraft(d.meta.id, "");
      const ret = res.returnedTo && d.meta.ticket ? ` · returned ${d.meta.ticket} to ${res.returnedTo}` : "";
      setNotice(`Answered “${d.meta.title}”${ret}`);
      props.onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyId(null);
    }
  };

  const resetNewForm = () => {
    setNewKind("decision");
    setNewTitle("");
    setNewMessage("");
    setNewOptions(["", ""]);
    setNewRecommended(1);
    setNewTicket("");
  };

  const submitNew = async (e: Event) => {
    e.preventDefault();
    if (props.readOnly() || creating()) return;
    const title = newTitle().trim();
    if (!title) return;
    setCreating(true);
    setError("");
    setNotice("");
    try {
      const rawOpts = newOptions();
      const nonEmpty: string[] = [];
      let recIdx: number | undefined;
      for (let i = 0; i < rawOpts.length; i++) {
        const trimmed = rawOpts[i].trim();
        if (!trimmed) continue;
        nonEmpty.push(trimmed);
        if (newRecommended() === i + 1) recIdx = nonEmpty.length;
      }
      const res = await createDecision(props.project, {
        title,
        kind: newKind(),
        message: newMessage(),
        options: nonEmpty,
        recommended: recIdx,
        author: props.author(),
        ticket: newTicket() || undefined,
      });
      resetNewForm();
      setShowNew(false);
      setStatusFilter("open");
      setKindFilter("all");
      const moved = res.movedTicket && res.decision.meta.ticket && res.needsDecisionColumn
        ? ` · moved ${res.decision.meta.ticket} to ${res.needsDecisionColumn}`
        : "";
      setNotice(`Created ${res.decision.meta.kind} “${res.decision.meta.title}”${moved}`);
      props.onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setCreating(false);
    }
  };

  const updateOption = (idx: number, val: string) => {
    setNewOptions((prev) => prev.map((o, i) => (i === idx ? val : o)));
  };

  const removeOption = (idx: number) => {
    setNewOptions((prev) => prev.filter((_, i) => i !== idx));
    setNewRecommended((rec) => {
      if (rec === null) return null;
      if (rec === idx + 1) return null;
      return rec > idx + 1 ? rec - 1 : rec;
    });
  };

  const addOption = () => {
    setNewOptions((prev) => [...prev, ""]);
  };

  return (
    <section
      classList={{ "decisions-page": true, "with-activity": props.withActivity() }}
      aria-label="Decisions and open questions"
    >
      <header class="decisions-head">
        <div class="decisions-head-left">
          <button type="button" class="decisions-back" onClick={() => props.onBack()}>← Board</button>
          <h2 class="decisions-heading">
            Decisions &amp; Open Questions
            <span class="decisions-count">({openCount()} open)</span>
          </h2>
        </div>
        <Show when={!props.readOnly()}>
          <button
            type="button"
            class="decisions-new-btn"
            aria-expanded={showNew()}
            onClick={() => setShowNew((v) => !v)}
          >
            {showNew() ? "Close form" : "+ New decision"}
          </button>
        </Show>
      </header>

      <Show when={notice()}>
        <div class="decisions-notice" role="status">
          <span>{notice()}</span>
          <button type="button" class="decisions-notice-dismiss" aria-label="Dismiss" onClick={() => setNotice("")}>×</button>
        </div>
      </Show>
      <Show when={error()}>
        <div class="decisions-error" role="alert">{error()}</div>
      </Show>

      <Show when={showNew() && !props.readOnly()}>
        <form class="decision-create-form" onSubmit={(e) => void submitNew(e)}>
          <div class="decision-create-row">
            <label class="decision-field">
              <span>Kind</span>
              <select
                class="decision-kind-select"
                value={newKind()}
                onChange={(e) => {
                  const k = e.currentTarget.value as DecisionKind;
                  setNewKind(k);
                  if (k === "question" && newOptions().every((o) => !o.trim())) {
                    setNewOptions([]);
                    setNewRecommended(null);
                  } else if (k === "decision" && newOptions().length === 0) {
                    setNewOptions(["", ""]);
                    setNewRecommended(1);
                  }
                }}
              >
                <option value="decision">Decision</option>
                <option value="question">Question</option>
              </select>
            </label>
            <label class="decision-field decision-field-grow">
              <span>Title</span>
              <input
                class="decision-title-input"
                type="text"
                required
                placeholder={newKind() === "question" ? "What needs clarification?" : "What decision needs to be made?"}
                value={newTitle()}
                onInput={(e) => setNewTitle(e.currentTarget.value)}
              />
            </label>
          </div>

          <label class="decision-field">
            <span>Context &amp; details (Markdown)</span>
            <textarea
              class="decision-body-input"
              rows={3}
              placeholder="Explain the tradeoffs, constraints, or question…"
              value={newMessage()}
              onInput={(e) => setNewMessage(e.currentTarget.value)}
            />
          </label>

          <div class="decision-options-editor">
            <div class="decision-options-editor-head">
              <span>Options (optional for questions)</span>
              <button type="button" class="decision-add-option-btn" onClick={addOption}>+ Add option</button>
            </div>
            <For each={newOptions()}>
              {(opt, idx) => (
                <div class="decision-option-row">
                  <span class="decision-option-row-num">{idx() + 1}.</span>
                  <input
                    class="decision-option-input"
                    type="text"
                    placeholder={`Option ${idx() + 1}`}
                    value={opt}
                    onInput={(e) => updateOption(idx(), e.currentTarget.value)}
                  />
                  <label class="decision-rec-toggle" title="Mark as recommended option">
                    <input
                      type="radio"
                      name="new-decision-rec"
                      checked={newRecommended() === idx() + 1}
                      onChange={() => setNewRecommended(idx() + 1)}
                    />
                    <span>Recommended</span>
                  </label>
                  <button
                    type="button"
                    class="decision-remove-option-btn"
                    aria-label={`Remove option ${idx() + 1}`}
                    onClick={() => removeOption(idx())}
                  >
                    ×
                  </button>
                </div>
              )}
            </For>
          </div>

          <label class="decision-field">
            <span>Linked ticket (optional)</span>
            <select
              class="decision-ticket-select"
              value={newTicket()}
              onChange={(e) => setNewTicket(e.currentTarget.value)}
            >
              <option value="">None (standalone)</option>
              <For each={props.cards()}>
                {(c) => (
                  <option value={c.id}>
                    {c.id} — {c.title} ({c.column})
                  </option>
                )}
              </For>
            </select>
            <Show when={newTicket()}>
              <span class="decision-field-hint">
                Linking a ticket moves it to “Needs Decision” and returns it automatically once all its decisions are answered.
              </span>
            </Show>
          </label>

          <div class="decision-create-actions">
            <button type="submit" class="decision-create-submit" disabled={creating() || !newTitle().trim()}>
              {creating() ? "Creating…" : newKind() === "question" ? "Create question" : "Create decision"}
            </button>
            <button
              type="button"
              class="decision-create-cancel"
              onClick={() => { resetNewForm(); setShowNew(false); }}
            >
              Cancel
            </button>
          </div>
        </form>
      </Show>

      <div class="decisions-filters" role="toolbar" aria-label="Filter decisions">
        <div class="decisions-filter-group" role="tablist" aria-label="Status">
          <button
            type="button"
            role="tab"
            classList={{ "decisions-tab": true, active: statusFilter() === "open" }}
            aria-selected={statusFilter() === "open"}
            data-filter-status="open"
            onClick={() => setStatusFilter("open")}
          >
            Open <span class="decisions-tab-count">{openCount()}</span>
          </button>
          <button
            type="button"
            role="tab"
            classList={{ "decisions-tab": true, active: statusFilter() === "answered" }}
            aria-selected={statusFilter() === "answered"}
            data-filter-status="answered"
            onClick={() => setStatusFilter("answered")}
          >
            Answered <span class="decisions-tab-count">{answeredCount()}</span>
          </button>
        </div>
        <div class="decisions-filter-group" role="tablist" aria-label="Kind">
          <button
            type="button"
            role="tab"
            classList={{ "decisions-tab": true, active: kindFilter() === "all" }}
            aria-selected={kindFilter() === "all"}
            data-filter-kind="all"
            onClick={() => setKindFilter("all")}
          >
            All <span class="decisions-tab-count">{statusScoped().length}</span>
          </button>
          <button
            type="button"
            role="tab"
            classList={{ "decisions-tab": true, active: kindFilter() === "decision" }}
            aria-selected={kindFilter() === "decision"}
            data-filter-kind="decision"
            onClick={() => setKindFilter("decision")}
          >
            Decisions <span class="decisions-tab-count">{decisionsKindCount()}</span>
          </button>
          <button
            type="button"
            role="tab"
            classList={{ "decisions-tab": true, active: kindFilter() === "question" }}
            aria-selected={kindFilter() === "question"}
            data-filter-kind="question"
            onClick={() => setKindFilter("question")}
          >
            Questions <span class="decisions-tab-count">{questionsKindCount()}</span>
          </button>
        </div>
      </div>

      <Show when={props.loaded()} fallback={<p class="decisions-loading">loading…</p>}>
        <Show
          when={shown().length > 0}
          fallback={
            <p class="decisions-empty">
              {statusFilter() === "open"
                ? kindFilter() === "all"
                  ? "No open decisions or questions."
                  : `No open ${kindFilter()}s.`
                : kindFilter() === "all"
                ? "No answered decisions or questions yet."
                : `No answered ${kindFilter()}s yet.`}
            </p>
          }
        >
          <div class="decisions-list">
            <For each={shown()}>
              {(d) => {
                const linkedCard = () => (d.meta.ticket ? cardsById().get(d.meta.ticket) : undefined);
                return (
                  <article
                    classList={{
                      "decision-card": true,
                      open: d.status === "open",
                      answered: d.status === "answered",
                      focused: props.focusedId() === d.meta.id,
                    }}
                    data-decision-id={d.meta.id}
                    data-decision-kind={d.meta.kind}
                    data-decision-status={d.status}
                  >
                    <header class="decision-card-head">
                      <div class="decision-card-badges">
                        <span classList={{ "decision-kind-badge": true, [d.meta.kind]: true }}>
                          {d.meta.kind === "question" ? "Question" : "Decision"}
                        </span>
                        <span classList={{ "decision-status-badge": true, [d.status]: true }}>
                          {d.status === "open" ? "Open" : "Answered"}
                        </span>
                        <code class="decision-id">{d.meta.id}</code>
                      </div>
                      <span class="decision-meta-who" title={absoluteTime(d.meta.created_at)}>
                        by {d.meta.author} · {relativeTime(d.meta.created_at, historyNow())}
                      </span>
                    </header>

                    <h3 class="decision-title">{d.meta.title}</h3>

                    <Show when={d.meta.ticket}>
                      {(ticketId) => (
                        <div class="decision-ticket-row">
                          <a
                            class="decision-ticket-chip"
                            href={props.cardHref(ticketId())}
                            onClick={(e) => {
                              e.preventDefault();
                              props.onOpenCard(ticketId());
                            }}
                          >
                            <code class="decision-ticket-id">{ticketId()}</code>
                            <Show when={linkedCard()}>
                              {(card) => <span class="decision-ticket-title">{card().title}</span>}
                            </Show>
                          </a>
                          <Show when={d.meta.return_column}>
                            {(retCol) => (
                              <span class="decision-return-hint">
                                {d.status === "open" ? `returns to ${retCol()}` : `returned to ${retCol()}`}
                              </span>
                            )}
                          </Show>
                        </div>
                      )}
                    </Show>

                    <Show when={d.message}>
                      <div class="decision-message">
                        <Markdown text={d.message} project={props.project} cardId={d.meta.ticket ?? ""} links={props.links} />
                      </div>
                    </Show>

                    <Show when={d.options.length > 0}>
                      <div class="decision-options" role="group" aria-label="Decision options">
                        <For each={d.options}>
                          {(opt) => (
                            <button
                              type="button"
                              classList={{ "decision-option": true, recommended: opt.recommended }}
                              data-option-number={opt.number}
                              disabled={props.readOnly() || busyId() === d.meta.id}
                              onClick={() => void submitOption(d, opt)}
                            >
                              <span class="decision-option-num">{opt.number}</span>
                              <span class="decision-option-text">{cleanOptionLabel(opt.text)}</span>
                              <Show when={opt.recommended}>
                                <span class="decision-recommended-badge">Recommended</span>
                              </Show>
                            </button>
                          )}
                        </For>
                      </div>
                    </Show>

                    <Show when={!props.readOnly()}>
                      <form class="decision-answer-form" onSubmit={(e) => void submitText(e, d)}>
                        <textarea
                          class="decision-answer-input"
                          rows={2}
                          placeholder={
                            d.options.length > 0
                              ? "Write a custom answer (or add a note before clicking an option)…"
                              : "Write your answer…"
                          }
                          aria-label={`Answer ${d.meta.title}`}
                          value={draftOf(d.meta.id)}
                          onInput={(e) => setDraft(d.meta.id, e.currentTarget.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                              e.preventDefault();
                              void submitText(e, d);
                            }
                          }}
                        />
                        <button
                          type="submit"
                          class="decision-answer-submit"
                          disabled={busyId() === d.meta.id || !draftOf(d.meta.id).trim()}
                        >
                          {busyId() === d.meta.id ? "Saving…" : "Submit answer"}
                        </button>
                      </form>
                    </Show>

                    <Show when={d.answers.length > 0}>
                      <div class="decision-answers">
                        <h4 class="decision-answers-head">
                          {d.answers.length === 1 ? "Answer" : `Answers (${d.answers.length})`}
                        </h4>
                        <ul class="decision-answers-list">
                          <For each={d.answers}>
                            {(ans) => {
                              const iso = isoFromFileStamp(ans.ts);
                              return (
                                <li class="decision-answer-item">
                                  <div class="decision-answer-meta">
                                    <span class="decision-answer-author">{ans.author}</span>
                                    <span class="decision-answer-time" title={absoluteTime(iso)}>
                                      {relativeTime(iso, historyNow())}
                                    </span>
                                  </div>
                                  <div class="decision-answer-body">
                                    <Markdown text={ans.text} project={props.project} cardId={d.meta.ticket ?? ""} links={props.links} />
                                  </div>
                                </li>
                              );
                            }}
                          </For>
                        </ul>
                      </div>
                    </Show>
                  </article>
                );
              }}
            </For>
          </div>
        </Show>
      </Show>
    </section>
  );
}
