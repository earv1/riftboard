import { createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack, For, Match, Show, Switch } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import {
  cleanLeftovers,
  addCard,
  patchCard,
  editCard,
  flushCapture,
  connectPeer,
  startNewBoard,
  loadSiteConfig,
  hostsOwnBoard,
  transport,
  watch,
  storageSupported,
  auth,
  boardServer,
  findMatchingOverflowRequest,
  formatServerSynced,
  isLocalDevHost,
  loadSavedServerConfig,
  normalizeWakeUrl,
  resolveRemoveAdminToken,
  saveServerConfig,
  serverDisplayHost,
  validateServerForm,
  type ServerStatus,
  meshStatus,
  onMeshStatus,
  meshCaughtUpTopic,
  meshCatchUpHeldTopic,
  onMeshCaughtUp,
  onMeshCatchUpHold,
  historyEvents,
  historyNow,
  startHistory,
  knownTitles,
  lastKnownRow,
  lastChangeByCard,
  staleness,
  absoluteTime,
  relativeTime,
  listQuarantine,
  restoreQuarantine,
  boardId,
  getAllBoards,
  loadBoard,
  patchBoard,
  cardsToReread,
  boardColumnsReady,
  type LoadedBoard,
  type LoadedColumns,
  type ProjectBoard,
  boardName,
  backfillBoardName,
  renameBoard,
  initBoard,
  addColumn,
  renameColumn,
  moveColumn,
  removeColumn,
  setBoards,
  linkTopic,
  ready,
  isEventLogPath,
  parseView,
  viewSearch,
  parseCardParam,
  cardSearch,
  boardInviteLink,
  cardShareLink,
  pastedLinkRoute,
  invites,
  onAuthChange,
  onInviteChange,
  inviteEndedText,
  inviteTimeLeft,
  shareInviteResult,
  shareInviteRevoked,
  shareInviteActivated,
  inviteOpensText,
  inviteMakerText,
  inviteUnansweredText,
  INVITE_UNANSWERED_HINT_MS,
  SHARE_INVITE_HINT,
  type BoardInvite,
  type InviteAskState,
  type InviteRequest,
  type ShareInvite,
  linkFingerprint,
  withoutFingerprint,
  BOARD_FP_PARAM,
  cardKey,
  unionColumns,
  projectHue,
  UNGROOMED,
  allTags,
  assigneeChoices,
  type View,
  type CardRef,
  type ProjectInfo,
  type AccessMode,
  type AuthState,
  type PendingRequest,
  type Member,
  type Card,
  type MeshStatus,
  type Viewer,
  archiveDone,
  isDoneColumn,
  isArchived,
  rowProblemText,
  UNKNOWN_COLUMN,
  listDecisions,
  isDecisionPath,
  openDecisionsByTicket,
  decisionsForTicket,
  parseDecisionsParam,
  decisionsSearch,
  type Decision,
} from "./api.ts";
import { archiveSearch, parseArchiveParam } from "./archive.ts";
import { nextRowMissingDue, rowMissingShown, type RowMissingSince, trackRowMissing } from "./rowGrace.ts";
import { boardFilterStatus, matchesBoardSearch } from "./boardSearch.ts";
import {
  columnFilterLabel,
  filterSearch,
  FILTER_URL_MS,
  isFilterActive,
  matchesTags,
  NO_FILTER,
  parseFilterParams,
  tagChoice,
  type ViewFilter,
  withBoardHidden,
  withColumnHidden,
  withTag,
} from "./viewFilter.ts";
import { isChanged, lastChangeByOthers, loadSeen, markSeen, readSeen, reviewCount, saveSeen, seenKey, tabTitle, type SeenState } from "./seen.ts";
import { authLogSeen, endAuthWait, isAuthWaiting, startAuthWait } from "./authWait.ts";
import { isDoingColumn, lastActivity, notAfter } from "./worker.ts";
import { isPeerNewer, isPeerOlder, startVersionCheck, type ProtocolMismatch } from "./versionCheck.ts";
import {
  findPos,
  isDir,
  isTypingTarget,
  neighbourColumn,
  newCardColumn,
  saveDeviceName,
  savedDeviceName,
  setShowHelp,
  shortcutFor,
  ShortcutsHelp,
  showHelp,
  stepFocus,
  theme,
  setTheme,
  type ShortcutAction,
} from "./settings/index.tsx";
import { ArchivePage } from "./ArchivePage.tsx";
import { DecisionsPage } from "./DecisionsPage.tsx";
import { restoreMessage } from "./quarantine.ts";
import { isCanvasPath } from "./sketch/index.tsx";
import { CardDetail, SubtaskProgressBar } from "./cardDetail/index.tsx";
import { ActivityPanel } from "./history/index.tsx";
import { inviteRequester } from "./invites/index.tsx";
import {
  addEntry,
  AddBoardOverlays,
  addBoardReq,
  boardFingerprint,
  BOARD_LIST_KEY,
  byTopic,
  bySlug,
  cancelAddBoard,
  dismissAddBoard,
  emptyList,
  freeSlug,
  linkedBoard,
  loadList,
  migrateList,
  NewBoardForm,
  OpenBoardLink,
  proposedLabel,
  proposedSlug,
  saveList,
  setAddBoardReq,
  setLast,
  setShowNewBoard,
  showNewBoard,
  slugifyBoardName,
  sortedEntries,
  updateEntry,
  type AddBoardResult,
  type BoardList,
} from "./boardList/index.tsx";
import { secretKV, secretSetPersisted } from "./fs.ts";
import { measured } from "./perfTrace.ts";
import { boardReload } from "./boardReload.ts";
import { cleanBoardName } from "./boardName.ts";
import { parseThemeChoice, THEMES } from "./themes/index.ts";

/** A card, tagged with the board (`project` = its slug) it came from and a cross-board-unique
 *  key. `readonly`: another board's card, read from its local copy (only the live board is
 *  open for changes). */
type ProjCard = Card & { project: string; key: string; readonly: boolean };

/** The ws transport's live board: a signaling room, not on the board list. */
const WS_BOARD = "board";


/** A route: its identity (`boardRouteKey`) and whether it is still being opened. `invite`: an invite fragment
 *  (`inv1.…`) pasted into a paste box, which this route opens without it ever being in the URL. */
type BoardRoute = { key: string; pending: boolean; invite?: string };

/** Route identity ignores view filters but keeps the invite or room and every fingerprint value. */
function boardRouteKey(href: string): string {
  const { origin, pathname, hash, searchParams } = new URL(href);
  const params = ["b", "view", BOARD_FP_PARAM, "card", "archive", "transport", "discovery", "pkarr"];
  return JSON.stringify([origin, pathname, hash, ...params.map((name) => searchParams.getAll(name))]);
}

type BoardLinkNotice =
  | { kind: "missing"; slug: string | null; clash: boolean }
  | { kind: "ambiguous"; candidates: { slug: string; label: string }[] }
  | { kind: "invalid" };

/** The Share dialog's button that copies the board's invite link (the one link that lets another device in). */
const COPY_INVITE_LINK = "Copy invite link";

function boardLinkNoticeText(notice: BoardLinkNotice) {
  if (notice.kind === "invalid") {
    return "This card link has an invalid board fingerprint. Ask the sender for a new card link.";
  }
  if (notice.kind === "ambiguous") {
    return <>This card link is ambiguous: its fingerprint matches {notice.candidates.map((b) => b.label).join(", ")}. Choose the intended board from the board list.</>;
  }
  // A board or card link holds no board secret (tk_91ba9229): only the invite link lets this device in.
  const howToOpen = <> This link only names the board, so it opens only on devices that already have it. Ask the owner for the invite link (Share → <b>{COPY_INVITE_LINK}</b>) and paste it here:</>;
  if (notice.slug === null) return <>You don't have this link's board on this device.{howToOpen}</>;
  const slug = <b class="missing-board-slug">{notice.slug}</b>;
  return notice.clash
    ? <>You don't have this link's board on this device: your board {slug} is a different one.{howToOpen}</>
    : <>You don't have board {slug} on this device.{howToOpen}</>;
}

/** The drag data type of a column's title (column reorder), apart from a card's `text/plain` key. */
const COLUMN_DRAG_TYPE = "application/x-riftboard-column";

/** Close `<details>` menu `menu`, the focus back on its summary. */
function closeMenu(menu: HTMLDetailsElement): void {
  menu.open = false;
  menu.querySelector("summary")?.focus();
}

/** Close the `<details>` menu the clicked element sits in, the focus back on its summary. */
function closeDetails(e: Event): void {
  const menu = (e.currentTarget as HTMLElement | null)?.closest("details");
  if (menu) closeMenu(menu);
}

/** A `<details>` menu's keydown: Esc closes it, the focus back on its summary (and nothing else sees the Esc). */
function menuKeyDown(e: KeyboardEvent & { currentTarget: HTMLDetailsElement }): void {
  if (e.key !== "Escape" || !e.currentTarget.open) return;
  e.preventDefault();
  e.stopPropagation();
  closeMenu(e.currentTarget);
}

/** A `<details>` menu's focusout: the focus went outside it, so it closes (one menu open at a time). Its list
 *  has tabindex -1, so a click inside it keeps the focus inside. */
function menuFocusOut(e: FocusEvent & { currentTarget: HTMLDetailsElement }): void {
  const to = e.relatedTarget;
  if (to instanceof Node && e.currentTarget.contains(to)) return;
  e.currentTarget.open = false;
}

