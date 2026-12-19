// SPDX-License-Identifier: GPL-3.0-or-later
// A read-only CodeMirror view of some text (K-3.3). Nothing can be edited, and nothing in it is
// interpreted: the text is only ever set as document content.
import { EditorState } from "@codemirror/state";
import { EditorView, lineNumbers } from "@codemirror/view";
import { useEffect, useRef } from "react";

/** Colours come from the design tokens (CSS variables), so both themes just work. */
const theme = EditorView.theme({
  "&": { color: "var(--text)", backgroundColor: "var(--surface)", height: "100%", fontSize: "0.8125rem" },
  ".cm-scroller": { fontFamily: "var(--font-mono)", overflow: "auto" },
  ".cm-gutters": { backgroundColor: "var(--surface-2)", color: "var(--text-faint)", border: "none" },
  "&.cm-focused": { outline: "2px solid var(--focus)", outlineOffset: "-2px" },
});

/** CodeMirror adds a <style> element; the release CSP only allows one with Tauri's nonce
 * (see styleNonce.ts). */
function pageNonce(): string | undefined {
  return document.querySelector<HTMLStyleElement>("style[nonce]")?.nonce || undefined;
}

export function CodeView({ text, label }: { text: string; label: string }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const nonce = pageNonce();
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: text,
        extensions: [
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          // Not editable, but reachable by keyboard so it scrolls.
          EditorView.contentAttributes.of({ tabindex: "0", "aria-label": label, "aria-readonly": "true" }),
          lineNumbers(),
          EditorView.lineWrapping,
          theme,
          ...(nonce ? [EditorView.cspNonce.of(nonce)] : []),
        ],
      }),
    });
    return () => view.destroy();
  }, [text, label]);
  return <div ref={host} className="h-full min-h-0 overflow-hidden rounded-md border border-border" />;
}
