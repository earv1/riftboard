// The theme this device shows (localStorage only, never synced): a signal plus its persisting setter.
import { createSignal } from "solid-js";
import { applyTheme, parseThemeChoice, THEME_KEY, type ThemeChoice } from "../themes/index.ts";

const [theme, setThemeSig] = createSignal<ThemeChoice>(parseThemeChoice(localStorage.getItem(THEME_KEY)));
export { theme };

export const setTheme = (c: ThemeChoice): void => {
  setThemeSig(c);
  localStorage.setItem(THEME_KEY, c);
  applyTheme(c, document.documentElement);
};
