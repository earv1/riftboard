import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import type { AddBoardResult, AddBoardRequest } from "./addBoard.ts";

/** The Add-board dialog: a link and this device's label for it (proposed from the link). */
export function AddBoardDialog(props: {
  request: AddBoardRequest;
  isCurrent: () => boolean;
  saving: boolean;
  add: (link: string, slug: string) => Promise<AddBoardResult>;
  propose: (link: string) => Promise<string>;
  /** Open `link` when it's an expiring invite (a route of its own, not a list entry); false when it isn't one. */
  openInvite: (link: string) => boolean;
  onAdded: (slug: string) => void;
  onSwitch: (slug: string) => void;
  onCancel: () => void;
}) {
  const routeBound = props.request.resolve !== undefined;
  const [link, setLink] = createSignal(props.request.link);
  const [slug, setSlug] = createSignal(props.request.slug);
  const [error, setError] = createSignal(props.request.error ?? "");
  const [known, setKnown] = createSignal<string | null>(null);
  const [saveStalled, setSaveStalled] = createSignal(false);
  const [inviteCopyMessage, setInviteCopyMessage] = createSignal("");
  createEffect(() => {
    setSaveStalled(false);
    setInviteCopyMessage("");
    if (!props.saving) return;
    const timer = setTimeout(() => setSaveStalled(true), 10_000);
    onCleanup(() => clearTimeout(timer));
  });
  const copyInvite = async () => {
    try {
      await navigator.clipboard.writeText(link());
      setInviteCopyMessage("Invite copied.");
    } catch {
      setInviteCopyMessage("Couldn't copy the invite.");
    }
  };
  const reload = () => {
    // A route-bound link is still in the URL or the list, except an approval's: a reload drops it.
    const ok = props.request.approved
      ? window.confirm("Reloading will drop the owner's approval: you'd have to ask through the invite link again. Reload anyway?")
      : routeBound || window.confirm("Reloading will discard the invite you pasted. Copy it first if you want to keep it. Reload anyway?");
    if (ok) location.reload();
  };
  let labelEdited = false;
  const onLink = async (v: string) => {
    if (routeBound) return;
    setLink(v);
    setError("");
    setKnown(null);
    if (labelEdited) return;
    const proposed = await props.propose(v);
    if (props.isCurrent() && !props.saving && link() === v && !labelEdited) setSlug(proposed);
  };
  const submit = async (e: SubmitEvent) => {
    e.preventDefault();
    if (props.saving || !props.isCurrent()) return;
    if (!routeBound && props.openInvite(link())) return;
    const label = slug().trim();
    const err = await props.add(link(), label);
    if (!props.isCurrent()) return;
    if (err) {
      setError(err.error);
      setKnown(err.known ?? null);
      return;
    }
    props.onAdded(label);
  };
  return (
    <>
      <div class="add-board-backdrop" onClick={() => props.onCancel()} />
      <form class="add-board-dialog" role="dialog" aria-label="Add a board" onSubmit={submit}>
        <h3>Add a board</h3>
        {/* An approval's link is the board's secret: it's never shown, only the label to give the board here. */}
        <Show
          when={!props.request.approved}
          fallback={<p class="auth-hint add-board-approved">The owner approved you. Choose a label for this board on this device.</p>}
        >
          <label>
            Link
            <input
              name="board-link"
              type="text"
              placeholder="https://…#… or a ticket"
              value={link()}
              readOnly={routeBound || props.saving}
              disabled={routeBound && props.saving}
              onInput={(e) => void onLink(e.currentTarget.value)}
            />
          </label>
        </Show>
        <label>
          Label on this device
          <input
            name="board-slug"
            type="text"
            maxlength="40"
            value={slug()}
            disabled={props.saving}
            onInput={(e) => {
              labelEdited = true;
              setSlug(e.currentTarget.value);
              setError("");
            }}
          />
        </label>
        <Show when={error()}>
          <p class="form-error">
            {error()}{" "}
            <Show when={known()}>
              {(k) => <button type="button" class="switch-to-board" disabled={props.saving} onClick={() => props.onSwitch(k())}>Open it</button>}
            </Show>
          </p>
        </Show>
        <div class="dialog-actions">
          <button type="submit" disabled={props.saving}>Add board</button>
          <button type="button" class="add-board-cancel" disabled={props.saving} onClick={() => props.onCancel()}>Cancel</button>
        </div>
        <Show when={saveStalled()}>
          <p role="status">Saving…</p>
          <Show when={!routeBound}>
            <button type="button" onClick={() => void copyInvite()}>Copy invite</button>
          </Show>
          <button type="button" onClick={reload}>Reload</button>
          <Show when={inviteCopyMessage()}>{(message) => <p role="status">{message()}</p>}</Show>
        </Show>
      </form>
    </>
  );
}
