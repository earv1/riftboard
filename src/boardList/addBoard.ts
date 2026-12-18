// The Add-board dialog's request/result types and its local UI state (never synced): a pending
// request to add a board by link, the New-board dialog's open flag, and the pure label-proposal
// helper. createNewBoard/adoptLink/addBoardFromLink — the board-bootstrap orchestration that uses
// this state — stay in App.tsx, which is the only place these signals are ever set from outside
// this folder.
import { createSignal } from "solid-js";
import { linkTopic } from "../api.ts";
import { secretKV } from "../fs.ts";
import { freeSlug, loadList, proposedSlug } from "./boardList.ts";

/** A request to the Add-board dialog: a link and a label to start from; `resolve` (startup: a
 *  route-bound invite) gets the added slug, or null when the dialog is abandoned. `approved`: the link is
 *  the board's ticket an owner's approval sent (the board's secret, which this device's user never had), so
 *  the dialog never shows it. */
export type AddBoardRequest = {
  link: string;
  slug: string;
  error?: string;
  resolve?: (slug: string | null) => void;
  isCurrent?: () => boolean;
  approved?: boolean;
};

export type AddBoardResult = { error: string; known?: string } | null;

export const [addBoardReq, setAddBoardReq] = createSignal<AddBoardRequest | null>(null);
export const [savingBoardRequest, setSavingBoardRequest] = createSignal<AddBoardRequest | null>(null);

/** Dismiss the Add-board dialog if `req` is still showing, resolving its promise (if route-bound)
 *  with the added slug, or null when abandoned. */
export const dismissAddBoard = (req: AddBoardRequest, slug: string | null = null): boolean => {
  if (addBoardReq() !== req) return false;
  setAddBoardReq(null);
  req.resolve?.(slug);
  return true;
};

export const cancelAddBoard = (req: AddBoardRequest): boolean => savingBoardRequest() !== req && dismissAddBoard(req);

/** The New-board dialog's open flag. */
export const [showNewBoard, setShowNewBoard] = createSignal(false);

/** The label a link proposes on this list (its `?b=`, else `board-<topic>`), made free. */
export const proposedLabel = async (link: string): Promise<string> => {
  const ticket = link.slice(link.lastIndexOf("#") + 1).trim();
  const topic = ticket ? await linkTopic(ticket) : null;
  if (topic === null) return "";
  let search = "";
  try { search = new URL(link).search; } catch { /* a bare ticket */ }
  return freeSlug(loadList(secretKV()), proposedSlug(search, topic));
};
