// "Ask to join" on a Restricted board, browser ↔ browser, with the owner reloading after the ask
// (tk_94f9898f: the reloaded owner's inbox stayed empty for good). See ask-access-flow.mjs.
import { askAccess } from "./ask-access-flow.mjs";

await askAccess({ mode: "restricted", joinerReload: false });
