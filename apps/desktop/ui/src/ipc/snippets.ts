// Bindings de los snippets (src-tauri/src/commands/snippets.rs).
import { invoke } from "@tauri-apps/api/core";

export interface Snippet {
  id: string;
  name: string;
  text: string;
  sendEnter: boolean;
  /** Vacío = todos los fabricantes. */
  vendors: string[];
}

export type SnippetInput = Omit<Snippet, "id">;

export const snippetsList = () => invoke<Snippet[]>("snippets_list");
export const snippetSave = (id: string | null, snippet: SnippetInput) => invoke<Snippet[]>("snippet_save", { id, snippet });
export const snippetDelete = (id: string) => invoke<Snippet[]>("snippet_delete", { id });
export const snippetMove = (id: string, index: number) => invoke<Snippet[]>("snippet_move", { id, index });

/** ¿Se muestra para una pestaña con este fabricante detectado? */
export const appliesTo = (s: Snippet, vendor: string | undefined) =>
  s.vendors.length === 0 || !vendor || vendor === "unknown" || s.vendors.includes(vendor);

/** Lo que se escribe en el terminal: saltos de línea como Enter. */
export function payload(s: Snippet) {
  const body = s.text.replace(/\r\n/g, "\n").replace(/\n+$/, "").replace(/\n/g, "\r");
  return s.sendEnter ? `${body}\r` : body;
}
