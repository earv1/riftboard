import { createSignal, For, onCleanup, onMount } from "solid-js";
import { SHORTCUTS, SHORTCUTS_LAYOUT_NOTE } from "./shortcuts.ts";

/** The help dialog's open flag (toggled by `?`, App.tsx's shortcuts-disable checks, and its own Close/Esc). */
export const [showHelp, setShowHelp] = createSignal(false);

/** The keyboard shortcuts' help (`?`): a modal `<dialog>` like the card view. Esc, Close or a click on the
 *  backdrop closes it, and focus goes back to what had it (a focused card stays focused). */
export function ShortcutsHelp(props: { onClose: () => void }) {
  let dlg!: HTMLDialogElement;
  let closeBtn!: HTMLButtonElement;
  let downOnBackdrop = false;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => {
    dlg.showModal();
    closeBtn.focus();
  });
  onCleanup(() => {
    if (dlg.open) dlg.close();
    if (opener?.isConnected) opener.focus();
  });
  return (
    <dialog
      ref={dlg}
      class="shortcuts-dialog"
      aria-label="Keyboard shortcuts"
      onCancel={(e) => {
        e.preventDefault();
        props.onClose();
      }}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.defaultPrevented) return;
        e.preventDefault();
        // Keep App's window Esc handler from also closing the Activity panel under the help.
        e.stopPropagation();
        props.onClose();
      }}
      onPointerDown={(e) => {
        downOnBackdrop = e.target === dlg;
      }}
      onClick={(e) => {
        if (e.target === dlg && downOnBackdrop) props.onClose();
        downOnBackdrop = false;
      }}
    >
      <div class="shortcuts-body">
        <h3>Keyboard shortcuts</h3>
        <dl class="shortcuts-list">
          <For each={SHORTCUTS}>
            {(s) => (
              <>
                <dt><For each={s.keys}>{(k) => <kbd>{k}</kbd>}</For></dt>
                <dd>{s.what}</dd>
              </>
            )}
          </For>
        </dl>
        <p class="shortcuts-note">{SHORTCUTS_LAYOUT_NOTE}</p>
        <button type="button" class="shortcuts-close" ref={closeBtn} onClick={() => props.onClose()}>Close</button>
      </div>
    </dialog>
  );
}
