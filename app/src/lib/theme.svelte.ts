// Тема: light | dark | auto. Хранится в localStorage; auto идёт за prefers-color-scheme.
// Применяется через data-theme="light|dark" на <html>.

type Mode = "light" | "dark" | "auto";

const KEY = "hhp2p-theme";

function system(): "light" | "dark" {
  return matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function current(): Mode {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" || v === "auto" ? v : "auto";
  } catch {
    return "auto";
  }
}

function apply(m: Mode) {
  const effective = m === "auto" ? system() : m;
  document.documentElement.dataset.theme = effective;
}

export const theme = $state({ mode: current() });

export function setTheme(m: Mode) {
  theme.mode = m;
  try { localStorage.setItem(KEY, m); } catch { /* приватный режим */ }
  apply(m);
}

export function initTheme() {
  apply(theme.mode);
  matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => {
    if (theme.mode === "auto") apply("auto");
  });
}
