// "Ask to edit" on an anyone-with-link Viewer board, browser ↔ browser: the joiner reloads while
// waiting (keeps its ask and safety code), then the owner reloads (tk_94f9898f). See ask-access-flow.mjs.
import { askAccess } from "./ask-access-flow.mjs";

await askAccess({ mode: "viewer", joinerReload: true });
