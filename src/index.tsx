/* @refresh reload */
import { render } from "solid-js/web";
import { App } from "./App.tsx";
import { installThemes } from "./themes/index.ts";

installThemes(document, localStorage);
render(() => <App />, document.getElementById("root")!);
