import { createSignal, Show } from "solid-js";

/** Name a new board and start it (`submit` returns an error to show, or null when done). */
export function NewBoardForm(props: { submit: (name: string) => Promise<string | null>; onDone?: () => void }) {
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const submit = async (e: SubmitEvent) => {
    e.preventDefault();
    if (busy()) return;
    const input = (e.currentTarget as HTMLFormElement).elements.namedItem("board-name") as HTMLInputElement;
    setBusy(true);
    setError("");
    const err = await props.submit(input.value.trim() || "My Board");
    setBusy(false);
    if (err) setError(err);
    else props.onDone?.();
  };
  return (
    <form class="new-board-form" onSubmit={submit}>
      <input name="board-name" type="text" value="My Board" maxlength="80" aria-label="Board name" />
      <button type="submit" disabled={busy()}>Create board</button>
      <Show when={error()}><p class="form-error">{error()}</p></Show>
    </form>
  );
}
