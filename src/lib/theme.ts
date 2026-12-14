import type { ThemeMode } from "../types";

const THEME_STORAGE_KEY = "noxis-theme";
type ThemeListener = (theme: ThemeMode) => void;

const listeners = new Set<ThemeListener>();

function readStoredTheme(): ThemeMode {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
    return stored === "light" ? "light" : "dark";
  } catch {
    return "dark";
  }
}

export function getTheme(): ThemeMode {
  const current = document.documentElement.dataset.theme;
  if (current === "light" || current === "dark") {
    return current;
  }
  return readStoredTheme();
}

export function applyTheme(theme: ThemeMode): void {
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme;
}

export function initTheme(): ThemeMode {
  const theme = readStoredTheme();
  applyTheme(theme);
  return theme;
}

export function setTheme(theme: ThemeMode): void {
  applyTheme(theme);
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // Ignore storage write errors in restricted environments.
  }
  for (const listener of listeners) {
    listener(theme);
  }
}

export function toggleTheme(): ThemeMode {
  const next: ThemeMode = getTheme() === "dark" ? "light" : "dark";
  setTheme(next);
  return next;
}

export function subscribeTheme(listener: ThemeListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
