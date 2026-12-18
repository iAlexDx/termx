import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@xterm/xterm/css/xterm.css";
import "./index.css";
import { App } from "./app/App";
import { I18nProvider } from "./i18n";
import { ThemeProvider } from "./features/theme/ThemeProvider";
import { applyTheme, loadTheme } from "./features/theme/themes";

// El tema se aplica antes de pintar nada: sin destello del tema por defecto.
applyTheme(loadTheme());

// xterm mide la celda al abrirse: la fuente del terminal tiene que estar cargada antes.
await document.fonts.load("14px 'JetBrains Mono Variable'").catch(() => {});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <I18nProvider>
      <ThemeProvider>
        <App />
      </ThemeProvider>
    </I18nProvider>
  </StrictMode>,
);
