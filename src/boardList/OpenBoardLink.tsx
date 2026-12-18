import { createSignal, Show } from "solid-js";
import type { AddBoardResult } from "./addBoard.ts";

/** A box that opens a pasted board link (the first-board page's "Open a board link", a missing-board
 *  notice's "Paste the invite link"): adds the board under its proposed label. `label`: its placeholder and name. */
export function OpenBoardLink(props: {
  label: string;
  add: (link: string, slug: string) => Promise<AddBoardResult>;
  propose: (link: string) => Promise<string>;
  /** Open `link` when it's an expiring invite (a route of its own, not a list entry); false when it isn't one. */
  openInvite: (link: string) => boolean;
  onAdded: (slug: string) => void;
}) {
  const [link, setLink] = createSignal("");
  const [error, setError] = createSignal("");
  const open = async () => {
    setError("");
    if (props.openInvite(link())) return;
    const slug = await props.propose(link());
    const err = await props.add(link(), slug);
    if (err?.known) props.onAdded(err.known);
    else if (err) setError(err.error);
    else props.onAdded(slug);
  };
  return (
    <div class="open-board-link">
      <input
        name="board-link"
        type="text"
        placeholder={`${props.label}…`}
        aria-label={props.label}
        value={link()}
        onInput={(e) => setLink(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void open();
          }
        }}
      />
      <button type="button" class="open-board-link-btn" onClick={() => void open()}>Open</button>
      <Show when={error()}><p class="form-error">{error()}</p></Show>
    </div>
  );
}
