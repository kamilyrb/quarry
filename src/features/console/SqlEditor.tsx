// CodeMirror 6 SQL editor (ADR-0013). One EditorState per console tab is kept outside React, so
// switching tabs keeps text, cursor and undo history.
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { HighlightStyle, bracketMatching, syntaxHighlighting } from "@codemirror/language";
import { EditorState, StateEffect, StateField, type Extension } from "@codemirror/state";
import {
  Decoration, EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers, placeholder,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { forwardRef, useEffect, useImperativeHandle, useRef } from "react";

const highlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier], color: "var(--syn-kw)", fontWeight: "500" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--syn-str)" },
  { tag: [tags.number, tags.bool, tags.null], color: "var(--syn-num)" },
  { tag: [tags.function(tags.variableName), tags.typeName, tags.standard(tags.name)], color: "var(--syn-fn)" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "var(--syn-com)", fontStyle: "italic" },
]);

const theme = EditorView.theme({
  "&": { height: "100%", backgroundColor: "transparent", color: "var(--on-surface)", fontSize: "13px" },
  ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "21px" },
  ".cm-content": { padding: "12px 0", caretColor: "var(--primary)" },
  ".cm-gutters": { backgroundColor: "transparent", color: "var(--outline)", borderRight: "1px solid var(--outline-var)" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in srgb, var(--on-surface) 5%, transparent)" },
  ".cm-cursor": { borderLeftColor: "var(--primary)", borderLeftWidth: "2px" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "color-mix(in srgb, var(--primary) 30%, transparent) !important",
  },
  ".cm-mark-error": { textDecoration: "underline wavy var(--error)", backgroundColor: "color-mix(in srgb, var(--error) 14%, transparent)" },
  ".cm-placeholder": { color: "var(--outline)" },
});

/** Highlights one range (an error position, or a blocked statement). */
const setMark = StateEffect.define<{ from: number; to: number } | null>();
const markField = StateField.define({
  create: () => Decoration.none,
  update(marks, tr) {
    marks = marks.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setMark)) continue;
      const len = tr.state.doc.length;
      const from = e.value ? Math.min(e.value.from, len) : 0;
      const to = e.value ? Math.min(Math.max(e.value.to, from + 1), len) : 0;
      marks = e.value && from < to ? Decoration.set([Decoration.mark({ class: "cm-mark-error" }).range(from, to)]) : Decoration.none;
    }
    // Editing after an error clears the mark.
    return tr.docChanged && !tr.effects.some((e) => e.is(setMark)) ? Decoration.none : marks;
  },
  provide: (f) => EditorView.decorations.from(f),
});

const states = new Map<string, EditorState>();
/** A saved EditorState outlives the component, so its extensions look callbacks up by tab id. */
const handlers = new Map<string, { onChange(sql: string): void; onRun(): void; onSave(): void }>();

export function forgetEditorState(tabId: string) {
  states.delete(tabId);
  handlers.delete(tabId);
}

export interface SqlEditorHandle {
  view(): EditorView | null;
  mark(range: { from: number; to: number } | null): void;
}

interface Props {
  tabId: string;
  initial: string;
  placeholderText: string;
  onChange(sql: string): void;
  onRun(): void;
  onSave(): void;
}

export const SqlEditor = forwardRef<SqlEditorHandle, Props>(function SqlEditor({ tabId, initial, placeholderText, onChange, onRun, onSave }, ref) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  handlers.set(tabId, { onChange, onRun, onSave });

  useImperativeHandle(ref, () => ({
    view: () => view.current,
    mark: (range) => view.current?.dispatch({ effects: setMark.of(range) }),
  }));

  useEffect(() => {
    const extensions: Extension[] = [
      lineNumbers(), highlightActiveLineGutter(), history(), drawSelection(), highlightActiveLine(), bracketMatching(),
      sql({ dialect: PostgreSQL, upperCaseKeywords: true }),
      syntaxHighlighting(highlight), theme, markField, placeholder(placeholderText),
      keymap.of([
        { key: "Mod-Enter", preventDefault: true, run: () => { handlers.get(tabId)?.onRun(); return true; } },
        { key: "Mod-s", preventDefault: true, run: () => { handlers.get(tabId)?.onSave(); return true; } },
        ...defaultKeymap, ...historyKeymap, indentWithTab,
      ]),
      EditorView.updateListener.of((u) => { if (u.docChanged) handlers.get(tabId)?.onChange(u.state.doc.toString()); }),
      EditorView.contentAttributes.of({ "aria-label": "SQL editor", spellcheck: "false" }),
    ];
    const state = states.get(tabId) ?? EditorState.create({ doc: initial, extensions });
    const v = new EditorView({ state, parent: host.current! });
    view.current = v;
    v.focus();
    return () => {
      states.set(tabId, v.state);
      v.destroy();
      view.current = null;
    };
    // Rebuild only when the tab changes; `initial` is only the first text of a new tab.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tabId]);

  return <div ref={host} className="cm-host" />;
});
