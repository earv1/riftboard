import { Show } from "solid-js";
import { addBoardReq, cancelAddBoard, dismissAddBoard, proposedLabel, savingBoardRequest, setShowNewBoard, setSavingBoardRequest, showNewBoard, type AddBoardResult } from "./addBoard.ts";
import { AddBoardDialog } from "./AddBoardDialog.tsx";
import { NewBoardForm } from "./NewBoardForm.tsx";

/** App.tsx's New-board and Add-board modal dialogs. `createNewBoard`, `addBoardFromLink` and
 *  `switchBoard` are App.tsx's board-bootstrap orchestration; `openInviteLink` is its invite-link
 *  handling. Everything else here (the dialogs' open state, the pending request) is local to this
 *  folder. */
export function AddBoardOverlays(props: {
  createNewBoard: (name: string) => Promise<string | null>;
  addBoardFromLink: (link: string, slug: string, isCurrent?: () => boolean) => Promise<AddBoardResult>;
  openInviteLink: (link: string) => boolean;
  switchBoard: (slug: string) => Promise<void>;
}) {
  return (
    <>
      <Show when={showNewBoard()}>
        <>
          <div class="new-board-backdrop" onClick={() => setShowNewBoard(false)} />
          <div class="new-board-dialog" role="dialog" aria-label="New board">
            <h3>New board</h3>
            <p class="auth-hint">A fresh, empty board this browser hosts, with its own invite link. Your other boards stay on the list.</p>
            <NewBoardForm submit={props.createNewBoard} onDone={() => setShowNewBoard(false)} />
            <button type="button" class="new-board-cancel" onClick={() => setShowNewBoard(false)}>Cancel</button>
          </div>
        </>
      </Show>
      <Show when={addBoardReq()} keyed>
        {(req) => {
          const isCurrent = () => addBoardReq() === req && req.isCurrent?.() !== false;
          return (
            <AddBoardDialog
              request={req}
              isCurrent={isCurrent}
              saving={savingBoardRequest() === req}
              add={async (link, slug) => {
                setSavingBoardRequest(req);
                try {
                  return await props.addBoardFromLink(link, slug, isCurrent);
                } finally {
                  if (savingBoardRequest() === req) setSavingBoardRequest(null);
                }
              }}
              propose={proposedLabel}
              openInvite={(link) => {
                if (!props.openInviteLink(link)) return false;
                cancelAddBoard(req);
                return true;
              }}
              onAdded={(slug) => {
                if (dismissAddBoard(req, slug) && !req.resolve) void props.switchBoard(slug);
              }}
              onSwitch={(slug) => {
                const current = isCurrent();
                if (cancelAddBoard(req) && current) void props.switchBoard(slug);
              }}
              onCancel={() => cancelAddBoard(req)}
            />
          );
        }}
      </Show>
    </>
  );
}