export function App() {
  // The ws transport (native bridge) puts a signaling room in the hash, and every URL the app
  // writes keeps it. In iroh mode a hash is a board link (its secret) on its way out of the
  // address bar: a URL the app writes never copies it.
  const wsMode = transport() === "ws";
  const keptHash = () => (wsMode ? location.hash : "");
  const hasIncomingInvite = () => !wsMode && location.hash !== "";
  // The view filter (`viewFilter.ts`): the search text, wanted and excluded tags, hidden columns and (All view)
  // hidden boards. It lives in the URL next to `b` and `card` (q, tag, notag, hide, hideboard), so a bookmark or
  // a link opens the same view. A change rewrites the current history entry; typing in the search box waits
  // for a pause first.
  const [viewFilter, setViewFilter] = createSignal<ViewFilter>(parseFilterParams(location.search));
  let filterUrlTimer: ReturnType<typeof setTimeout> | undefined;
  const cancelFilterUrl = () => {
    clearTimeout(filterUrlTimer);
    filterUrlTimer = undefined;
  };
  /** Write the filter into the URL now, rewriting the current history entry. */
  const writeFilterUrl = () => {
    cancelFilterUrl();
    if (hasIncomingInvite()) return; // The route will include the filter when it strips the invite.
    const search = filterSearch(location.search, viewFilter());
    if (search !== location.search) history.replaceState(null, "", location.pathname + search + keptHash());
  };
  /** A write still waiting for a pause in typing lands now, before a new history entry copies the URL. */
  const flushFilterUrl = () => {
    if (filterUrlTimer !== undefined) writeFilterUrl();
  };
  /** Show filter `next` and put it in the URL; `typing` (the search box) waits FILTER_URL_MS for a pause. */
  const updateFilter = (next: ViewFilter, typing = false) => {
    setViewFilter(next);
    if (!typing) return writeFilterUrl();
    cancelFilterUrl();
    filterUrlTimer = setTimeout(writeFilterUrl, FILTER_URL_MS);
  };
  /** Show the filter the URL holds (startup, Back/Forward, a switch); a write still waiting is dropped. */
  const filterFromUrl = () => {
    cancelFilterUrl();
    setViewFilter(parseFilterParams(location.search));
  };
  /** The board search's text (`matchesBoardSearch`). */
  const boardQuery = () => viewFilter().query;
  const [board, setBoard] = createStore<{
    title: string;
    columns: string[];
    colsOf: Record<string, string[]>;
    /** Each shown board's GitHub repo (board.md's `repo:`), or null. */
    repoOf: Record<string, string | null>;
    cards: ProjCard[];
    leftovers: { project: string; id: string }[];
    archived: number;
    liveColumns: LoadedColumns | null;
    loaded: boolean;
  }>({ title: "", columns: [], colsOf: {}, repoOf: {}, cards: [], leftovers: [], archived: 0, liveColumns: null, loaded: false });

  const [open, setOpen] = createSignal<CardRef | null>(null);
  /** `open()`, changing only when another card (or none) is open: the key of the card view. */
  const openCard = createMemo(() => open(), null, {
    equals: (a, b) => a === b || (a !== null && b !== null && a.project === b.project && a.id === b.id),
  });
  // The URL's `card`, waiting for the live board to list it (on a fresh tab its cards sync in
  // after the connect). Any card opened or closed, or a board switch, drops the wait.
  let pendingCard: { card: CardRef; route: BoardRoute } | null = null;
  /** Show card `c` (null: close the drawer) and name it in the URL's `card` param: opening one is
   *  a new history entry (Back closes it); switching cards, closing, or `replace` rewrite the
   *  current entry. */
  const showCard = (c: CardRef | null, replace = false) => {
    const push = c !== null && open() === null && !replace;
    if (!push && hasIncomingInvite()) return;
    flushFilterUrl();
    pendingCard = null;
    setOpen(c);
    const search = filterSearch(cardSearch(location.search, c), viewFilter());
    if (search === location.search) return;
    const url = location.pathname + search + keptHash();
    if (push) history.pushState(null, "", url);
    else history.replaceState(null, "", url);
  };
  // The archive page (`archive=1` in the URL): replaces the columns of the board view.
  const [archiveOpen, setArchiveOpen] = createSignal(parseArchiveParam(location.search));
  // The decisions page (`decisions=1` or `decisions=<dc_id>` in the URL): replaces the columns of the board view.
  const [decisionsRoute, setDecisionsRoute] = createSignal(parseDecisionsParam(location.search));
  const decisionsOpen = () => decisionsRoute().open;
  const decisionsFocusId = () => decisionsRoute().id;
  const [decisions, setDecisions] = createSignal<Decision[]>([]);
  const [decisionsLoaded, setDecisionsLoaded] = createSignal(false);
  let decisionsSeq = 0;
  const refreshDecisions = async (slug = liveBoard()?.slug ?? null) => {
    const n = ++decisionsSeq;
    if (!slug) {
      setDecisions([]);
      setDecisionsLoaded(true);
      return;
    }
    try {
      const list = await listDecisions(slug);
      if (n !== decisionsSeq) return;
      setDecisions(list);
      setDecisionsLoaded(true);
    } catch {
      if (n !== decisionsSeq) return;
      setDecisionsLoaded(true);
    }
  };
  const openDecisionsCount = createMemo(() => decisions().filter((d) => d.status === "open").length);
  const openByTicket = createMemo(() => openDecisionsByTicket(decisions()));
  const archiveUrl = (open: boolean) => {
    const search = filterSearch(decisionsSearch(archiveSearch(cardSearch(location.search, null), open), false), viewFilter());
    return location.pathname + search + keptHash();
  };
  /** Open (a new history entry) or close (rewrites the entry) the archive page; closes the drawer. */
  const showArchive = (open: boolean) => {
    if (open === archiveOpen() || (!open && hasIncomingInvite())) return;
    flushFilterUrl();
    setOpen(null);
    pendingCard = null;
    setDecisionsRoute({ open: false, id: null });
    setArchiveOpen(open);
    const url = archiveUrl(open);
    if (open) history.pushState(null, "", url);
    else history.replaceState(null, "", url);
  };
  const decisionsUrl = (state: boolean | string) => {
    const search = filterSearch(decisionsSearch(archiveSearch(cardSearch(location.search, null), false), state), viewFilter());
    return location.pathname + search + keptHash();
  };
  /** Open (a new history entry) or close (rewrites the entry) the decisions page; closes the drawer and archive. */
  const showDecisions = (state: boolean | string) => {
    const nextOpen = state !== false;
    const nextId = typeof state === "string" && state.trim() !== "" ? state.trim() : null;
    if (!nextOpen && hasIncomingInvite()) return;
    if (nextOpen === decisionsOpen() && nextId === decisionsFocusId()) return;
    flushFilterUrl();
    setOpen(null);
    pendingCard = null;
    setArchiveOpen(false);
    setDecisionsRoute({ open: nextOpen, id: nextId });
    const url = decisionsUrl(state);
    if (nextOpen) history.pushState(null, "", url);
    else history.replaceState(null, "", url);
  };
  const [detailTick, setDetailTick] = createSignal(0);
  // OPFS failed at runtime (e.g. WebKit without working storage) — the board
  // is view-only and nothing persists; say so instead of spinning forever.
  const [storageBroken, setStorageBroken] = createSignal(false);
  // Auth/login state (from the lib): whether the board is locked (has an
  // author), and whether this device is the author / authorized to write.
  const [authState, setAuthState] = createSignal<AuthState>(
    {
      locked: false, device: "", authorized: false, isAuthor: false, author: "", requested: false, myRequest: null, canRead: true,
      access: "editor", canWrite: true, epoch: 0, isAdmin: false, passkeys: 0, passkeyHere: false,
      canClaim: false, creator: "", delegated: false, inboxOverflow: false, server: null, lastServerSyncMs: null,
    },
  );
  // The author's inbox: who has asked to edit (device id + safety code), one entry per device.
  const [pending, setPending] = createSignal<PendingRequest[]>([]);
  // Every authorized device (restricted boards): lets the owner remove one.
  const [members, setMembers] = createSignal<Member[]>([]);
  // Whether this page can use passkey device-linking (secure domain origin;
  // wasm is only initialized by the time refreshAuth first runs).
  const [canPasskey, setCanPasskey] = createSignal(false);
  const [passkeyMsg, setPasskeyMsg] = createSignal("");
  // Live peer-to-peer connection status (waiting/connected/reconnecting/offline),
  // from the lib: a status pill in the header.
  const [mesh, setMesh] = createSignal<MeshStatus>({ state: "idle", peers: 0 });
  const meshLabel = (s: MeshStatus) =>
    ({
      waiting: "waiting for peers…",
      connected: `● connected · ${s.peers}`,
      reconnecting: "reconnecting…",
      offline: "offline — edits are saved and sync when you're back",
      idle: "",
    })[s.state];
  const refreshAuth = () => {
    const s = auth.state();
    setAuthState(s);
    setPending(auth.pending());
    setMembers(auth.members());
    setCanPasskey(auth.passkeySupported());
    refreshInvites();
    checkAuthWait(s.locked);
  };
  const [authError, setAuthError] = createSignal("");
  const [removing, setRemoving] = createSignal<ReadonlySet<string>>(new Set());
  const authAction = async (change: () => Promise<boolean>) => {
    setAuthError("");
    try {
      const ok = await change();
      refreshAuth();
      return ok;
    } catch (error) {
      setAuthError(error instanceof Error ? error.message : String(error));
      return false;
    }
  };
  const lock = () => authAction(auth.lockBoard);
  // The display name our access request is signed with (shown to the owner, like the CLI's --name).
  const [requestName, setRequestName] = createSignal(savedDeviceName());
  const askForAccess = () => { saveDeviceName(requestName().trim()); auth.requestAccess(requestName()); refreshAuth(); };
  // One request on every board type: "Ask to edit". Approving it makes this device a member, which
  // reads and edits (a Restricted board wraps it into the read key too). Before asking: the name field
  // and the button. After: waiting, with the safety code to compare with the one the owner sees
  // (`riftpipe requests`, or the owner's inbox).
  const AskOrWaiting = () => (
    <Show
      when={!authState().requested}
      fallback={
        <span class="auth-hint request-waiting">
          ✓ asked to edit — waiting for the owner to approve · safety code{" "}
          <b class="my-safety">{authState().myRequest?.safety}</b>
          <Show when={authState().myRequest?.name}>{(n) => <> as “<span class="my-request-name">{n()}</span>”</>}</Show>
          {" "}— the owner should see the same code
        </span>
      }
    >
      <input
        class="ask-name"
        type="text"
        maxlength="64"
        placeholder="your name or device"
        aria-label="Name shown to the board owner"
        value={requestName()}
        onInput={(e) => setRequestName(e.currentTarget.value)}
      />
      <button class="ask-btn" onClick={askForAccess}>Ask to edit</button>
    </Show>
  );
  const ClaimDelegationControls = (props: { device: string; onAccepted: () => void }) => {
    const [token, setToken] = createSignal("");
    const [tokenError, setTokenError] = createSignal("");
    const [copiedWhich, setCopiedWhich] = createSignal<"" | "id" | "cmd">("");
    const [copyError, setCopyError] = createSignal("");
    let copyTimer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(copyTimer));
    const copyText = async (text: string, which: "id" | "cmd", fallbackMsg: string) => {
      setCopyError("");
      try {
        if (!navigator.clipboard?.writeText) throw new Error("no Clipboard API");
        await navigator.clipboard.writeText(text);
        setCopiedWhich(which);
        clearTimeout(copyTimer);
        copyTimer = setTimeout(() => setCopiedWhich(""), 2000);
      } catch {
        setCopyError(fallbackMsg);
      }
    };
    const delegateCmd = () => `riftpipe delegate-claim <board> ${props.device}`;
    const applyToken = async (e: Event) => {
      e.preventDefault();
      const raw = token().trim();
      if (!raw) return;
      setTokenError("");
      try {
        if (await auth.acceptClaimDelegation(raw)) {
          setToken("");
          props.onAccepted();
        } else {
          setTokenError("Invalid delegation token for this board and device");
        }
      } catch {
        setTokenError("Invalid delegation token for this board and device");
      }
    };
    return (
      <details class="claim-delegation">
        <summary class="claim-delegation-toggle">Claim from creator…</summary>
        <div class="claim-delegation-panel">
          <div class="claim-delegation-row">
            <span class="claim-delegation-label">This device:</span>
            <code class="claim-delegation-device">{props.device}</code>
            <button
              type="button"
              class="copy-device-id-btn"
              onClick={() => void copyText(props.device, "id", "Copy the device ID above: the clipboard isn't available here.")}
            >
              {copiedWhich() === "id" ? "Copied ✓" : "Copy device ID"}
            </button>
          </div>
          <div class="claim-delegation-row claim-delegation-cmd-row">
            <span class="claim-delegation-label">Run on creator:</span>
            <code class="claim-delegation-cmd">{delegateCmd()}</code>
            <button
              type="button"
              class="copy-delegate-cmd-btn"
              onClick={() => void copyText(delegateCmd(), "cmd", "Copy the CLI command above: the clipboard isn't available here.")}
            >
              {copiedWhich() === "cmd" ? "Copied ✓" : "Copy command"}
            </button>
          </div>
          <form class="claim-delegation-form" onSubmit={(e) => void applyToken(e)}>
            <input
              type="text"
              class="delegation-token-input"
              placeholder="Paste delegation token (d1.…)"
              aria-label="Delegation token"
              value={token()}
              onInput={(e) => { setToken(e.currentTarget.value); setTokenError(""); }}
            />
            <button type="submit" class="delegation-apply-btn" disabled={!token().trim()}>Apply</button>
          </form>
          <Show when={copyError()}><p class="auth-hint delegation-error" role="alert">{copyError()}</p></Show>
          <Show when={tokenError()}><p class="auth-hint delegation-error" role="alert">{tokenError()}</p></Show>
        </div>
      </details>
    );
  };
  const approve = (device: string) => authAction(() => auth.grantDevice(device));
  const revoke = async (device: string) => {
    if (removing().has(device)) return;
    setRemoving((current) => new Set([...current, device]));
    try {
      await authAction(() => auth.revokeDevice(device));
    } finally {
      setRemoving((current) => new Set([...current].filter((id) => id !== device)));
    }
  };
  // A non-member of a claimed board (a Viewer-board link-holder, or no access at all on a
  // Restricted one): the board and the card drawer are read-only (the lib wouldn't send
  // its edits anyway).
  const readOnly = () => authState().locked && !authState().canWrite;
  // A non-member of a Restricted board sees no content at all — not even cards it read
  // while the board was open (or before it was removed).
  const noAccess = () => authState().locked && !authState().authorized && authState().access === "restricted";
  // The Share dialog: the invite link, the live invites, and (Admins) the general-access dial.
  const [showShare, setShowShare] = createSignal(false);

  // ── On-demand board server (Share dialog) & inbox overflow approval ──
  const [serverStatus, setServerStatus] = createSignal<ServerStatus | null>(null);
  const [serverBusy, setServerBusy] = createSignal(false);
  const [serverError, setServerError] = createSignal("");
  const [showServerForm, setShowServerForm] = createSignal(false);
  const [serverUrlInput, setServerUrlInput] = createSignal("");
  const [serverTokenInput, setServerTokenInput] = createSignal("");
  const [serverClock, setServerClock] = createSignal(Date.now());
  const [overflowApproveId, setOverflowApproveId] = createSignal("");
  const canManageServer = () => !wsMode && liveBoard() !== null && (!authState().locked || authState().isAdmin);
  const activeServerSummary = () => authState().server;
  let serverStatusSeq = 0;
  const refreshServerStatus = async () => {
    if (wsMode || liveBoard() === null) return;
    const seq = ++serverStatusSeq;
    try {
      const st = await boardServer.status();
      if (seq !== serverStatusSeq) return;
      setServerStatus(st);
      setServerClock(Date.now());
    } catch {
      // Head check is best-effort and never wakes the server.
    }
  };
  const openServerForm = () => {
    const saved = loadSavedServerConfig(typeof localStorage === "undefined" ? null : localStorage);
    if (!serverUrlInput() && saved.wakeUrl) setServerUrlInput(saved.wakeUrl);
    if (!serverTokenInput() && saved.adminToken) setServerTokenInput(saved.adminToken);
    setServerError("");
    setShowServerForm(true);
  };
  const submitAddServer = async (e: SubmitEvent) => {
    e.preventDefault();
    if (serverBusy()) return;
    const allowDev = isLocalDevHost(location.hostname);
    const err = validateServerForm(serverUrlInput(), serverTokenInput(), allowDev);
    if (err) {
      setServerError(err);
      return;
    }
    const startTopic = liveBoard()?.topic ?? "";
    const wakeUrl = normalizeWakeUrl(serverUrlInput());
    const adminToken = serverTokenInput().trim();
    setServerBusy(true);
    setServerError("");
    try {
      await boardServer.add(wakeUrl, adminToken);
      saveServerConfig(typeof localStorage === "undefined" ? null : localStorage, { wakeUrl, adminToken });
      refreshAuth();
      if ((liveBoard()?.topic ?? "") === startTopic) {
        setShowServerForm(false);
        void refreshServerStatus();
      }
    } catch (error) {
      refreshAuth();
      if ((liveBoard()?.topic ?? "") === startTopic) {
        setServerError(error instanceof Error ? error.message : String(error));
      }
    } finally {
      setServerBusy(false);
    }
  };
  const handleRemoveServer = async () => {
    if (serverBusy()) return;
    const startTopic = liveBoard()?.topic ?? "";
    const saved = loadSavedServerConfig(typeof localStorage === "undefined" ? null : localStorage);
    const token = resolveRemoveAdminToken(
      activeServerSummary()?.wakeUrl,
      serverUrlInput(),
      serverTokenInput(),
      saved,
    );
    setServerBusy(true);
    setServerError("");
    try {
      const ok = await boardServer.remove(token);
      refreshAuth();
      if ((liveBoard()?.topic ?? "") === startTopic) {
        if (ok) {
          setServerStatus(null);
        } else {
          setServerError("Could not remove the board server.");
        }
      }
    } catch (error) {
      refreshAuth();
      if ((liveBoard()?.topic ?? "") === startTopic) {
        setServerError(error instanceof Error ? error.message : String(error));
      }
    } finally {
      setServerBusy(false);
    }
  };
  const approveOverflow = async (e: SubmitEvent) => {
    e.preventDefault();
    const match = findMatchingOverflowRequest(pending(), overflowApproveId());
    if (!match) return;
    if (await approve(match.device)) setOverflowApproveId("");
  };
  createEffect(() => {
    if (!showShare() || wsMode || !activeServerSummary()) return;
    setServerClock(Date.now());
    const timer = setInterval(() => setServerClock(Date.now()), 30_000);
    onCleanup(() => clearInterval(timer));
  });
  createEffect(
    on(
      () => liveBoard()?.topic ?? "",
      () => {
        serverStatusSeq++;
        setServerStatus(null);
        setShowServerForm(false);
        setServerError("");
        setServerUrlInput("");
        setServerTokenInput("");
        setOverflowApproveId("");
      },
    ),
  );
  createEffect(
    on(
      () => [showShare(), authState().server?.wakeUrl ?? ""] as const,
      ([open, wakeUrl]) => {
        if (!wakeUrl) {
          setServerStatus(null);
          return;
        }
        if (open && !wsMode) void refreshServerStatus();
      },
    ),
  );

  // ── Expiring invite links (riftpipe `invite.rs`; `invite.ts`) ──
  // Owner side: the open board's live invites, and the requests on them this device may answer.
  const [inviteRequests, setInviteRequests] = createSignal<InviteRequest[]>([]);
  const [liveInvites, setLiveInvites] = createSignal<BoardInvite[]>([]);
  /** Now, for the invites' time left and the unanswered-link hint. */
  const [inviteClock, setInviteClock] = createSignal(Date.now());
  /** Requester side: this page's request through an invite link (`inviteState()`). */
  const [askState, setAskState] = createSignal<InviteAskState>({ state: "idle" });
  /** When this page's current invite request started waiting (`inviteUnansweredText`). */
  const [askSince, setAskSince] = createSignal(0);
  createEffect(() => {
    if (!showShare() || liveInvites().length === 0) return;
    setInviteClock(Date.now());
    const timer = setInterval(() => setInviteClock(Date.now()), 30_000);
    onCleanup(() => clearInterval(timer));
  });
  createEffect(() => {
    const since = askSince();
    if (askState().state !== "waiting" || since <= 0) return;
    const left = since + INVITE_UNANSWERED_HINT_MS - Date.now();
    if (left <= 0) {
      setInviteClock(Date.now());
      return;
    }
    const timer = setTimeout(() => setInviteClock(Date.now()), left);
    onCleanup(() => clearTimeout(timer));
  });
  /** The request this page made from route `route` (its address bar, invite fragment stripped, is `?b=<slug>`
   *  and maybe `card=`); `adopting` once its approval is being opened. Null when this page isn't asking. */
  const [inviteAsk, setInviteAsk] = createSignal<{ route: BoardRoute; slug: string | null; adopting: boolean } | null>(null);
  /** "Approved by <by>": shown on the board an approved request opened, until dismissed or another route. */
  const [inviteApproved, setInviteApproved] = createSignal<{ route: BoardRoute; by: string } | null>(null);
  const refreshInvites = () => {
    setInviteRequests(invites.requests());
    setLiveInvites(invites.list());
    setInviteClock(Date.now());
    const s = invites.state();
    setAskState(s);
    const ask = inviteAsk();
    if (ask !== null && !ask.adopting && s.state === "approved" && s.link) {
      setInviteAsk({ ...ask, adopting: true });
      void inBoardOrder(() => openApprovedInvite(ask.route, s.link!, s.by ?? ""));
    }
  };
  /** Stop this page's request (the route moved on, or it was opened). */
  const endInviteAsk = () => {
    if (inviteAsk() === null) return;
    setInviteAsk(null);
    setAskSince(0);
    invites.cancel();
    setAskState(invites.state());
  };
  /** This page's requests through invite links, one at a time (`inviteRequest.ts`). */
  const askThroughInvite = inviteRequester(invites);
  const [answering, setAnswering] = createSignal<ReadonlySet<string>>(new Set());
  const answerInvite = async (device: string, approve: boolean) => {
    if (answering().has(device)) return;
    setAnswering((current) => new Set([...current, device]));
    try {
      await authAction(() => invites.answer(device, approve, savedDeviceName()));
    } finally {
      setAnswering((current) => new Set([...current].filter((id) => id !== device)));
    }
  };
  /** The Share dialog's invite (`ShareInvite`); `shareInviteSeq` numbers its makes, so only the latest lands. */
  const [shareInvite, setShareInvite] = createSignal<ShareInvite>({ kind: "making", seq: 0 });
  let shareInviteSeq = 0;
  const [shareCopyError, setShareCopyError] = createSignal("");
  const [shareCopied, setShareCopied] = createSignal(false);
  let shareCopiedTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(shareCopiedTimer));
  const makeShareInvite = () => {
    const lv = liveBoard();
    if (wsMode || lv === null) return;
    const seq = ++shareInviteSeq;
    setShareCopyError("");
    setShareCopied(false);
    clearTimeout(shareCopiedTimer);
    let made: ShareInvite;
    try {
      const fragment = invites.draft();
      const t = invites.parse(fragment);
      made = { kind: "draft", link: boardInviteLink(location.href, lv.slug, fragment), id: t?.id ?? "", expiresMs: t?.expiresMs ?? 0 };
    } catch (e) {
      made = {
        kind: "error",
        error: readOnly()
          ? "Only people who can edit this board can make invite links."
          : `Couldn't make an invite link: ${e instanceof Error ? e.message : String(e)}`,
      };
    }
    setShareInvite({ kind: "making", seq });
    setShareInvite((shown) => shareInviteResult(shown, seq, made));
  };
  const openShare = () => {
    setShowShare(true);
    setServerError("");
    makeShareInvite();
    if (!wsMode && authState().server) void refreshServerStatus();
  };
  /** The shown invite's fragment (`#inv1.…` of its link). */
  const fragmentOf = (link: string) => link.slice(link.indexOf("#") + 1);
  /** Activate the shown invite (record it), labelled as the board. Resolves once it's stored; rejects otherwise. */
  const activateShareInvite = async (shown: { link: string; id: string }): Promise<void> => {
    await invites.activate(fragmentOf(shown.link), { target: null, title: board.title, byName: savedDeviceName() });
    setShareInvite((s) => shareInviteActivated(s, shown.id));
    refreshInvites();
  };
  const copyFailed = (e: unknown, copiedAnyway: boolean) => {
    const why = e instanceof Error ? e.message : String(e);
    if (copiedAnyway) makeShareInvite();
    setShareCopyError(copiedAnyway
      ? `Couldn't activate this invite link: ${why} — don't send the link you copied.`
      : `Couldn't activate this invite link, so nothing was copied: ${why}`);
  };
  /** Copy the shown invite, activating it first: the clipboard gets the link only once its record is stored
   *  (a ClipboardItem holding the promise keeps the user activation, as CardDetail's copyLink does). */
  const copyShareInvite = (): void => {
    const shown = shareInvite();
    if (shown.kind !== "draft" && shown.kind !== "active") return;
    setShareCopyError("");
    const activation = activateShareInvite(shown);
    const text = activation.then(() => new Blob([shown.link], { type: "text/plain" }));
    const done = () => { setShareCopied(true); clearTimeout(shareCopiedTimer); shareCopiedTimer = setTimeout(() => setShareCopied(false), 2000); };
    const viaWriteText = () => activation.then(() => {
      if (!navigator.clipboard?.writeText) throw new Error("no Clipboard API");
      return navigator.clipboard.writeText(shown.link);
    }).then(done);
    const write = typeof ClipboardItem !== "undefined" && navigator.clipboard?.write !== undefined
      ? navigator.clipboard.write([new ClipboardItem({ "text/plain": text })]).then(done, () => viaWriteText())
      : viaWriteText();
    void write.catch((e) => activation.then(
      () => setShareCopyError("Copy the link from the box: the clipboard isn't available here."),
      () => copyFailed(e, false),
    ));
  };
  /** Ctrl/Cmd+C or any copy of the link field: both draft and active links go through `activateShareInvite`
   *  (re-verifying status); the only branch is on which browser clipboard API is available. */
  const onShareLinkCopy = (e: ClipboardEvent) => {
    const shown = shareInvite();
    if (shown.kind !== "draft" && shown.kind !== "active") return;
    if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write !== undefined) {
      e.preventDefault();
      copyShareInvite();
      return;
    }
    // No async clipboard: the native copy goes through; activate alongside and say so if it fails.
    void activateShareInvite(shown).catch((err) => copyFailed(err, true));
  };
  const revokeShareInvite = async (inv: BoardInvite) => {
    const ok = await authAction(() => invites.revoke(inv.id));
    if (ok) setShareInvite((shown) => shareInviteRevoked(shown, inv.id));
    refreshInvites();
  };
  /** The copy of a card's link: an invite that opens the card, when this device can make one for the card's
   *  board (the live one); else the name-only card link, which opens on devices that have the board. Never
   *  rejects. */
  const cardInviteLink = async (project: string, id: string, title: string): Promise<string> => {
    const nameOnly = cardShareLink(location.href, project, id, fingerprintOf(project));
    if (liveBoard()?.slug !== project || readOnly()) return nameOnly;
    try {
      return boardInviteLink(location.href, project, await invites.create({ target: id, title, byName: savedDeviceName() }), id);
    } catch {
      return nameOnly;
    }
  };
  /** A pasted invite link (a paste box): open it as a route, as if it had been opened from the address bar, but
   *  with the invite kept in memory (`BoardRoute.invite`), never in the URL or history. False when `link` isn't
   *  an invite link. */
  const openInviteLink = (link: string): boolean => {
    if (invites.parse(link.trim()) === null) return false;
    const pasted = pastedLinkRoute(location.search, link);
    if (pasted === null) return false;
    flushFilterUrl();
    history.pushState(null, "", location.pathname + pasted.search);
    filterFromUrl();
    void queueRoute(pasted.fragment).catch(() => {});
    return true;
  };
  // `false` when the lib refused (not an Admin, already that mode): the caller puts the
  // dropdown back on the board's real setting.
  const setAccess = (m: AccessMode) => authAction(() => auth.setAccess(m));
  const accessLabel = (a: AccessMode) =>
    ({
      restricted: "Restricted — only people you approve",
      viewer: "Anyone with the link can view",
      editor: "Anyone with the link can edit",
    })[a];
  const claimPasskey = async () => {
    setPasskeyMsg("");
    try {
      if (!(await auth.claimWithPasskey())) setPasskeyMsg("passkey not set up (cancelled or unsupported)");
    } catch (error) {
      // riftpipe v0.1.6 rejects with "Board still syncing: …" on a link-joined device that hasn't caught up.
      setPasskeyMsg(error instanceof Error ? error.message : String(error));
    }
    refreshAuth();
  };
  const linkPasskey = async () => {
    setPasskeyMsg("");
    if (!(await auth.linkWithPasskey())) setPasskeyMsg("couldn't link with a passkey (cancelled, or not this board's passkey)");
    refreshAuth();
  };

  // A mesh peer announced a different riftpipe protocol version (or predates
  // versioning). Detection lives in the library; we only render its event.
  const [versionMismatch, setVersionMismatch] = createSignal<ProtocolMismatch | null>(null);
  // True once `version.json` reports a newer buildId than the bundle running in this tab.
  const [updateAvailable, setUpdateAvailable] = createSignal(false);
  const reloadBarReason = (): "peer-newer" | "new-version" | null => {
    if (isPeerNewer(versionMismatch())) return "peer-newer";
    if (updateAvailable()) return "new-version";
    return null;
  };
  // Drag-and-drop: which card is being dragged (by key), and which column is hovered.
  const [draggedId, setDraggedId] = createSignal<string | null>(null);
  const [dragOverCol, setDragOverCol] = createSignal<string | null>(null);
  // Column reorder: which column's title is being dragged (board view, `columnEdit.ts`).
  const [draggedCol, setDraggedCol] = createSignal<string | null>(null);
  // The board-wide Activity panel, and this device's id (for "You" labels).
  const [showActivity, setShowActivity] = createSignal(false);
  const [myId, setMyId] = createSignal("");
  // Files a pre-board-scoping version left in the quarantine (.legacy-root/): listed in a small
  // "Recovered files" panel; restoring moves them into the board tree, where an old root board
  // becomes its own project.
  const [quarantine, setQuarantine] = createSignal<string[]>([]);
  const [showQuarantine, setShowQuarantine] = createSignal(false);
  const [quarantineMsg, setQuarantineMsg] = createSignal("");
  const refreshQuarantine = async () => {
    try { setQuarantine(await listQuarantine()); } catch { /* storage unavailable */ }
  };
  const restoreFiles = async (paths: string[]) => {
    if (readOnly()) return;
    const what = paths.length === 1 ? paths[0] : `${paths.length} files`;
    if (!confirm(`Restore ${what} into this board? Everyone on this board will get ${paths.length === 1 ? "it" : "them"}.`)) return;
    const b = boardId();
    let restored: string[] | null = null;
    let error: string | undefined;
    try {
      restored = await restoreQuarantine(paths);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
    let remaining = quarantine();
    try { remaining = await listQuarantine(); setQuarantine(remaining); } catch { /* storage unavailable */ }
    setQuarantineMsg(restoreMessage({ requested: paths, restored, remaining, error, boardChanged: boardId() !== b }));
    void refresh();
  };

  // ── The board list (this browser's, never synced) and the one live board ──
  // The live board is the one the page connected to (`liveLink`, from the list): the wasm's active
  // tree holds its files at the root. Every other board on the list is read from its local copy,
  // read-only. The address bar names a board by its slug (`?b=`) and never holds its link (the
  // board's secret): a link arriving in the hash (a first join, an invite) is stored, then dropped
  // from the URL. The ws transport (native bridge) puts a signaling room in the hash, not a link:
  // no list, one unlisted board, and the hash stays.
  const [boardList, setBoardList] = createSignal<BoardList>(emptyList());
  // Read after the preceding write commits, so a failed save doesn't leave a board that looks
  // joined in this tab, and a background update can't overwrite a still-pending first join.
  let boardListWrite = Promise.resolve();
  const updateBoards = (f: (l: BoardList) => BoardList): Promise<void> => {
    const write = boardListWrite.then(async () => {
      const next = f(loadList(secretKV()));
      await saveList({ setItem: secretSetPersisted }, next);
      setBoardList(next);
    });
    boardListWrite = write.catch((e) => console.warn("couldn't save the board list on this device:", e));
    return write;
  };
  const [liveBoard, setLiveBoard] = createSignal<{ slug: string; topic: string } | null>(null);
  let historyStarted = false;
  setBoards(liveBoard, (slug) => bySlug(boardList(), slug)?.topic ?? null);
  // The Share dialog is the live board's: another board going live closes it (its invite was the last board's).
  const liveTopic = createMemo(() => liveBoard()?.topic ?? null);
  createEffect(on(liveTopic, () => setShowShare(false), { defer: true }));
  /** No board on this browser yet: the first-board page replaces the columns. */
  const [needFirstBoard, setNeedFirstBoard] = createSignal(false);
  /** Whether this site starts new boards (config.json, siteConfig.ts). Off until it's read, so a join-only
   *  site never flashes New board. */
  const [newBoards, setNewBoards] = createSignal(false);
  /** Startup couldn't open this browser's own (pre-upgrade) board. */
  const [startError, setStartError] = createSignal("");
  const [boardLinkNotice, setBoardLinkNotice] = createSignal<BoardLinkNotice | null>(null);
  // Boards whose riftpipe-board.toml this session already backfilled (or found present).
  const backfilled = new Set<string>();

  const [view, setView] = createSignal<View>(parseView(location.search) ?? { kind: "board", project: "" });
  /** The switcher's boards, by name: `{slug, title}`. */
  const projects = createMemo<ProjectInfo[]>(() =>
    sortedEntries(boardList()).map((e) => ({ slug: e.slug, title: e.name ?? e.slug }))
  );
  /** The board the board view shows ("" in the All view). */
  const project = (): string => { const v = view(); return v.kind === "board" ? v.project : ""; };
  const projectTitle = (slug: string) => projects().find((p) => p.slug === slug)?.title ?? slug;
  const boardPickerLabel = (board: ProjectInfo) => {
    const notice = boardLinkNotice();
    return (notice?.kind === "ambiguous" ? notice.candidates.find((b) => b.slug === board.slug)?.label : null) ?? board.title;
  };
  /** Listed board `slug`'s fingerprint (what its card links carry as `fp=`), or null when it isn't listed. */
  const fingerprintOf = (slug: string): string | null => {
    const e = bySlug(boardList(), slug);
    return e ? boardFingerprint(e.topic) : null;
  };
  const liveName = () => { const lv = liveBoard(); return lv ? projectTitle(lv.slug) : ""; };
  // Paint early cards with fallback columns, but wait until we have the real columns or
  // catch-up has confirmed that this legacy board can use its defaults.
  const columnsSynced = () => {
    const lv = liveBoard();
    return liveReady() && lv !== null
      && boardColumnsReady(board.liveColumns, lv.topic, wsMode || bySlug(boardList(), lv.slug)?.hosted === true);
  };
  const waitingForColumns = createMemo(() => {
    const topic = liveBoard()?.topic;
    return topic !== undefined && liveReady() && board.liveColumns?.topic === topic && !columnsSynced() && !noAccess() ? topic : null;
  });
  const [columnSyncWarningTopic, setColumnSyncWarningTopic] = createSignal<string | null>(null);
  const [recoveryHeldTopic, setRecoveryHeldTopic] = createSignal<string>();
  createEffect(() => {
    const topic = waitingForColumns();
    setColumnSyncWarningTopic(null);
    if (topic === null) return;
    const timer = setTimeout(() => setColumnSyncWarningTopic(topic), 3_000);
    onCleanup(() => clearTimeout(timer));
  });
  // The board search's box (both views; its text is the view filter's query). `/` focuses it, Esc clears it.
  let boardSearchInput: HTMLInputElement | undefined;

  // Reload the board and nudge an open card (`boardReload.ts`): after a change, only the changed
  // cards' files are reread and patched into the board the last reload read; a full reload when
  // the board opens, the view changes, a user action asks for one, or a change can't be patched
  // (board.md, the board's name, the All view). Nothing is read before a board is live: reading
  // the tree with no link would mint a board secret.
  // The Unknown column's grace for "row.toml missing" (rowGrace.ts): since when each card has read so,
  // and the time the grace check last ran; a timer reruns it when the next card's grace ends.
  const [rowMissingSince, setRowMissingSince] = createSignal<RowMissingSince>(new Map());
  const [graceNow, setGraceNow] = createSignal(Date.now());
  let graceTopic: string | null = null;
  /** After a paint of board `topic`: track its row-missing cards. On the board's first paint with no
   *  peer connected they show at once (no sync can bring their rows); otherwise each waits its grace. */
  const trackRowGrace = (topic: string) => {
    const now = Date.now();
    const immediate = topic !== graceTopic && mesh().state !== "connected";
    graceTopic = topic;
    const missing = board.cards.filter((c) => c.rowProblem?.kind === "row-missing").map((c) => c.key);
    setRowMissingSince(trackRowMissing(rowMissingSince(), missing, now, immediate));
    setGraceNow(now);
  };
  createEffect(() => {
    const due = nextRowMissingDue(rowMissingSince(), graceNow());
    if (due === null) return;
    const timer = setTimeout(() => setGraceNow(Date.now()), due);
    onCleanup(() => clearTimeout(timer));
  });

  /** What one reload read: the boards to show (the live one, or every one in the All view), the
   *  live board's name, and (board view) the live board as `patchBoard` patches it. */
  type Reloaded = { boards: ProjectBoard[]; live: LoadedBoard | null; name: string | null; caughtUp: boolean };
  const reload = boardReload<[{ slug: string; topic: string }, View], Reloaded>({
    scope: () => {
      const lv = liveBoard();
      return lv === null || !liveReady() ? null : [lv, view()];
    },
    load: async ([lv, v]) => {
      // Only a load that starts after catch-up can confirm board.md is still absent.
      const caughtUp = !wsMode && meshCaughtUpTopic() === lv.topic;
      const [live, name] = await Promise.all([v.kind === "all" ? null : loadBoard(lv.slug), boardName(lv.slug)]);
      const boards = live === null
        ? await getAllBoards(wsMode ? [{ slug: lv.slug, title: lv.slug }] : projects())
        : [{ project: lv.slug, ...live.board }];
      return { boards, live, name, caughtUp };
    },
    patch: async ([lv], prev, paths) => {
      const ids = prev.live === null ? null : cardsToReread(prev.live, paths);
      if (prev.live === null || ids === null) return null;
      const live = await patchBoard(lv.slug, prev.live, ids);
      return { ...prev, boards: [{ project: lv.slug, ...live.board }], live };
    },
    paint: async ([lv, v], { boards, name, caughtUp }) => {
      setBoard("title", v.kind === "all" ? "All boards" : name ?? boards[0]?.title ?? lv.slug);
      setBoard("columns", reconcile(unionColumns(boards)));
      setBoard("colsOf", reconcile(Object.fromEntries(boards.map((b) => [b.project, b.columns]))));
      setBoard("repoOf", reconcile(Object.fromEntries(boards.map((b) => [b.project, b.repo]))));
      setBoard(
        "cards",
        reconcile(
          boards.flatMap((b) => b.cards.map((c) => ({ ...c, project: b.project, key: cardKey(b.project, c.id), readonly: b.project !== lv.slug }))),
          { key: "key" },
        ),
      );
      trackRowGrace(lv.topic);
      setBoard("leftovers", reconcile(boards.filter((b) => b.project === lv.slug).flatMap((b) => b.leftovers.map((id) => ({ project: b.project, id })))));
      setBoard("archived", v.kind === "board" ? (boards[0]?.archived ?? 0) : 0);
      setBoard("liveColumns", { topic: lv.topic, hasBoardMd: boards.find((b) => b.project === lv.slug)?.hasBoardMd ?? false, caughtUp });
      setBoard("loaded", true);
      void refreshDecisions(lv.slug);
      // The tiles' staleness reads the history store: start it once a board has painted (not
      // before one is live: reading the log would open a tree).
      if (!historyStarted) {
        historyStarted = true;
        requestAnimationFrame(() => setTimeout(startHistory, 0));
      }
      if (open()) setDetailTick((x) => x + 1);
      const waiting = pendingCard;
      if (waiting !== null && isCurrentRoute(waiting.route) && !noAccess()) {
        const { card } = waiting;
        if (board.cards.some((c) => c.key === cardKey(card.project, card.id) && !c.readonly)) {
          pendingCard = null;
          setOpen(card);
        } else if (card.project === lv.slug) {
          // A link to an archived card: the board doesn't list it; open it (read-only) if the archive does.
          void isArchived(card.project, card.id).then((a) => {
            if (a && pendingCard === waiting && isCurrentRoute(waiting.route)) {
              pendingCard = null;
              setOpen(card);
            }
          });
        }
      }
      if (!wsMode && name !== null && name !== bySlug(boardList(), lv.slug)?.name) {
        void updateBoards((l) => updateEntry(l, lv.slug, { name }));
      }
      // A board without riftpipe-board.toml gets one from board.md's title (once its access is known).
      if (name !== null && liveReady() && !readOnly() && !backfilled.has(lv.slug)) {
        backfilled.add(lv.slug);
        try { await backfillBoardName(lv.slug); } catch { /* the board's access changed — next session */ }
      }
    },
    failed: () => {
      // Transient once loaded — the next event retries. But if the very first
      // load fails, storage is broken: show no board + warning rather than an
      // eternal spinner.
      if (!board.loaded) {
        setBoard("title", "");
        setBoard("columns", reconcile([]));
        setBoard("colsOf", {});
        setBoard("repoOf", {});
        setBoard("cards", reconcile([], { key: "key" }));
        setBoard("loaded", true);
        setStorageBroken(true);
      }
    },
  });
  /** Reload the whole board. */
  const refresh = () => reload.full();

  const navigate = (next: View) => {
    void flushCapture();
    setBoardLinkNotice(null);
    flushFilterUrl();
    history.pushState(null, "", location.pathname + filterSearch(decisionsSearch(archiveSearch(cardSearch(viewSearch(location.search, next), null), false), false), NO_FILTER) + keptHash());
    filterFromUrl(); // another view starts unfiltered; Back brings this one's filter back
    setView(next);
    setArchiveOpen(false);
    setDecisionsRoute({ open: false, id: null });
    setOpen(null);
    pendingCard = null;
    void refresh();
  };

  // Board changes (a route, a switch, a new board) run one at a time: a Back pressed while a
  // switch still connects waits for it, so neither connects to the other's board.
  let boardChain: Promise<unknown> = Promise.resolve();
  const inBoardOrder = <T,>(fn: () => Promise<T>): Promise<T> => {
    const run = boardChain.then(fn);
    boardChain = run.catch((e) => console.warn("couldn't open the board:", e));
    return run;
  };

  let currentRoute: BoardRoute | null = null;
  const isCurrentRoute = (route: BoardRoute) => currentRoute === route && boardRouteKey(location.href) === route.key;
  const replaceRouteUrl = (route: BoardRoute, url: string) => {
    history.replaceState(null, "", url);
    route.key = boardRouteKey(location.href); // This attempt's own rewrite, not a new navigation.
  };

  // Connect P2P to the live board by its link. Merges arrive via `watch`.
  /** The live board's link: the one it connected with, or the ticket this browser hosts it on.
   *  Null before the first connect. The Share dialog's invite is built from it. */
  const [liveLink, setLiveLink] = createSignal<string | null>(null);
  /** Connected, with the auth state read since: whether this device may write is known. */
  const [liveReady, setLiveReady] = createSignal(false);
  // A board this device joined by a link waits for its auth log (`authWait.ts`): until then the auth bar says
  // Syncing… and nothing offers Claim. Held per tab: seeded from the stored wait when a board goes live or is
  // joined here, and ended only by this tab's own auth state. A sibling tab ending the stored wait doesn't end
  // it here, as this tab's session may not hold the owner's claim yet; nor does a storage error skip it.
  const [waitingHere, setWaitingHere] = createSignal<ReadonlySet<string>>(new Set());
  const holdAuthWait = (topic: string) => setWaitingHere((s) => (s.has(topic) ? s : new Set(s).add(topic)));
  const releaseAuthWait = (topic: string) => {
    endAuthWait(localStorage, topic);
    setWaitingHere((s) => {
      if (!s.has(topic)) return s;
      const next = new Set(s);
      next.delete(topic);
      return next;
    });
  };
  const authWait = createMemo(() => {
    const lv = liveBoard();
    return lv !== null && !wsMode && waitingHere().has(lv.topic);
  });
  /** End the live board's wait once its auth log was seen; `locked` is the lib's auth state right now. Only once
   *  the board's session is up (`liveReady`): before it, the lib's state is another board's, or none. Only from
   *  `refreshAuth`, right after it set that state: ending the wait against an older one would show Claim on a
   *  board that is claimed by now. */
  const checkAuthWait = (locked: boolean) => {
    const lv = liveBoard();
    if (lv === null || !liveReady() || !untrack(authWait) || !authLogSeen(lv.topic, locked, meshCaughtUpTopic())) return;
    releaseAuthWait(lv.topic);
  };
  /** Whether the auth bar and Share offer Claim: the live board's session is up and its state is this tab's
   *  own read of it (a session's state names this device), the board is unclaimed, and it doesn't wait for its
   *  auth log. Before that the state is the default or the previous board's, and a click would claim nothing,
   *  or the board being left. */
  const offerClaim = () =>
    liveReady() &&
    authState().device !== "" &&
    !authState().locked &&
    authState().canClaim &&
    (!authWait() || authState().creator !== "");
  const awaitingDelegation = () =>
    liveReady() &&
    authState().device !== "" &&
    !authState().locked &&
    !authState().canClaim &&
    authState().creator !== "" &&
    !authWait();
  const authSyncing = () => !authState().locked && authWait() && !offerClaim();
  /** What a waiting board waits for: with no peer, the board's host or another member that has its full auth log
   *  (riftpipe v0.1.7) to come online.
   *  There's no timeout: guessing "unclaimed" is the fork a Claim would make on a claimed board. */
  const authSyncingHint = () => (mesh().peers === 0 ? "waiting for the board's host or another member to come online" : "checking whether this board has an owner");
  createEffect(() => {
    const live = liveBoard();
    const connected = liveReady();
    setRecoveryHeldTopic(live && connected ? meshCatchUpHeldTopic() : undefined);
  });
  /** Connect to the board `link` names ("": this browser hosts — its own board, or a fresh one
   *  after `startNewBoard`). Nothing reads the tree before the first connect: until it enters a
   *  board, the wasm would look for a link in the URL, which no longer has one. */
  const connect = async (link: string): Promise<{ connected: boolean; hostTicket: string | null } | null> => {
    if (link === liveLink()) return null; // the board is already live
    setLiveLink(link);
    setLiveReady(false);
    // The last board's invites and requests: the refresh after the connect reads this board's.
    setInviteRequests([]);
    setLiveInvites([]);
    // A board switch is coming: flush any unsettled auto-capture edits on the
    // current board before switching away.
    await flushCapture();
    let res = { connected: false, hostTicket: null as string | null };
    try {
      res = await measured("open:connect", () => connectPeer(link));
    } catch (_e) {
      // no peer / signaling unavailable — runs fine solo
    }
    // A host answers on its own ticket: that is the board's link now.
    if (res.hostTicket && liveLink() === link) setLiveLink(res.hostTicket);
    refreshAuth();
    return res;
  };

  /** A board this browser hosts got its relay address after the connect handed out a link
   *  without one (`riftpipe:host-ticket`): `ticket` replaces the live link and the listed one,
   *  if it is still the live board's. */
  const adoptHostTicket = async (ticket: string) => {
    const link = liveLink();
    if (!link || link === ticket) return;
    const [was, now] = [await linkTopic(link), await linkTopic(ticket)];
    if (was === null || was !== now || liveLink() !== link) return;
    setLiveLink(ticket);
    const lv = liveBoard();
    if (lv !== null && lv.topic === now && bySlug(loadList(secretKV()), lv.slug)?.hosted) {
      void updateBoards((l) => updateEntry(l, lv.slug, { link: ticket }));
    }
  };

  /** Make listed board `slug` live over `link`: connect, note what the connect learned (a host's
   *  ticket), remember it as the last board, and show it. */
  const goLive = async (route: BoardRoute, slug: string, link: string) => {
    const entry = bySlug(loadList(secretKV()), slug);
    if (!entry) return;
    setNeedFirstBoard(false);
    setLiveReady(false);
    if (isAuthWaiting(localStorage, entry.topic)) holdAuthWait(entry.topic);
    setLiveBoard({ slug, topic: entry.topic });
    const res = await connect(link);
    if (!isCurrentRoute(route)) return;
    // The live link, not res.hostTicket: a relay address may have arrived since.
    const hostLink = res?.hostTicket ? (liveLink() ?? res.hostTicket) : null;
    // This device hosts it (a link to its own board): no host to catch up with, so no auth log to wait for.
    if (hostLink && untrack(authWait)) {
      setAuthState(auth.state());
      releaseAuthWait(entry.topic);
    }
    void updateBoards((l) => {
      let next = setLast(l, slug);
      if (hostLink && (hostLink !== entry.link || !entry.hosted)) {
        next = updateEntry(next, slug, { link: hostLink, hosted: true });
      }
      return next;
    });
    setLiveReady(true);
    setMesh(meshStatus());
    void refreshQuarantine();
    await measured("open:reload", refresh);
  };

  /** `?b=<slug>` (or the All view, unless this is a fingerprint card link), replacing this
   *  entry (a `card` param stays; a link in the hash is dropped). */
  const replaceRoute = (route: BoardRoute, slug: string, fingerprintLink = false) => {
    const next: View = !fingerprintLink && parseView(location.search)?.kind === "all" ? { kind: "all" } : { kind: "board", project: slug };
    const search = viewSearch(location.search, next);
    replaceRouteUrl(route, location.pathname + (hasIncomingInvite() ? filterSearch(search, viewFilter()) : search));
    setView(next);
  };

  /** Switch the live board to listed board `slug` (a new history entry), or just show it when it
   *  is live already. The URL changes now, on the click (a later push is one Back skips); the
   *  connect is queued and reads the URL when it runs, so a Back pressed meanwhile wins. */
  const switchBoard = (slug: string): Promise<void> => {
    const entry = bySlug(loadList(secretKV()), slug);
    if (!entry) return Promise.resolve();
    setBoardLinkNotice(null);
    const next: View = { kind: "board", project: slug };
    if (liveBoard()?.slug === slug && liveLink() === entry.link) {
      if (view().kind !== "board") navigate(next);
      return Promise.resolve();
    }
    flushFilterUrl();
    history.pushState(null, "", location.pathname + filterSearch(archiveSearch(cardSearch(viewSearch(location.search, next), null), false), NO_FILTER));
    filterFromUrl();
    setView(next);
    setArchiveOpen(false);
    setOpen(null);
    return queueRoute();
  };

  // ── Add board (a link from someone else) ──
  /** The Add-board dialog, prefilled; resolves to the slug added, or null when dismissed without opening it.
   *  `approved`: `link` came with an owner's approval (`AddBoardRequest.approved`). */
  const askAddBoard = (route: BoardRoute, link: string, slug: string, error: string | undefined, approved: boolean) =>
    new Promise<string | null>((resolve) => {
      setBoard("loaded", true); // the dialog shows over the (empty) page, not the loading screen
      setAddBoardReq({ link, slug, error, resolve, isCurrent: () => isCurrentRoute(route), approved });
    });
  /** Put the board `link` names on the list as `slug`. Returns the error to show, or null. A board
   *  already on the list returns `{ known }`. */
  const addBoardFromLink = async (link: string, slug: string, isCurrent?: () => boolean): Promise<AddBoardResult> => {
    const ticket = link.slice(link.lastIndexOf("#") + 1).trim();
    const topic = ticket ? await linkTopic(ticket) : null;
    if (isCurrent?.() === false) return { error: "The board invite is no longer current." };
    if (topic === null) return { error: "that isn't a board link" };
    const known = byTopic(loadList(secretKV()), topic);
    if (known) return { error: `this board is already here as “${known.slug}”`, known: known.slug };
    const waitedBefore = isAuthWaiting(localStorage, topic) || untrack(waitingHere).has(topic);
    try {
      startAuthWait(localStorage, topic);
      holdAuthWait(topic);
      await updateBoards((l) => addEntry(l, { slug, topic, link: ticket, hosted: false, name: null }));
      if (isCurrent?.() === false) return { error: "The board invite is no longer current." };
    } catch (e) {
      if (!waitedBefore) releaseAuthWait(topic); // not added: no wait left behind
      return { error: e instanceof Error ? e.message : String(e) };
    }
    return null;
  };

  // ── New board (this browser hosts it) ──
  /** Start a fresh board named `raw` and make it live. Returns the error to show, or null. */
  const createNewBoard = (raw: string): Promise<string | null> => inBoardOrder(async () => {
    let name: string;
    try { name = cleanBoardName(raw); } catch (e) { return e instanceof Error ? e.message : String(e); }
    const slug = freeSlug(loadList(secretKV()), slugifyBoardName(name) || "board");
    await flushCapture();
    try { startNewBoard(); } catch (e) { return e instanceof Error ? e.message : String(e); }
    setLiveBoard(null);
    const ticket = (await connect(""))?.hostTicket ?? ""; // this browser hosts a fresh board
    const topic = ticket ? await linkTopic(ticket) : null;
    if (topic === null) return "couldn't start a board here (offline?) — reload and try again";
    const link = liveLink() || ticket; // a relay address may have arrived since the connect
    // Once the URL names this board, a reload must be able to find it in the sealed list.
    try {
      await updateBoards((l) => setLast(addEntry(l, { slug, topic, link, hosted: true, name }), slug));
    } catch {
      return "couldn't save the new board on this device";
    }
    // Publish the new route before exposing the live board: initBoard's watched writes
    // can paint its columns before initBoard returns.
    const next: View = { kind: "board", project: slug };
    history.replaceState(null, "", location.pathname + filterSearch(archiveSearch(cardSearch(viewSearch(location.search, next), null), false), NO_FILTER));
    filterFromUrl();
    setView(next);
    setArchiveOpen(false);
    setOpen(null);
    pendingCard = null;
    setLiveBoard({ slug, topic });
    // A relay address may have arrived while the list was being persisted.
    const latestLink = liveLink();
    if (latestLink && latestLink !== link) void updateBoards((l) => updateEntry(l, slug, { link: latestLink }));
    setNeedFirstBoard(false);
    setBoardLinkNotice(null);
    try { await measured("open:initBoard", () => initBoard(slug, name)); } catch (e) { console.warn("couldn't write the new board's name:", e); }
    setLiveReady(true);
    setMesh(meshStatus());
    void refreshQuarantine();
    await measured("open:reload", refresh);
    return null;
  });

  /** Reject a card link without opening a board or leaving its card in the URL. */
  const rejectCardLink = (route: BoardRoute, notice: BoardLinkNotice): "blocked" => {
    setBoardLinkNotice(notice);
    const q = new URLSearchParams(filterSearch(withoutFingerprint(cardSearch(location.search, null)), NO_FILTER));
    q.delete("b");
    q.delete("view");
    const current = liveBoard();
    if (current) {
      if (view().kind === "all") q.set("view", "all");
      else q.set("b", current.slug);
    }
    const search = q.toString();
    replaceRouteUrl(route, location.pathname + (search ? `?${search}` : "") + keptHash());
    filterFromUrl();
    if (!current) {
      setView({ kind: "board", project: "" });
      setNeedFirstBoard(!wsMode && boardList().boards.length === 0);
      setBoard("loaded", true);
    }
    return "blocked";
  };

  /** Board link `ticket` (the URL's hash, or an approved invite's link: `approved`): the listed board it names, with
   *  `ticket` stored as its link, or a new list entry (asking for a label when the URL's `?b=` is taken),
   *  then `?b=<slug>` in the URL and no hash. "none" when `ticket` isn't a board link; "cancelled" when the
   *  label was cancelled; "blocked" when the route moved on or the list couldn't be saved. */
  const adoptLink = async (route: BoardRoute, ticket: string, approved = false): Promise<{ slug: string; link: string } | "blocked" | "none" | "cancelled"> => {
    const kv = secretKV();
    const list = loadList(kv);
    const topic = await linkTopic(ticket);
    if (!isCurrentRoute(route)) return "blocked";
    if (topic === null) {
      console.warn("the URL's #… isn't a board link; ignoring it");
      replaceRouteUrl(route, location.pathname + location.search);
      return "none";
    }
    const known = byTopic(list, topic);
    if (known) {
      // A joined board's newer link replaces the stored one. Keep the invite in the URL
      // until the write commits: a reload must find it here or in the sealed list.
      // A board this device hosts keeps its own link.
      if (!known.hosted && known.link !== ticket) {
        try {
          await updateBoards((l) => updateEntry(l, known.slug, { link: ticket }));
        } catch {
          if (isCurrentRoute(route)) {
            setStartError("Couldn't save the updated board link on this device — reload to try again.");
            setBoard("loaded", true);
          }
          return "blocked";
        }
        if (!isCurrentRoute(route)) return "blocked";
      }
      replaceRoute(route, known.slug);
      return { slug: known.slug, link: ticket };
    }
    let slug: string | null = proposedSlug(location.search, topic);
    if (bySlug(list, slug)) {
      slug = await askAddBoard(route, ticket, freeSlug(list, slug), undefined, approved);
      if (!isCurrentRoute(route)) return "blocked";
    } else {
      const err = await addBoardFromLink(ticket, slug, () => isCurrentRoute(route));
      if (!isCurrentRoute(route)) return "blocked";
      if (err) {
        slug = await askAddBoard(route, ticket, freeSlug(loadList(kv), slug), err.error, approved);
        if (!isCurrentRoute(route)) return "blocked";
      }
    }
    if (slug !== null) {
      replaceRoute(route, slug);
      return { slug, link: ticket };
    }
    replaceRouteUrl(route, location.pathname + filterSearch(location.search, viewFilter())); // cancelled: no link
    return "cancelled";
  };

  /** An invite link to board id `board` (its fragment `fragment`, `inv1.…`: the URL's hash, or a pasted one). A
   *  listed board it names opens (and the URL's card): this device is a member already. Otherwise this page asks
   *  the owner through it: the fragment leaves the address bar (`?b=<slug>`, and `card=`, stay), and the request
   *  panel shows until it's answered. */
  const startInvite = (route: BoardRoute, board: string, fragment: string): { slug: string; link: string } | "blocked" => {
    const known = loadList(secretKV()).boards.find((e) => invites.boardIdOf(e.topic) === board);
    if (known) {
      replaceRoute(route, known.slug);
      return { slug: known.slug, link: known.link };
    }
    const v = parseView(location.search);
    replaceRouteUrl(route, location.pathname + filterSearch(location.search, viewFilter()));
    setInviteAsk({ route, slug: v?.kind === "board" ? v.project : null, adopting: false });
    setAskSince(0);
    setInviteApproved(null);
    setNeedFirstBoard(false);
    setBoard("loaded", true);
    void askThroughInvite(fragment, savedDeviceName(), {
      asking: () => inviteAsk()?.route === route,
      asked: () => { setAskSince(Date.now()); refreshInvites(); },
      failed: (e) => {
        endInviteAsk();
        setStartError(`Couldn't ask the owner through this invite link: ${e instanceof Error ? e.message : String(e)}`);
        if (liveBoard() === null) setNeedFirstBoard(boardList().boards.length === 0);
      },
    });
    return "blocked";
  };

  /** This page's request was approved with board link `link`: open the board (and the URL's card) as a link
   *  in the address bar would, without putting the link in the URL. Runs in board order. Whatever stops it
   *  (the route moved on, the label cancelled, the list unsaved) ends the request, so its panel never stays. */
  const openApprovedInvite = async (route: BoardRoute, link: string, by: string) => {
    const endOurs = () => {
      if (inviteAsk()?.route === route) endInviteAsk();
    };
    if (inviteAsk()?.route !== route) return;
    if (!isCurrentRoute(route)) return endOurs();
    const start = await adoptLink(route, link, true);
    if (start === "blocked" || start === "cancelled") return endOurs();
    if (start === "none") {
      endOurs();
      setStartError("The owner's approval didn't hold a board link this device could open — ask the owner for a new invite link.");
      return;
    }
    setInviteApproved({ route, by });
    awaitUrlCard(route, start.slug);
    await goLive(route, start.slug, start.link);
    endOurs();
  };

  /** The board the URL names, with the link to connect over — or "host" (a pre-upgrade browser's
   *  own board: connect with no link), or null (no board yet). An invite link in the hash opens a
   *  listed board it names, or asks the owner (`startInvite`). A board link in the hash is stored (a
   *  link this list doesn't know is added, asking for a label when its slug is taken) and then
   *  dropped from the URL, which keeps only `?b=<slug>`. A `?b=` (and `fp=`, which wins) this
   *  list lacks shows a message, and the last board opens instead (without the URL's card).
   *  An ambiguous or malformed fingerprint blocks the card link without opening a board. */
  const resolveStart = async (route: BoardRoute, fp: string | null): Promise<{ slug: string; link: string } | "host" | "blocked" | null> => {
    const kv = secretKV();
    const list = loadList(kv);
    setBoardList(list);
    const hash = route.invite ?? location.hash.slice(1);
    if (hash && fp === null) {
      const invite = invites.parse(hash);
      if (invite !== null) return startInvite(route, invite.board, hash);
      const start = await adoptLink(route, hash);
      if (start !== "none" && start !== "cancelled") return start;
    }
    const v = parseView(location.search);
    const fresh = loadList(kv);
    // A fingerprint selects the board even when the sender's slug isn't valid here (e.g. MyBoard).
    // Resolve before rewriting b= to the local slug and parsing the card ID (tk_3d6aad83).
    const slug = v?.kind === "board" ? v.project : null;
    const fromUrl = fp !== null || slug !== null ? linkedBoard(fresh, slug, fp) : null;
    if (fromUrl?.kind === "ambiguous") {
      const candidates = sortedEntries({ ...fresh, boards: fromUrl.candidates })
        .map((b) => ({ slug: b.slug, label: b.name ? `${b.name} (${b.slug})` : b.slug }));
      return rejectCardLink(route, { kind: "ambiguous", candidates });
    }
    const named = fromUrl?.kind === "matched" ? fromUrl.entry : null;
    if (fromUrl?.kind === "missing") {
      const notice = { kind: "missing", slug, clash: fromUrl.clash } as const;
      if (slug === null) return rejectCardLink(route, notice);
      setBoardLinkNotice(notice);
      // The last board opens instead, without the URL's card, fingerprint or view filter: they were the missing board's.
      const q = new URLSearchParams(location.search);
      if (q.has("card") || q.has(BOARD_FP_PARAM) || isFilterActive(parseFilterParams(location.search))) {
        replaceRouteUrl(route, location.pathname + filterSearch(withoutFingerprint(cardSearch(location.search, null)), NO_FILTER));
        filterFromUrl();
      }
    }
    const target = named ?? (fresh.last !== null ? bySlug(fresh, fresh.last) : null);
    if (target) {
      replaceRoute(route, target.slug, fp !== null);
      return { slug: target.slug, link: target.link };
    }
    if (hostsOwnBoard()) return "host";
    return null;
  };

  /** A pre-upgrade browser's own hosted board: connect as before (an empty link hosts it), then
   *  put it on the list. */
  const openOwnBoard = async (route: BoardRoute) => {
    const ticket = (await connect(""))?.hostTicket ?? "";
    if (!isCurrentRoute(route)) return;
    const topic = ticket ? await linkTopic(ticket) : null;
    if (!isCurrentRoute(route)) return;
    if (topic === null) {
      setStartError("This browser's board couldn't be opened (offline?) — reload to try again.");
      setBoard("loaded", true);
      return;
    }
    const kv = secretKV();
    const known = byTopic(loadList(kv), topic);
    const slug = known?.slug ?? freeSlug(loadList(kv), "my-board");
    const link = liveLink() || ticket; // a relay address may have arrived since the connect
    if (!known) {
      try {
        await updateBoards((l) => addEntry(l, { slug, topic, link, hosted: true, name: null }));
      } catch {
        if (isCurrentRoute(route)) {
          setStartError("Couldn't save this browser's board on this device — reload to try again.");
          setBoard("loaded", true);
        }
        return;
      }
      if (!isCurrentRoute(route)) return;
    }
    replaceRoute(route, slug);
    awaitUrlCard(route, slug);
    await goLive(route, slug, link);
  };

  /** Open the URL's card once live board `slug` lists it. A `card` naming another board, or
   *  malformed, is dropped from the URL; one the board doesn't list (yet) just never opens. */
  const awaitUrlCard = (route: BoardRoute, slug: string) => {
    const c = parseCardParam(location.search);
    pendingCard = c !== null && c.project === slug ? { card: c, route } : null;
    if (pendingCard === null && new URLSearchParams(location.search).has("card")) {
      replaceRouteUrl(route, location.pathname + cardSearch(location.search, null) + keptHash());
    }
  };

  /** Open the board the URL names (startup, back/forward, a pasted link), and its card. */
  const applyRoute = async (route: BoardRoute) => {
    setStartError("");
    setArchiveOpen(parseArchiveParam(location.search));
    setDecisionsRoute(parseDecisionsParam(location.search));
    setOpen(null);
    pendingCard = null;
    setBoardLinkNotice(null);
    // Another route: this page's request through an invite (and an approval's banner) belonged to the last one.
    if (inviteAsk()?.route !== route) endInviteAsk();
    if (inviteApproved()?.route !== route) setInviteApproved(null);
    const fp = linkFingerprint(location.search);
    // A bridge room has no local board fingerprint to match. Only fingerprint-free links work there.
    if (fp.kind === "invalid" || (wsMode && fp.kind !== "absent")) {
      rejectCardLink(route, { kind: "invalid" });
      return;
    }
    if (wsMode) {
      setView({ kind: "board", project: WS_BOARD });
      setLiveBoard({ slug: WS_BOARD, topic: boardId() });
      awaitUrlCard(route, WS_BOARD);
      await connect(location.hash.slice(1));
      if (!isCurrentRoute(route)) return;
      setLiveReady(true);
      setMesh(meshStatus());
      void refreshQuarantine();
      await refresh();
      return;
    }
    const start = await measured("open:route", () => resolveStart(route, fp.kind === "valid" ? fp.value : null));
    if (!isCurrentRoute(route) || start === "blocked") return;
    if (start === "host") return openOwnBoard(route);
    if (start === null) {
      if (liveBoard() === null) {
        setNeedFirstBoard(true);
        setBoard("loaded", true);
      }
      return;
    }
    awaitUrlCard(route, start.slug);
    await goLive(route, start.slug, start.link);
  };
  /** Open the URL's route (in board order); `invite`: a pasted invite fragment it opens (`BoardRoute.invite`). */
  const queueRoute = (invite?: string) => {
    const key = boardRouteKey(location.href);
    // Back can emit both popstate and hashchange for the same route.
    if (invite === undefined && currentRoute?.pending && currentRoute.key === key) return boardChain.then(() => {});
    const route: BoardRoute = { key, pending: true, invite };
    currentRoute = route;
    // Free the old route's dialog wait. If it started a save, that write still runs.
    const req = addBoardReq();
    if (req?.isCurrent?.() === false) dismissAddBoard(req);
    return inBoardOrder(async () => {
      try {
        if (isCurrentRoute(route)) await applyRoute(route);
      } finally {
        route.pending = false;
      }
    });
  };
  const onRoute = (event?: Event) => {
    // A delayed hashchange may arrive after popstate already normalized the address bar.
    if (event instanceof HashChangeEvent && (!event.newURL || boardRouteKey(event.newURL) !== boardRouteKey(location.href))) return;
    filterFromUrl(); // Back/Forward or a pasted link: the filter that entry's URL holds
    void queueRoute().catch(() => {});
  };

  onMount(() => {
    (globalThis as any).riftpipe.boardRefreshes = () => reload.passes();
    // The live board's link, which the address bar no longer shows (console / e2e use).
    (globalThis as any).riftpipe.boardLink = () => liveLink();
    // The live board's fingerprint: the `fp=` its card links carry (console / e2e use).
    (globalThis as any).riftpipe.boardFingerprint = () => {
      const lv = liveBoard();
      return lv === null || wsMode ? null : boardFingerprint(lv.topic);
    };
    // The live board's direct link, which carries its ticket (`?b=<slug>#<ticket>`): the old link that joins
    // without approval (console / e2e use; the Share dialog gives an expiring invite instead).
    (globalThis as any).riftpipe.ticketLink = () => ticketLink();

    // One subscription for every change to the synced tree — our own edits, a
    // peer's merged edit, or another tab in this profile. All funnel through the
    // file API's `watch`; each rereads the changed card (`reload.changed`). The event log lives
    // under events/ and doesn't affect the board view, so skip those. No SSE, no server.
    // Live sketch strokes rewrite a canvas log up to 20×/s; the Sketch watches those itself.
    watch((path) => {
      if (isEventLogPath(path) || isCanvasPath(path)) return;
      if (isDecisionPath(path)) {
        void refreshDecisions();
        return;
      }
      void reload.changed(path);
    });

    // Live connection status for the header pill.
    onMeshStatus(setMesh);
    onMeshCatchUpHold((topic, held) => setRecoveryHeldTopic((current) => held ? topic : current === topic ? undefined : current));
    onMeshCaughtUp((topic) => {
      const lv = liveBoard();
      if (liveReady() && lv?.topic === topic && !columnsSynced()) void refresh();
      refreshAuth(); // the auth state with it: a wait it ends must reflect the current state
    });

    void (async () => {
      const siteConfig = loadSiteConfig();
      await measured("open:ready", ready);
      setNewBoards((await siteConfig).newBoards);
      migrateList(localStorage, secretKV());
      setBoardList(loadList(secretKV()));
      setMyId(auth.deviceId());
      refreshAuth();
      // Auth/membership state changed (lock, grant, revoke, access mode, or a peer update).
      onAuthChange(refreshAuth);
      onRoute();
    })();

    // Pasting a share link into this tab changes the hash; back/forward changes the route.
    window.addEventListener("hashchange", onRoute);
    window.addEventListener("popstate", onRoute);
    // Another tab changed this browser's board list (added a board, saw a new name).
    window.addEventListener("storage", (e) => {
      if (e.key === BOARD_LIST_KEY) setBoardList(loadList(secretKV()));
      // Another tab opened a card of the live board: its dot goes here too.
      const lv = liveBoard();
      if (lv !== null && e.key === seenKey(lv.topic)) setSeen(loadSeen(localStorage, lv.topic, new Date().toISOString()));
    });

    // Invites changed (a request came or was answered, an invite made or revoked), or this page's request did.
    onInviteChange(refreshInvites);

    // A hosted board's link with its relay address, once the endpoint reached a relay.
    window.addEventListener("riftpipe:host-ticket", (e) => {
      const ticket = (e as CustomEvent<string>).detail;
      if (typeof ticket === "string" && ticket) void adoptHostTicket(ticket);
    });

    // The library fires this when a peer speaks a different protocol version.
    window.addEventListener("riftpipe:protocol-mismatch", (e) => {
      try {
        const d = JSON.parse((e as CustomEvent<string>).detail);
        setVersionMismatch({ theirs: d.theirs, ours: d.ours });
      } catch (_e) {
        setVersionMismatch({ theirs: -1, ours: -1 });
      }
    });

    // Notice when a newer riftboard build is deployed (never auto-reloads).
    onCleanup(startVersionCheck(() => setUpdateAvailable(true)));

    // Escape closes a dialog, else the Activity panel (not while a card drawer is on top).
    window.addEventListener("keydown", (e) => {
      if (e.key !== "Escape") return;
      if (showHelp()) return void setShowHelp(false);
      if (showShare()) return void setShowShare(false);
      if (showNewBoard()) return void setShowNewBoard(false);
      const req = addBoardReq();
      if (req) {
        cancelAddBoard(req);
        return;
      }
      if (showActivity() && !open()) closeActivity();
    });

    // `/` focuses the board search (not while typing, or with a dialog or a card open); other keys are the
    // board's shortcuts (`shortcuts.ts`; `?` lists them, even with help open) — never while typing, nor with a
    // card or a dialog open (the help itself still toggles with `?`).
    window.addEventListener("keydown", (e) => {
      if (e.defaultPrevented || open() || showShare() || showNewBoard() || addBoardReq()) return;
      const t = e.target;
      if (e.key === "/") {
        if (e.ctrlKey || e.metaKey || e.altKey || showHelp() || !boardSearchInput?.isConnected) return;
        if (t instanceof HTMLElement && isTypingTarget(t)) return;
        e.preventDefault();
        boardSearchInput.focus();
        boardSearchInput.select();
        return;
      }
      if (isTypingTarget(t)) return;
      const action = shortcutFor(e);
      if (action === null) return;
      if (action === "help") {
        e.preventDefault();
        setShowHelp((v) => !v);
        return;
      }
      if (showHelp() || liveBoard() === null || noAccess() || archiveShown()) return;
      // Arrows only from a card, or with nothing focused: elsewhere (the Activity panel, a list) they scroll.
      if (isDir(action) && t !== document.body && !(t instanceof Element && t.closest("article.card"))) return;
      // A held [ or ] would queue the same move again before the board repaints.
      if (e.repeat && (action === "move-left" || action === "move-right")) return;
      if (runShortcut(action)) e.preventDefault();
    });
  });

  // Closing the panel hands focus back to its toggle.
  let activityToggle: HTMLButtonElement | undefined;
  const closeActivity = () => {
    setShowActivity(false);
    activityToggle?.focus();
  };

  // History: titles of cards that no longer exist (or were renamed) come from
  // the log itself; live cards use their current title.
  const pastTitles = createMemo(() => knownTitles(historyEvents()));
  // When each card last changed (its newest event, on any peer): the tiles' staleness.
  const lastChange = createMemo(() => lastChangeByCard(historyEvents()));
  const staleOf = (card: ProjCard) => {
    if (card.done || card.readonly) return null;
    const ts = lastChange().get(card.id);
    const s = staleness(ts, historyNow());
    return s && ts ? { ...s, ts } : null;
  };
  // ── What this device has seen (`seen.ts`): per board, in localStorage; never synced ──
  const [seen, setSeen] = createSignal<SeenState | null>(null);
  createEffect(() => {
    const lv = liveBoard();
    setSeen(lv === null ? null : loadSeen(localStorage, lv.topic, new Date().toISOString()));
  });
  /** When each card last changed on another device: the changed dot's clock. */
  const othersChange = createMemo(() => lastChangeByOthers(historyEvents(), myId()));
  /** Whether `card` (the live board's) changed on another device since this device last opened it. */
  const changedSince = (card: ProjCard): boolean => {
    const s = seen();
    return s !== null && !card.readonly && isChanged(s, card.id, othersChange().get(card.id));
  };
  /** Mark live-board card `id` seen now (`markSeen`), dropping entries of cards no longer on the board.
   *  Built on what is stored, not this tab's copy: another tab's mark whose `storage` event hasn't
   *  arrived yet stays. */
  const markCardSeen = (id: string) => untrack(() => {
    const lv = liveBoard();
    const mine = seen();
    if (lv === null || mine === null) return;
    const s = readSeen(localStorage, lv.topic) ?? mine;
    const keep = new Set(board.cards.filter((c) => c.project === lv.slug).map((c) => c.id));
    const next = markSeen(s, id, new Date().toISOString(), othersChange().get(id), keep);
    saveSeen(localStorage, lv.topic, next);
    setSeen(next);
  });
  // Opening a card marks it seen, and so does closing it (what changed while it was open was seen too).
  let seenOpen: CardRef | null = null;
  createEffect(() => {
    const c = openCard();
    const lv = untrack(liveBoard);
    for (const r of [seenOpen, c]) if (r !== null && lv !== null && r.project === lv.slug) markCardSeen(r.id);
    seenOpen = c;
  });
  // The tab title: the board and how many of its cards wait in Review, e.g. "(3) riftpipe"; index.html's
  // title while the board has none.
  createEffect(() => {
    if (!board.loaded) return;
    document.title = tabTitle(board.title, noAccess() ? 0 : reviewCount(board.cards));
  });
  const titleOf = (id: string) => board.cards.find((c) => c.id === id)?.title ?? pastTitles().get(id) ?? id;
  const viewer = (): Viewer => ({ me: myId(), owner: authState().author });

  /** Whether the view filter (hidden boards, tags, search) leaves `card` on the board. */
  const shownByFilter = (card: ProjCard): boolean => {
    const f = viewFilter();
    return !(view().kind === "all" && f.hiddenBoards.includes(card.project)) && matchesTags(card.tags, f) && matchesBoardSearch(card, f.query);
  };
  const byPosition = (a: ProjCard, b: ProjCard) => a.position - b.position || a.project.localeCompare(b.project);
  const cardsIn = (col: string): ProjCard[] =>
    board.cards.filter((c) => c.column === col && c.rowProblem === undefined && shownByFilter(c)).sort(byPosition);
  /** The Unknown column's cards: those whose row doesn't place them on their board (`rowProblem`), as the
   *  view filter leaves them. A card naming a column its board lacks waits until the live board's columns
   *  have synced (until then they may be the defaults); one with no row.toml waits its grace (`trackRowGrace`). */
  const unknownCards = createMemo(() =>
    board.cards
      .filter((c) =>
        c.rowProblem !== undefined &&
        (c.rowProblem.kind !== "column-unknown" || columnsSynced()) &&
        (c.rowProblem.kind !== "row-missing" || rowMissingShown(rowMissingSince(), c.key, graceNow())) &&
        shownByFilter(c)
      )
      .sort(byPosition)
  );
  /** The columns the view filter leaves on the board, in board order. */
  const visibleColumns = createMemo(() => board.columns.filter((c) => !viewFilter().hiddenColumns.includes(c)));
  /** The cards the filters leave on the board, every shown column: what the board search's status counts. */
  const shownCount = createMemo(() => visibleColumns().reduce((n, col) => n + cardsIn(col).length, unknownCards().length));
  /** Whether the view filter wants or excludes any tag. */
  const tagFiltered = () => viewFilter().tags.length > 0 || viewFilter().noTags.length > 0;
  /** Every tag on the board's cards, memoized for the filter chrome below. */
  const boardTags = createMemo(() => allTags(board.cards));
  /** The tags the Tag select offers: every tag on the shown cards that isn't in the filter yet. */
  const tagChoices = createMemo(() =>
    boardTags().filter((t) => !viewFilter().tags.includes(t) && !viewFilter().noTags.includes(t))
  );
  /** Its "Cards without" choices: `ungroomed` first and always (groomed only), then the rest. */
  const withoutChoices = createMemo(() =>
    [UNGROOMED, ...tagChoices().filter((t) => t !== UNGROOMED)]
      .filter((t) => !viewFilter().tags.includes(t) && !viewFilter().noTags.includes(t))
  );
  /** The archive page is shown in place of the columns (it has its own search). */
  const archiveShown = () => archiveOpen() && view().kind === "board" && liveBoard() !== null && !noAccess();
  /** The decisions page is shown in place of the columns. */
  const decisionsShown = () => decisionsOpen() && view().kind === "board" && liveBoard() !== null && !noAccess();
  /** The board search is there whenever the columns show cards. */
  const boardSearchShown = () => liveBoard() !== null && !noAccess() && !archiveShown() && !decisionsShown();

  // Drop a card into a column: move it (and append to the bottom of that column).
  const moveToColumn = async (key: string, col: string) => {
    if (readOnly() || !columnsSynced()) return;
    const card = board.cards.find((c) => c.key === key);
    if (!card || card.readonly || (card.column === col && card.rowProblem === undefined)) return;
    if (!(board.colsOf[card.project] ?? []).includes(col)) {
      alert(`“${projectTitle(card.project)}” has no “${col}” column — the card stays in “${card.column}”.`);
      return;
    }
    const end = board.cards
      .filter((c) => c.project === card.project && c.column === col && c.rowProblem === undefined)
      .reduce((m, c) => Math.max(m, c.position), 0) + 1;
    await patchCard(card.project, card.id, { column: col, position: end });
  };
  /** Where "Restore to <column>" puts a card in the Unknown column: the column (and assignee) the Activity
   *  log last gave it (`lastKnownRow`), when that column is on its board and this device may write it. */
  const restoreTarget = (card: ProjCard): { column: string; assignee: string | null } | null => {
    if (card.rowProblem === undefined || card.readonly || readOnly() || !columnsSynced()) return null;
    const known = lastKnownRow(historyEvents(), card.id);
    return known !== null && (board.colsOf[card.project] ?? []).includes(known.column) ? known : null;
  };
  /** Restore a card in the Unknown column to `known` (`restoreTarget`): one row write with its column, its
   *  position at that column's bottom, done, and the assignee the log knows when the row has none. */
  const restoreCard = async (card: ProjCard, known: { column: string; assignee: string | null }) => {
    try {
      await editCard(card.project, card.id, { column: known.column, ...(card.assignee === null && known.assignee !== null ? { assignee: known.assignee } : {}) });
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  };
  /** Focus card `key`'s title (in `column`, when given), retrying while a reload paints it (up to ~3 s). */
  const focusCard = (key: string, column?: string, tries = 60) => {
    const inCol = column === undefined ? "" : `section.column[data-column="${CSS.escape(column)}"] `;
    // The user went on to type somewhere while the card repainted: leave the focus there.
    if (isTypingTarget(document.activeElement)) return;
    const el = document.querySelector<HTMLElement>(`${inCol}article.card[data-card-key="${CSS.escape(key)}"] .title-link`);
    if (el) {
      el.focus();
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
    } else if (tries > 0) setTimeout(() => focusCard(key, column, tries - 1), 50);
  };
  /** Run board shortcut `action` (`shortcuts.ts`); whether it did anything (then the key's default is prevented). */
  const runShortcut = (action: Exclude<ShortcutAction, "help">): boolean => {
    if (action === "new") {
      const col = readOnly() ? null : newCardColumn(board.columns, visibleColumns());
      const input = col === null ? null : document.querySelector<HTMLInputElement>(`section.column[data-column="${CSS.escape(col)}"] .add-card input[type=text]`);
      input?.focus();
      return input != null;
    }
    const current = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("article.card[data-card-key]")?.dataset.cardKey ?? null;
    if (action === "move-left" || action === "move-right") {
      const card = current === null ? undefined : board.cards.find((c) => c.key === current);
      if (!card || card.readonly || readOnly()) return false;
      const cols = (board.colsOf[card.project] ?? board.columns).filter((c) => !viewFilter().hiddenColumns.includes(c));
      const to = neighbourColumn(cols, card.column, action === "move-left" ? -1 : 1);
      if (to === null) return false;
      void moveToColumn(card.key, to).then(() => focusCard(card.key, to));
      return true;
    }
    const grid = [...document.querySelectorAll<HTMLElement>("main.columns section.column")]
      .map((s) => [...s.querySelectorAll<HTMLElement>("article.card[data-card-key]")].map((a) => a.dataset.cardKey ?? ""));
    const next = stepFocus(grid, current === null ? null : findPos(grid, current), action);
    if (next === null) return false;
    focusCard(grid[next.col][next.row]);
    return true;
  };
  const [archiving, setArchiving] = createSignal(false);
  /** "Archive done cards": every card in the Done column `col` of the live board, after a confirm. */
  const archiveDoneCards = async (col: string) => {
    const lv = liveBoard();
    if (lv === null || readOnly() || archiving()) return;
    const n = board.cards.filter((c) => c.column === col && c.project === lv.slug).length;
    if (n === 0) return;
    if (!confirm(`Archive the ${n === 1 ? "card" : `${n} cards`} in ${col}? ${n === 1 ? "It moves" : "They move"} to the board's archive on every device; Reopen there brings one back.`)) return;
    const o = open();
    if (o !== null && board.cards.some((c) => c.project === o.project && c.id === o.id && c.column === col)) showCard(null, true);
    setArchiving(true);
    try {
      await archiveDone(lv.slug);
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      setArchiving(false);
    }
    void refresh();
  };

  // ── Column edits (`columnEdit.ts`, written to board.md like the CLI writes it) ──
  /** Columns can be edited: the board view of a live board this device may write, not the archive page. */
  const canEditColumns = () => view().kind === "board" && columnsSynced() && board.liveColumns?.hasBoardMd === true
    && !readOnly() && !noAccess() && !archiveShown();
  /** Run column edit `op` on the live board; its error (a taken name, a column that still holds cards) is shown. */
  const editColumns = async (op: (slug: string) => Promise<unknown>) => {
    const lv = liveBoard();
    if (lv === null || !canEditColumns()) return;
    try {
      await op(lv.slug);
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
    void refresh();
  };
  /** "+ Add column": ask for a name; the column goes before Done. */
  const addColumnPrompt = () => {
    const name = prompt("New column name:");
    if (name === null || !name.trim()) return;
    void editColumns((slug) => addColumn(slug, name));
  };
  /** The column menu's "Rename…": ask for the new name; the column's cards follow. */
  const renameColumnPrompt = (col: string) => {
    const name = prompt(`Rename the column “${col}”:`, col);
    if (name === null || !name.trim() || name.trim() === col) return;
    void editColumns((slug) => renameColumn(slug, col, name));
  };
  /** Move column `col` to index `to` of the live board's columns. */
  const moveColumnTo = (col: string, to: number) => void editColumns((slug) => moveColumn(slug, col, to));
  /** The shown column next to `col` (`dir` -1 left, 1 right), or null at that end: Move left/right skip hidden ones. */
  const shownNeighbour = (col: string, dir: -1 | 1) => neighbourColumn(visibleColumns(), col, dir);
  /** The menu's Move left/right: `col` takes the place of its shown neighbour that way (past any hidden column). */
  const moveColumnPast = (col: string, dir: -1 | 1) => {
    const to = shownNeighbour(col, dir);
    if (to !== null) moveColumnTo(col, board.columns.indexOf(to));
  };
  /** Whether live-board column `col` holds no card (then its Remove is offered). */
  const columnEmpty = (col: string) => {
    const lv = liveBoard();
    return lv !== null && !board.cards.some((c) => c.project === lv.slug && c.column === col);
  };

  /** Another board's card (All view): open that board, then the card. */
  const openOtherCard = async (card: ProjCard) => {
    await switchBoard(card.project);
    // The switch was this click's history entry: the card joins it, so one Back returns to All.
    if (liveBoard()?.slug === card.project) showCard({ project: card.project, id: card.id }, true);
  };

  const renameCurrent = async () => {
    const lv = liveBoard();
    if (readOnly() || view().kind !== "board" || lv === null) return;
    const name = prompt("Rename this board:", board.title);
    if (!name || !name.trim()) return;
    try {
      const clean = await renameBoard(lv.slug, name);
      if (!wsMode) void updateBoards((l) => updateEntry(l, lv.slug, { name: clean }));
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
    void refresh();
  };

  /** A card's tile on the board: in its column, or in the Unknown column with why it is there. */
  const cardTile = (card: ProjCard) => (
    <article
      classList={{
        card: true,
        done: card.done,
        dragging: draggedId() === card.key,
        readonly: card.readonly,
      }}
      data-card-key={card.key}
      draggable={!readOnly() && !card.readonly}
      title={card.readonly ? `On “${projectTitle(card.project)}” — click to open that board` : undefined}
      onClick={() => { if (card.readonly) void openOtherCard(card); }}
      onDragStart={(e) => {
        setDraggedId(card.key);
        e.dataTransfer?.setData("text/plain", card.key);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      }}
      onDragEnd={() => {
        setDraggedId(null);
        setDragOverCol(null);
      }}
    >
      <Show when={view().kind === "all"}>
        <div class="card-project">
          <span class="project-tag" style={{ "--project-hue": String(projectHue(card.project)) }} title={card.project}>{projectTitle(card.project)}</span>
        </div>
      </Show>
      <Show when={changedSince(card)}>
        <span class="changed-dot" role="img" aria-label="Changed since you last opened it" title="Changed since you last opened it" />
      </Show>
      <span
        class="title title-link"
        role="button"
        tabIndex={0}
        onClick={() => { if (!card.readonly) showCard({ project: card.project, id: card.id }); }}
        onKeyDown={(e) => {
          if ((e.key === "Enter" || e.key === " ") && !card.readonly) {
            e.preventDefault();
            showCard({ project: card.project, id: card.id });
          }
        }}
      >
        {card.title}
      </span>
      <Show when={card.rowProblem}>
        {(problem) => (
          <div class="row-problem">
            <span class="row-problem-reason">{rowProblemText(problem())}</span>
            <Show when={restoreTarget(card)}>
              {(known) => (
                <button
                  type="button"
                  class="row-restore"
                  title={`The Activity log last had this card in “${known().column}”: put it back there`}
                  onClick={(e) => { e.stopPropagation(); void restoreCard(card, known()); }}
                >
                  Restore to {known().column}
                </button>
              )}
            </Show>
          </div>
        )}
      </Show>
      <Show when={isDoingColumn(card.column) ? card.worker : undefined}>
        {(w) => {
          const last = createMemo(() => lastActivity(w(), card.id, historyEvents()));
          return (
            <div class="card-worker" title={`${w().who} picked this up ${absoluteTime(w().startedAt)}; last wrote to it ${absoluteTime(last())}`}>
              <span class="worker-chip"><span class="visually-hidden">On it: </span>{w().who}</span>
              <span class="worker-age"><span class="visually-hidden">last wrote </span>{relativeTime(notAfter(last(), historyNow()), historyNow())}</span>
            </div>
          );
        }}
      </Show>
      <Show when={card.subtasks.total > 0 || staleOf(card)}>
        <div class="card-meta">
          <Show when={card.subtasks.total > 0}>
            <SubtaskProgressBar progress={card.subtasks} />
          </Show>
          <Show when={staleOf(card)}>
            {(s) => (
              <span
                classList={{ stale: true, very: s().very }}
                title={`No change for ${s().days} days (last: ${absoluteTime(s().ts)})`}
              >
                <span aria-hidden="true">{s().days}d</span>
                <span class="visually-hidden">no change for {s().days} days</span>
              </span>
            )}
          </Show>
        </div>
      </Show>
      <Show when={!card.readonly && card.project === liveBoard()?.slug ? openByTicket().get(card.id) : undefined}>
        {(list) => (
          <div class="card-decisions">
            <a
              class="decision-badge"
              href={decisionsUrl(list()[0].meta.id)}
              title={list().length === 1 ? `Open decision: ${list()[0].meta.title}` : `${list().length} open decisions`}
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                showDecisions(list()[0].meta.id);
              }}
            >
              Needs Decision{list().length > 1 ? ` (${list().length})` : ""}
            </a>
          </div>
        )}
      </Show>
      <Show when={card.tags.length > 0 || card.assignee !== null}>
        <div class="card-tags">
          <Show when={card.assignee}>
            {(a) => <span class="assignee-chip" title={`Assigned to ${a()}`}>@{a()}</span>}
          </Show>
          <For each={card.tags}>{(t) => <span classList={{ "tag-chip": true, ungroomed: t === UNGROOMED }}>#{t}</span>}</For>
        </div>
      </Show>
    </article>
  );

  /** The live board's direct link: its slug (a joiner's proposed label) and its ticket — the board's
   *  secret, put in a URL on purpose (the address bar never shows it). The app no longer offers it to
   *  copy; old copies of it still join without approval. */
  const ticketLink = () => boardInviteLink(location.href, liveBoard()?.slug ?? "", liveLink() ?? "");
  /** The Share dialog's link: the expiring invite (iroh), or this page's address (ws: the signaling room). */
  const shareDialogLink = (): string | null => {
    if (wsMode) return location.href;
    const invite = shareInvite();
    return invite.kind === "draft" || invite.kind === "active" ? invite.link : null;
  };

  return (
    <Show when={board.loaded} fallback={<div class="loading">loading…</div>}>
      <Show when={!storageSupported() || storageBroken()}>
        <div class="storage-warning">
          This browser can't store boards (OPFS unavailable — needs Safari/iOS
          18.4+, Chrome, Edge, or Firefox). You can look around, but edits
          won't be saved or synced.
        </div>
      </Show>
      <Show when={reloadBarReason()}>
        {(reason) => (
          <div class="reload-bar" role="status">
            <span>
              {reason() === "peer-newer"
                ? "A newer riftboard version is live — a connected peer uses a newer sync protocol."
                : "New version available."}
            </span>
            <button type="button" class="reload-bar-btn" onClick={() => window.location.reload()}>
              Reload
            </button>
          </div>
        )}
      </Show>
      <Show when={versionMismatch() && !isPeerNewer(versionMismatch()) ? versionMismatch() : null}>
        {(m) => (
          <div class="version-warning">
            <Show
              when={isPeerOlder(m())}
              fallback={
                <>
                  A connected peer runs a different riftpipe version
                  {m().theirs >= 0 ? ` (theirs v${m().theirs}, yours v${m().ours})` : ""} —
                  sync with it may be incomplete. Everyone should reload or update to
                  the same version.
                </>
              }
            >
              Another connected peer is on an older version
              {` (theirs v${m().theirs}, yours v${m().ours})`} — sync with it may be
              incomplete until that peer reloads or updates.
            </Show>
          </div>
        )}
      </Show>
      <header classList={{ topbar: true, "with-activity": showActivity() }}>
        <h1>{board.title}</h1>
        <Show when={!wsMode && projects().length > 0}>
          <select
            class="board-select"
            title="Board"
            onChange={(e) => {
              const val = e.currentTarget.value;
              if (val === "all") navigate({ kind: "all" });
              else void switchBoard(val.slice(2));
            }}
          >
            <Show when={liveBoard() === null}><option value="" selected disabled>Choose a board</option></Show>
            <For each={projects()}>
              {(pr) => <option value={`b:${pr.slug}`} selected={view().kind === "board" && project() === pr.slug}>{boardPickerLabel(pr)}</option>}
            </For>
            <Show when={liveBoard() !== null}>
              <option value="all" selected={view().kind === "all"}>All boards</option>
            </Show>
          </select>
        </Show>
        <Show when={mesh().state !== "idle"}>
          <span class={`mesh-status ${mesh().state}`} title="peer-to-peer connection">
            {meshLabel(mesh())}
          </span>
        </Show>
        <div class="topbar-actions">
          <Show when={view().kind === "board" && liveBoard() !== null && !readOnly()}>
            <button class="rename-board" title="Rename this board (every device sees the new name)" onClick={() => void renameCurrent()}>Rename</button>
          </Show>
          <Show when={view().kind === "board" && liveBoard() !== null && !noAccess()}>
            <a
              classList={{ "decisions-toggle": true, active: decisionsShown(), "has-open": openDecisionsCount() > 0 }}
              href={decisionsUrl(!decisionsShown())}
              title="Decisions & open questions"
              aria-current={decisionsShown() ? "page" : undefined}
              onClick={(e) => {
                e.preventDefault();
                showDecisions(!decisionsShown());
              }}
            >
              Decisions{openDecisionsCount() > 0 ? ` (${openDecisionsCount()})` : ""}
            </a>
          </Show>
          <Show when={liveBoard() !== null}>
            <button class="share-btn" title="Share this board: copy its invite link and set who can open it" onClick={openShare}>
              Share
            </button>
            <button
              ref={activityToggle}
              classList={{ "activity-toggle": true, active: showActivity() }}
              title={view().kind === "all" ? `History of “${liveName()}” (the open board)` : "Board history"}
              aria-expanded={showActivity()}
              aria-controls="activity-panel"
              onClick={() => setShowActivity((v) => !v)}
            >
              Activity
            </button>
          </Show>
          <Show when={quarantine().length > 0}>
            <button
              classList={{ "quarantine-toggle": true, active: showQuarantine() }}
              title="Files from an older version of this app, kept aside on this device (never synced)"
              aria-expanded={showQuarantine()}
              aria-controls="quarantine-panel"
              onClick={() => setShowQuarantine((v) => !v)}
            >
              Recovered files ({quarantine().length})
            </button>
          </Show>
          <Show when={!wsMode}>
            <Show when={newBoards()}>
              <button class="new-board" title="Start a fresh, empty board with its own invite link" onClick={() => setShowNewBoard(true)}>
                New board
              </button>
            </Show>
            <button class="add-board" title="Add a board someone shared with you (paste its invite link)" onClick={() => setAddBoardReq({ link: "", slug: "" })}>
              Add board
            </button>
          </Show>
          <button class="shortcuts-btn" aria-label="Keyboard shortcuts" aria-keyshortcuts="?" title="Keyboard shortcuts (?)" onClick={() => setShowHelp(true)}>?</button>
          <select class="theme-select" aria-label="Theme" title="Theme (this device only)"
            onChange={(e) => setTheme(parseThemeChoice(e.currentTarget.value))}>
            <option value="system" selected={theme() === "system"}>Theme: System</option>
            <For each={THEMES}>{(t) => <option value={t.id} selected={theme() === t.id}>{t.label}</option>}</For>
          </select>
        </div>
      </header>
      <Show when={showShare()}>
        <>
          <div class="share-backdrop" onClick={() => setShowShare(false)} />
          <div class="share-dialog" role="dialog" aria-label="Share">
            <h3>Share “{board.title}”</h3>
            <Show
              when={shareInvite().kind !== "error" || wsMode}
              fallback={<p class="auth-hint share-invite-error" role="alert">{(shareInvite() as { error: string }).error}</p>}
            >
              <div class="share-link">
                <input
                  class="share-link-input"
                  aria-label="Invite link"
                  readOnly
                  value={shareDialogLink() ?? ""}
                  placeholder={shareInvite().kind === "revoked" ? "Revoked — make a new invite link" : "Making an invite link…"}
                  onFocus={(e) => e.currentTarget.select()}
                  onCopy={onShareLinkCopy}
                />
                <Show
                  when={shareInvite().kind !== "revoked" || wsMode}
                  fallback={<button class="new-invite-btn" onClick={() => makeShareInvite()}>New invite link</button>}
                >
                  <button
                    class="copy-link-btn"
                    classList={{ copied: shareCopied() }}
                    disabled={shareDialogLink() === null}
                    onClick={() => wsMode ? void navigator.clipboard?.writeText(location.href) : copyShareInvite()}
                  >
                    {shareCopied() ? "Copied ✓" : COPY_INVITE_LINK}
                  </button>
                </Show>
              </div>
              <Show when={shareCopyError()}><p class="auth-hint share-copy-error" role="alert">{shareCopyError()}</p></Show>
            </Show>
            <Show when={!wsMode} fallback={<p class="auth-hint share-invite-hint">Send this link to share the board.</p>}>
              <p class="auth-hint share-invite-hint">{SHARE_INVITE_HINT}</p>
              <Show when={liveInvites().length > 0}>
                <div class="share-invites">
                  <h4>Active invite links</h4>
                  <ul>
                    <For each={liveInvites()}>
                      {(inv) => (
                        <li class="share-invite">
                          <span class="share-invite-what">{inviteOpensText(inv)}</span>
                          <span class="share-invite-who" title={`made by device ${inv.by}`}>{inviteMakerText(inv)}</span>
                          <span class="share-invite-left">{inviteTimeLeft(inv.expiresMs, inviteClock())}</span>
                          <Show when={inv.mayRevoke}>
                            <button class="invite-revoke-btn" title="Stop this invite link working: anyone who opens it is told it was revoked" onClick={() => void revokeShareInvite(inv)}>Revoke</button>
                          </Show>
                        </li>
                      )}
                    </For>
                  </ul>
                </div>
              </Show>
            </Show>
            <label class="share-access">
              General access
              <select
                class="access-select"
                disabled={!(authState().locked && authState().isAdmin)}
                onChange={async (e) => {
                  const select = e.currentTarget;
                  if (!(await setAccess(select.value as AccessMode))) select.value = authState().access;
                }}
              >
                <option value="restricted" selected={authState().access === "restricted"}>Restricted — only people you approve can open</option>
                <option value="viewer" selected={authState().access === "viewer"}>Anyone with the link — Viewer</option>
                <option value="editor" selected={authState().access === "editor"}>Anyone with the link — Editor</option>
              </select>
            </label>
            <Show when={authSyncing()}>
              <p class="auth-hint share-syncing" role="status">Syncing… {authSyncingHint()}.</p>
            </Show>
            <Show when={offerClaim()}>
              <Show when={authState().delegated}>
                <p class="auth-hint delegated-hint">Delegated to this device — claim to become the owner</p>
              </Show>
              <p class="auth-hint">Anyone with the link can edit. Claim the board to choose who can view or edit.</p>
              <button class="share-claim-btn" onClick={lock}>🔓 Claim board</button>
            </Show>
            <Show when={awaitingDelegation()}>
              <p class="auth-hint awaiting-delegation">Unclaimed · created on another device</p>
              <ClaimDelegationControls device={authState().device} onAccepted={refreshAuth} />
            </Show>
            <Show when={authState().locked && !authState().isAdmin}>
              <p class="auth-hint">Only the board's owner can change access.</p>
            </Show>
            <Show when={authState().locked && authState().isAdmin && authState().access === "restricted"}>
              <p class="auth-hint">People with the link see nothing until you approve them.</p>
            </Show>
            <Show when={!wsMode && (activeServerSummary() !== null || canManageServer())}>
              <div class="share-server">
                <h4>Board server</h4>
                <Show
                  when={activeServerSummary()}
                  fallback={
                    <Show
                      when={showServerForm()}
                      fallback={
                        <div class="server-empty">
                          <p class="auth-hint">Add an on-demand board server so teammates can catch up while you're offline.</p>
                          <button type="button" class="server-add-toggle" disabled={serverBusy()} onClick={openServerForm}>
                            {serverBusy() ? "Removing…" : "Add server…"}
                          </button>
                        </div>
                      }
                    >
                      <form class="server-add-form" onSubmit={(e) => void submitAddServer(e)}>
                        <label>
                          Wake URL
                          <input
                            type="url"
                            name="wakeUrl"
                            class="server-url-input"
                            placeholder="https://server.example.com/wake"
                            value={serverUrlInput()}
                            onInput={(e) => { setServerUrlInput(e.currentTarget.value); setServerError(""); }}
                            disabled={serverBusy()}
                            required
                          />
                        </label>
                        <label>
                          Admin token
                          <input
                            type="password"
                            name="adminToken"
                            class="server-token-input"
                            placeholder="Paste server ADMIN_TOKEN"
                            value={serverTokenInput()}
                            onInput={(e) => { setServerTokenInput(e.currentTarget.value); setServerError(""); }}
                            disabled={serverBusy()}
                            required
                          />
                        </label>
                        <p class="auth-hint">Saved in this browser only (never synced to the board).</p>
                        <div class="server-form-actions">
                          <button type="submit" class="server-add-submit" disabled={serverBusy()}>
                            {serverBusy() ? "Adding server…" : "Add server"}
                          </button>
                          <button type="button" class="server-add-cancel" disabled={serverBusy()} onClick={() => { setShowServerForm(false); setServerError(""); }}>
                            Cancel
                          </button>
                        </div>
                      </form>
                    </Show>
                  }
                >
                  {(srv) => (
                    <div class="server-configured">
                      <div class="server-summary">
                        <span class="server-host" title={srv().wakeUrl}>{serverDisplayHost(srv().wakeUrl)}</span>
                        <span class="server-status-badge" role="status">
                          {formatServerSynced(
                            serverStatus()?.lastServerSyncMs ?? authState().lastServerSyncMs,
                            serverClock(),
                            serverStatus()?.headCheck,
                          )}
                        </span>
                      </div>
                      <div class="server-actions">
                        <button type="button" class="server-refresh-btn" disabled={serverBusy()} onClick={() => void refreshServerStatus()}>
                          Check status
                        </button>
                        <Show when={canManageServer()}>
                          <button
                            type="button"
                            class="server-remove-btn"
                            title="Revoke the board server, rotate the board read key, and unenroll this board"
                            disabled={serverBusy()}
                            onClick={() => void handleRemoveServer()}
                          >
                            {serverBusy() ? "Removing…" : "Remove server"}
                          </button>
                        </Show>
                      </div>
                    </div>
                  )}
                </Show>
                <Show when={serverError()}><p class="auth-hint server-error" role="alert">{serverError()}</p></Show>
              </div>
            </Show>
            <button class="share-close" onClick={() => setShowShare(false)}>Done</button>
          </div>
        </>
      </Show>
      <Show when={showHelp()}>
        <ShortcutsHelp onClose={() => setShowHelp(false)} />
      </Show>
      <AddBoardOverlays createNewBoard={createNewBoard} addBoardFromLink={addBoardFromLink} openInviteLink={openInviteLink} switchBoard={switchBoard} />
      {/* Only once the live board is up: while another board connects, the requests are still the last board's. */}
      <Show when={liveReady() && inviteRequests().length > 0}>
        <div class="invite-requests" role="region" aria-label="Invite requests">
          <For each={inviteRequests()}>
            {(r) => (
              <div class="invite-request">
                <span>
                  <b class="invite-request-name">{r.name || "Someone"}</b> wants access · safety code <b class="safety">{r.safety}</b>
                </span>
                <button class="invite-approve-btn" disabled={answering().has(r.device)} onClick={() => void answerInvite(r.device, true)}>Approve</button>
                <button class="invite-deny-btn" disabled={answering().has(r.device)} onClick={() => void answerInvite(r.device, false)}>Deny</button>
              </div>
            )}
          </For>
          <p class="auth-hint">Approve only if their screen shows the same safety code.</p>
        </div>
      </Show>
      <Show when={inviteAsk()}>
        {(ask) => (
          <div class="invite-ask">
            <h2>
              <Show when={ask().slug} fallback="Asking to join a board">{(slug) => <>Asking to join <b>{slug()}</b></>}</Show>
            </h2>
            <Show
              when={inviteEndedText(askState())}
              fallback={
                <Show
                  when={askState().state === "approved"}
                  fallback={<>
                    <p class="invite-ask-code">
                      Safety code <b class="safety">{askState().state === "idle" ? "…" : (askState() as { safety: string }).safety}</b> — the owner sees the same code
                    </p>
                    <p class="invite-ask-wait" role="status">Waiting for the owner… the owner needs to have the board open to approve you.</p>
                    <Show when={askState().state === "waiting" && askSince() > 0 && inviteUnansweredText((askState() as { peers: number }).peers, askSince(), inviteClock())}>
                      {(hint) => <p class="invite-ask-unanswered" role="status">{hint()}</p>}
                    </Show>
                  </>}
                >
                  <p role="status">Approved — opening the board…</p>
                </Show>
              }
            >
              {(ended) => <>
                <p class="invite-ask-ended" role="alert">{ended()}</p>
                <OpenBoardLink label="Paste the invite link" add={addBoardFromLink} propose={proposedLabel} openInvite={openInviteLink} onAdded={(slug) => void switchBoard(slug)} />
              </>}
            </Show>
          </div>
        )}
      </Show>
      <Show when={inviteApproved()}>
        {(approved) => (
          <div class="invite-approved" role="status">
            <span>Approved by <b class="invite-approved-by">{approved().by || "the owner"}</b> — you're a member of this board now.</span>
            <button type="button" class="invite-approved-dismiss" aria-label="Dismiss" title="Dismiss" onClick={() => setInviteApproved(null)}>×</button>
          </div>
        )}
      </Show>
      <Show when={liveBoard() !== null}>
        <div classList={{ "auth-bar": true, "with-activity": showActivity() }}>
          <Show when={authSyncing()}>
            <span class="auth-status syncing" role="status">Syncing…</span>
            <span class="auth-hint syncing-hint">{authSyncingHint()}</span>
          </Show>
          <Show when={offerClaim()}>
            <button
              class="lock-btn"
              title="Become this board's owner — only you (and people you approve) can read or edit"
              onClick={lock}
            >
              🔓 Claim board (you become the owner)
            </button>
            <Show when={canPasskey()}>
              <button class="passkey-claim-btn" title="Claim this board and register a passkey (Face ID / Touch ID / security key) — your other devices can then join with it, no approval needed" onClick={claimPasskey}>🔑 Claim with passkey</button>
            </Show>
            <Show when={authState().delegated}>
              <span class="auth-hint delegated-hint">Delegated to this device — claim to become the owner</span>
            </Show>
            <span class="auth-hint">anyone with the link can edit until you claim it</span>
          </Show>
          <Show when={awaitingDelegation()}>
            <span class="auth-hint awaiting-delegation">Unclaimed · created on another device</span>
            <ClaimDelegationControls device={authState().device} onAccepted={refreshAuth} />
          </Show>
          <Show when={authState().locked && authState().isAdmin && authState().canRead}>
            <span class="auth-status owner">{authState().isAuthor ? "🔒 You own this board" : "🔒 Your device · board admin"}</span>
            <span class="auth-hint access-hint">{accessLabel(authState().access)}</span>
            <Show when={authState().passkeys > 0} fallback={<Show when={canPasskey()}><button class="passkey-add-btn" title="Register a passkey so your other devices can join with it" onClick={claimPasskey}>🔑 Add passkey</button></Show>}>
              <span class="auth-hint passkey-on">🔑 passkey on — your other devices can join with it</span>
            </Show>
            <Show when={authState().inboxOverflow}>
              <span class="inbox-overflow-warning" role="alert">
                ⚠ Request inbox overflowed — 32-bit safety codes are disabled. Verify and paste the full 64-character device ID to approve.
              </span>
            </Show>
            <Show
              when={pending().length > 0}
              fallback={<span class="auth-hint">no access requests — people who ask will show up here</span>}
            >
              <span class="auth-hint">access requests:</span>
              <For each={pending()}>
                {(req) => (
                  <span class="req">
                    <Show
                      when={authState().inboxOverflow}
                      fallback={
                        <>
                          <span class="req-id" title={`device ${req.device}\nsafety code ${req.safety}`}>
                            {req.name || "someone"} · {req.device.slice(0, 8)}… · {req.safety}
                          </span>
                          <button class="approve-btn" onClick={() => approve(req.device)}>Approve</button>
                        </>
                      }
                    >
                      <span class="req-id req-id-overflow" title={`full device id ${req.device}`}>
                        {req.name || "someone"} · <code class="req-full-device">{req.device}</code>
                      </span>
                      <button
                        class="approve-btn"
                        disabled
                        title="Disabled while inbox overflowed — verify and paste the full device ID below"
                      >
                        Approve
                      </button>
                    </Show>
                  </span>
                )}
              </For>
              <Show when={authState().inboxOverflow}>
                <form class="overflow-approve-form" onSubmit={(e) => void approveOverflow(e)}>
                  <input
                    type="text"
                    class="overflow-device-input"
                    aria-label="Full 64-character device ID to approve"
                    placeholder="Paste full 64-hex device ID to approve"
                    value={overflowApproveId()}
                    onInput={(e) => setOverflowApproveId(e.currentTarget.value)}
                  />
                  <button
                    type="submit"
                    class="overflow-approve-btn"
                    disabled={findMatchingOverflowRequest(pending(), overflowApproveId()) === null}
                  >
                    Approve full ID
                  </button>
                </form>
              </Show>
            </Show>
            <Show when={members().some((m) => !m.me)}>
              <span class="auth-hint">members:</span>
              <Show when={mesh().state !== "connected" || mesh().peers === 0}>
                <span class="auth-hint">not connected — sync before removing a device: its card edits this device hasn't received yet get undone too</span>
              </Show>
              <For each={members().filter((m) => !m.me)}>
                {(m) => (
                  <span class="member">
                    <span class="req-id" title={`device ${m.device}`}>{m.device.slice(0, 8)}… · {m.role}</span>
                    <Show when={!m.founder}>
                      <button class="revoke-btn" title="Remove this device as a member. After revocation and key rotation, it cannot read new Restricted content. With the link it can still read as a Viewer or read and write as an Editor. Its card-text edits that this browser hasn't received yet may be undone, so sync first." disabled={removing().has(m.device)} onClick={() => revoke(m.device)}>Remove</button>
                    </Show>
                  </span>
                )}
              </For>
            </Show>
          </Show>
          <Show when={authState().locked && authState().authorized && !authState().isAdmin && authState().canRead}>
            <span class="auth-status editor">🔒 Claimed · you can edit</span>
          </Show>
          <Show when={authState().locked && authState().authorized && !authState().canRead}>
            <span class="auth-status pending-key">🔒 Claimed · approved — waiting for the board key</span>
          </Show>
          <Show when={authState().locked && !authState().authorized && authState().access === "restricted"}>
            <span class="auth-status no-access">🔒 Claimed · no access</span>
            <AskOrWaiting />
            <Show when={canPasskey() && authState().passkeyHere}>
              <button class="passkey-link-btn" title="This is my board — join with my passkey (no approval needed)" onClick={linkPasskey}>🔑 Link with my passkey</button>
            </Show>
          </Show>
          <Show when={authState().locked && !authState().authorized && authState().access === "viewer"}>
            <span class="auth-status view-only">👁 View only · anyone with the link can view</span>
            <AskOrWaiting />
            <Show when={canPasskey() && authState().passkeyHere}>
              <button class="passkey-link-btn" title="This is my board — join with my passkey (no approval needed)" onClick={linkPasskey}>🔑 Link with my passkey</button>
            </Show>
          </Show>
          <Show when={authState().locked && !authState().authorized && authState().access === "editor"}>
            <span class="auth-status link-editor">🔗 Anyone with the link can edit</span>
          </Show>
          <Show when={passkeyMsg()}><span class="auth-hint passkey-msg">{passkeyMsg()}</span></Show>
          <Show when={authError()}><span class="auth-hint" role="alert">{authError()}</span></Show>
          <span class="device-id" title="this browser's device id">
            id: {authState().device.slice(0, 10)}…
          </span>
        </div>
      </Show>
      <Show when={board.leftovers.length > 0}>
        <div class="leftovers">
          <For each={board.leftovers}>
            {(l) => (
              <div class="leftover">
                <span>
                  Deleted card <code>{l.id}</code> left files behind (someone edited them while it was
                  being deleted)<Show when={view().kind === "all"}> in {projectTitle(l.project)}</Show>.
                </span>
                <Show when={!readOnly()}>
                  <button
                    class="leftover-clean"
                    type="button"
                    onClick={() => void (async () => {
                      if (!confirm(`Remove the leftover files of deleted card ${l.id}? This syncs to everyone.`)) return;
                      await cleanLeftovers(l.project, l.id);
                      void refresh();
                    })()}
                  >
                    Remove leftovers
                  </button>
                </Show>
              </div>
            )}
          </For>
        </div>
      </Show>
      <Show when={showQuarantine() && quarantine().length > 0}>
        <div class="quarantine" id="quarantine-panel">
          <p class="quarantine-intro">
            These files are from an older version of this app, kept aside on this device only. They may
            belong to another board — restoring puts them back in the shared tree (it leaves this list)
            and syncs them to everyone here.
          </p>
          <ul class="quarantine-list">
            <For each={quarantine()}>
              {(p) => (
                <li class="quarantine-item">
                  <code>{p}</code>
                  <Show when={!readOnly()}>
                    <button type="button" class="quarantine-restore" onClick={() => void restoreFiles([p])}>Restore here</button>
                  </Show>
                </li>
              )}
            </For>
          </ul>
          <Show when={!readOnly()}>
            <button type="button" class="quarantine-restore-all" onClick={() => void restoreFiles(quarantine())}>Restore all</button>
          </Show>
        </div>
      </Show>
      {/* Outside the panel: a restore can empty `quarantine()` (nothing left to show there), but
          the result of that restore should still be readable. */}
      <Show when={quarantineMsg()}><p class="quarantine-msg">{quarantineMsg()}</p></Show>
      <Show when={noAccess()}>
        <p class="no-access-note">This board is restricted — its cards are hidden until the owner approves this device.</p>
      </Show>
      <Show when={waitingForColumns()}>
        <p class="board-columns-syncing" role="status">{recoveryHeldTopic() === waitingForColumns()
          ? "Waiting for this board’s text recovery to finish…"
          : columnSyncWarningTopic() === waitingForColumns()
            ? "Connect to the board’s host to add cards"
            : "Waiting for this board’s columns to sync…"}</p>
      </Show>
      <Show when={boardLinkNotice()}>
        {(notice) => (
          <div class="missing-board">
            <div class="missing-board-body">
              <span role="status">{boardLinkNoticeText(notice())}</span>
              <Show when={notice().kind === "missing"}>
                <OpenBoardLink label="Paste the invite link" add={addBoardFromLink} propose={proposedLabel} openInvite={openInviteLink} onAdded={(slug) => void switchBoard(slug)} />
              </Show>
            </div>
            <button type="button" class="missing-board-dismiss" aria-label="Dismiss" title="Dismiss" onClick={() => setBoardLinkNotice(null)}>×</button>
          </div>
        )}
      </Show>
      {/* A missing-board notice holds the paste-invite box: the first-board page doesn't repeat it (a
          join-only site's page is nothing but that box). */}
      <Show when={needFirstBoard() && (newBoards() || boardLinkNotice()?.kind !== "missing")}>
        <div class="first-board">
          <Show
            when={newBoards()}
            fallback={<>
              <h2>Open a board link</h2>
              <p>This site opens boards shared with you. Paste the invite link someone sent you.</p>
            </>}
          >
            <h2>Name your first board</h2>
            <p>A board this browser hosts, with its own invite link. Boards shared with you open from their invite link.</p>
            <NewBoardForm submit={createNewBoard} />
          </Show>
          <Show when={boardLinkNotice()?.kind !== "missing"}>
            <OpenBoardLink label="Open a board link" add={addBoardFromLink} propose={proposedLabel} openInvite={openInviteLink} onAdded={(slug) => void switchBoard(slug)} />
          </Show>
        </div>
      </Show>
      <Show when={startError()}><p class="start-error">{startError()}</p></Show>
      <Show when={view().kind === "all" && projects().length > 1}>
        <div class="project-filter">
          <For each={projects()}>
            {(pr) => (
              <label class="project-filter-item">
                <input
                  type="checkbox"
                  checked={!viewFilter().hiddenBoards.includes(pr.slug)}
                  onChange={(e) => updateFilter(withBoardHidden(viewFilter(), pr.slug, !e.currentTarget.checked))}
                />
                <span class="project-tag" style={{ "--project-hue": String(projectHue(pr.slug)) }}>{pr.title}</span>
              </label>
            )}
          </For>
        </div>
      </Show>
      <Show when={boardSearchShown() || (liveBoard() !== null && (boardTags().length > 0 || tagFiltered()))}>
        <div class="filter-bar">
          <Show when={boardSearchShown()}>
            <div class="board-search-box" role="search">
              <input
                ref={boardSearchInput}
                class="board-search"
                type="search"
                placeholder="Search cards"
                aria-label="Search cards by title, description or tag"
                aria-keyshortcuts="/"
                title="Search cards by title, description or tag (press / to focus, Esc to clear)"
                value={boardQuery()}
                onInput={(e) => updateFilter({ ...viewFilter(), query: e.currentTarget.value }, true)}
                onKeyDown={(e) => {
                  if (e.key !== "Escape") return;
                  if (boardQuery() === "") return void e.currentTarget.blur();
                  e.preventDefault();
                  e.stopPropagation();
                  updateFilter({ ...viewFilter(), query: "" });
                }}
              />
              <kbd class="board-search-key" aria-hidden="true">/</kbd>
            </div>
          </Show>
          <Show when={boardTags().length > 0 || tagFiltered()}>
            <label>Tag{" "}
              <select
                class="tag-filter"
                aria-label="Add a tag filter"
                value=""
                onChange={(e) => {
                  const choice = tagChoice(e.currentTarget.value);
                  e.currentTarget.value = "";
                  if (choice !== null) updateFilter(withTag(viewFilter(), choice.tag, choice.mode));
                }}
              >
                <option value="">add…</option>
                <optgroup label="Cards with">
                  <For each={tagChoices()}>{(t) => <option value={t}>#{t}</option>}</For>
                </optgroup>
                <optgroup label="Cards without">
                  <For each={withoutChoices()}>
                    {(t) => <option value={`!${t}`}>{t === UNGROOMED ? `groomed only (no #${UNGROOMED})` : `not #${t}`}</option>}
                  </For>
                </optgroup>
              </select>
            </label>
            <For each={["with", "without"] as const}>
              {(mode) => {
                const without = mode === "without";
                return (
                  <For each={without ? viewFilter().noTags : viewFilter().tags}>
                    {(t) => (
                      <button
                        type="button"
                        class={without ? "filter-chip without" : "filter-chip"}
                        data-filter={`${without ? "notag" : "tag"}:${t}`}
                        aria-label={`Drop the filter: ${mode} #${t}`}
                        title={`Showing cards ${mode} #${t}: click to drop this filter`}
                        onClick={() => updateFilter(withTag(viewFilter(), t, null))}
                      >
                        {without ? "not " : ""}#{t} <span aria-hidden="true">×</span>
                      </button>
                    )}
                  </For>
                );
              }}
            </For>
          </Show>
          <Show when={boardSearchShown() && board.columns.length > 0}>
            <details class="column-filter" onKeyDown={menuKeyDown} onFocusOut={menuFocusOut}>
              <summary>{columnFilterLabel(board.columns, viewFilter())}</summary>
              <div class="column-filter-list" tabIndex={-1}>
                <For each={board.columns}>
                  {(c) => (
                    <label class="column-filter-item">
                      <input
                        type="checkbox"
                        data-column={c}
                        checked={!viewFilter().hiddenColumns.includes(c)}
                        onChange={(e) => updateFilter(withColumnHidden(viewFilter(), c, !e.currentTarget.checked))}
                      />
                      {c}
                    </label>
                  )}
                </For>
              </div>
            </details>
          </Show>
          <span classList={{ "board-search-status": true, nomatch: shownCount() === 0 }} role="status">
            {boardSearchShown() ? boardFilterStatus(shownCount(), boardQuery(), viewFilter()) : ""}
          </span>
          <Show when={boardSearchShown() && shownCount() === 0 && boardQuery().trim() !== ""}>
            <button
              type="button"
              class="board-search-clear"
              onClick={() => { updateFilter({ ...viewFilter(), query: "" }); boardSearchInput?.focus(); }}
            >
              Clear search
            </button>
          </Show>
          <Show when={isFilterActive(viewFilter())}>
            <button type="button" class="clear-filters" onClick={() => updateFilter(NO_FILTER)}>
              Clear filters
            </button>
          </Show>
        </div>
      </Show>
      <Switch
        fallback={
      <main classList={{ columns: true, "with-activity": showActivity() }}>
        <Show when={!noAccess() && unknownCards().length > 0}>
          <section class="column unknown-column" aria-labelledby="unknown-column-title" aria-describedby="unknown-column-note">
            <div class="column-head">
              <h2 class="column-title" id="unknown-column-title">{UNKNOWN_COLUMN}</h2>
            </div>
            <p class="unknown-column-note" id="unknown-column-note">
              {readOnly() ? "These cards' rows are broken." : "These cards' rows are broken. Drag one to a column to fix it."}
            </p>
            <div class="cards">
              <For each={unknownCards()}>{(card) => cardTile(card)}</For>
            </div>
          </section>
        </Show>
        <For each={visibleColumns()}>
          {(col) => (
            <section
              classList={{ column: true, "drag-over": dragOverCol() === col }}
              data-column={col}
              onDragOver={(e) => {
                e.preventDefault(); // allow drop
                setDragOverCol(col);
              }}
              onDragLeave={(e) => {
                // Only clear when truly leaving the column, not entering a child.
                if (!e.currentTarget.contains(e.relatedTarget as Node)) {
                  setDragOverCol((c) => (c === col ? null : c));
                }
              }}
              onDrop={(e) => {
                e.preventDefault();
                const movedCol = draggedCol();
                if (movedCol !== null) {
                  // A column's title dropped here: it takes this column's place.
                  setDraggedCol(null);
                  setDragOverCol(null);
                  if (movedCol !== col) moveColumnTo(movedCol, board.columns.indexOf(col));
                  return;
                }
                if (readOnly() || !columnsSynced()) return;
                const key = e.dataTransfer?.getData("text/plain") || draggedId();
                setDragOverCol(null);
                setDraggedId(null);
                if (key) moveToColumn(key, col);
              }}
            >
              <div class="column-head">
                <h2
                  class="column-title"
                  draggable={canEditColumns()}
                  title={canEditColumns() ? "Drag onto another column to move this one there" : undefined}
                  onDragStart={(e) => {
                    if (!canEditColumns()) return;
                    e.stopPropagation();
                    setDraggedCol(col);
                    e.dataTransfer?.setData(COLUMN_DRAG_TYPE, col);
                    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
                  }}
                  onDragEnd={() => {
                    setDraggedCol(null);
                    setDragOverCol(null);
                  }}
                >
                  {col}
                </h2>
                <Show when={canEditColumns()}>
                  <details class="column-menu" onKeyDown={menuKeyDown} onFocusOut={menuFocusOut}>
                    <summary class="column-menu-btn" aria-label={`Column “${col}”: rename, move or remove`} title="Column actions">⋯</summary>
                    <div class="column-menu-list" tabIndex={-1}>
                      <button type="button" class="column-rename" onClick={(e) => { closeDetails(e); renameColumnPrompt(col); }}>
                        Rename…
                      </button>
                      <button
                        type="button"
                        class="column-left"
                        disabled={shownNeighbour(col, -1) === null}
                        onClick={(e) => { closeDetails(e); moveColumnPast(col, -1); }}
                      >
                        Move left
                      </button>
                      <button
                        type="button"
                        class="column-right"
                        disabled={shownNeighbour(col, 1) === null}
                        onClick={(e) => { closeDetails(e); moveColumnPast(col, 1); }}
                      >
                        Move right
                      </button>
                      <button
                        type="button"
                        class="column-remove"
                        disabled={!columnEmpty(col) || board.columns.length <= 1}
                        title={columnEmpty(col) ? undefined : "Only an empty column can be removed: move or archive its cards first"}
                        onClick={(e) => { closeDetails(e); void editColumns((slug) => removeColumn(slug, col)); }}
                      >
                        Remove
                      </button>
                    </div>
                  </details>
                </Show>
              </div>
              <Show when={view().kind === "board" && liveBoard() !== null && !noAccess() && isDoneColumn(board.columns, col)}>
                <div class="archive-bar">
                  <Show when={!readOnly() && board.cards.some((c) => c.column === col)}>
                    <button
                      type="button"
                      class="archive-done"
                      disabled={archiving()}
                      title="Move every card in this column to the board's archive (Reopen there brings one back)"
                      onClick={() => void archiveDoneCards(col)}
                    >
                      Archive done cards
                    </button>
                  </Show>
                  <Show when={board.archived > 0}>
                    <a
                      class="archive-link"
                      href={archiveUrl(true)}
                      onClick={(e) => { e.preventDefault(); showArchive(true); }}
                    >
                      Archive ({board.archived})
                    </a>
                  </Show>
                </div>
              </Show>
              <div class="cards">
                <For each={noAccess() ? [] : cardsIn(col)}>
                  {(card) => cardTile(card)}
                </For>
              </div>
              <Show when={!readOnly() && columnsSynced() && (board.colsOf[liveBoard()?.slug ?? ""] ?? []).includes(col)}>
                <AddCard
                  col={col}
                  project={view().kind === "all" ? null : project()}
                  choices={() => projects().filter((pr) => pr.slug === liveBoard()?.slug && (board.colsOf[pr.slug] ?? []).includes(col))}
                />
              </Show>
            </section>
          )}
        </For>
        <Show when={canEditColumns()}>
          <div class="add-column">
            <button type="button" class="add-column-btn" onClick={() => addColumnPrompt()}>
              + Add column
            </button>
          </div>
        </Show>
      </main>
        }
      >
        <Match when={archiveShown()}>
          <ArchivePage
            project={liveBoard()?.slug ?? ""}
            readOnly={readOnly}
            withActivity={showActivity}
            onBack={() => showArchive(false)}
            onChanged={() => void refresh()}
            onOpen={(id) => showCard({ project: liveBoard()?.slug ?? "", id })}
            cardHref={(id) => location.pathname + cardSearch(location.search, { project: liveBoard()?.slug ?? "", id }) + keptHash()}
          />
        </Match>
        <Match when={decisionsShown()}>
          <DecisionsPage
            project={liveBoard()?.slug ?? ""}
            decisions={decisions}
            loaded={decisionsLoaded}
            cards={() => board.cards.filter((c) => c.project === liveBoard()?.slug)}
            readOnly={readOnly}
            withActivity={showActivity}
            author={() => savedDeviceName().trim() || "web"}
            focusedId={decisionsFocusId}
            links={{
              repo: board.repoOf[liveBoard()?.slug ?? ""] ?? null,
              cardHref: (id) => location.pathname + cardSearch(location.search, { project: liveBoard()?.slug ?? "", id }) + keptHash(),
              openCard: (id) => showCard({ project: liveBoard()?.slug ?? "", id }),
            }}
            onBack={() => showDecisions(false)}
            onChanged={() => { void refreshDecisions(); void refresh(); }}
            onOpenCard={(id) => showCard({ project: liveBoard()?.slug ?? "", id })}
            cardHref={(id) => location.pathname + cardSearch(location.search, { project: liveBoard()?.slug ?? "", id }) + keptHash()}
          />
        </Match>
      </Switch>
      <Show when={showActivity()}>
        <ActivityPanel
          viewer={viewer}
          titleOf={titleOf}
          view={view}
          heading={view().kind === "all" ? `Activity — ${liveName()}` : "Activity"}
          projectTitle={projectTitle}
          onOpenCard={(p, id) => showCard({ project: p, id })}
          onClose={closeActivity}
        />
      </Show>
      {/* Keyed: each CardDetail belongs to one card for its whole life, so a save still in flight
          when it closes (or another card opens) lands in its own card, never in the next one. */}
      <Show when={openCard()} keyed>
        {(c) => <CardDetail
          project={c.project}
          id={c.id}
          onClose={() => showCard(null)}
          refreshSignal={() => detailTick()}
          viewer={viewer}
          titleOf={titleOf}
          readOnly={readOnly}
          onReopened={() => void refresh()}
          links={{
            repo: board.repoOf[c.project] ?? null,
            cardHref: (id) => location.pathname + cardSearch(location.search, { project: c.project, id }) + keptHash(),
            openCard: (id) => showCard({ project: c.project, id }),
          }}
          shareLink={wsMode ? undefined : () => cardInviteLink(c.project, c.id, titleOf(c.id))}
          assigneeChoices={() => assigneeChoices(projects().map((p) => p.title))}
          decisions={() => (c.project === liveBoard()?.slug ? decisionsForTicket(decisions(), c.id) : [])}
          onOpenDecision={(dcId) => showDecisions(dcId)}
          decisionHref={(dcId) => decisionsUrl(dcId)}
        />}
      </Show>
    </Show>
  );
}

function AddCard(props: { col: string; project: string | null; choices: () => ProjectInfo[] }) {
  const [text, setText] = createSignal("");
  const [error, setError] = createSignal("");
  const [pick, setPick] = createSignal(""); // "" = not chosen yet; else "p:<slug>"
  // A picked project that no longer has this column (its board.md changed) is un-picked.
  createEffect(() => {
    const p = pick();
    if (p && !props.choices().some((c) => `p:${c.slug}` === p)) setPick("");
  });
  /** The chosen project: the view's, the picked one, or the only one that has this column. */
  const target = (): string | null => {
    if (props.project !== null) return props.project;
    if (pick()) return pick().slice(2);
    const c = props.choices();
    return c.length === 1 ? c[0].slug : null;
  };

  const submit = async (e: Event) => {
    e.preventDefault();
    const title = text().trim();
    const t = target();
    if (!title || t === null) return; // All view: the required <select> blocks this anyway
    // The new card arrives via the reload its files' changes start. The box clears now, not once
    // addCard resolves: the card shows as soon as its card.md is reread, before addCard writes
    // row.toml and logs the event, and a title typed in that time mustn't be wiped. On a failure
    // the title comes back, unless something new was typed.
    setText("");
    setError("");
    try {
      await measured("add:total", () => addCard(t, props.col, title));
    } catch (err) {
      if (text() === "") setText(title);
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <form class="add-card" onSubmit={submit}>
      <Show when={props.project === null}>
        <select class="add-card-project" aria-label="Board for the new card" required value={target() ? `p:${target()}` : ""} onChange={(e) => setPick(e.currentTarget.value)}>
          <option value="" disabled>Project…</option>
          <For each={props.choices()}>{(pr) => <option value={`p:${pr.slug}`}>{pr.title}</option>}</For>
        </select>
      </Show>
      <input
        type="text"
        placeholder="Add a card…"
        value={text()}
        onInput={(e) => setText(e.currentTarget.value)}
      />
      <button type="submit">+</button>
      <Show when={error()}><p class="form-error" role="alert">{error()}</p></Show>
    </form>
  );
}
