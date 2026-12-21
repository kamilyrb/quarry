// CodeMirror 6 SQL editor (ADR-0013). One EditorState per console tab is kept outside React, so
// switching tabs keeps text, cursor and undo history.
import { autocompletion, completionKeymap, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { HighlightStyle, bracketMatching, syntaxHighlighting, syntaxTree } from "@codemirror/language";
import { EditorState, StateEffect, StateField, type Extension } from "@codemirror/state";
import {
  Decoration, EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers, placeholder,
} from "@codemirror/view";
import { highlightCode, tagHighlighter, tags } from "@lezer/highlight";
import { forwardRef, useEffect, useImperativeHandle, useRef, type ReactNode } from "react";
import type { Suggestions } from "./complete";

const highlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier], color: "var(--syn-kw)", fontWeight: "500" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--syn-str)" },
  { tag: [tags.number, tags.bool, tags.null], color: "var(--syn-num)" },
  { tag: [tags.function(tags.variableName), tags.typeName, tags.standard(tags.name)], color: "var(--syn-fn)" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "var(--syn-com)", fontStyle: "italic" },
]);

// The same colours for SQL shown outside an editor (app.css: .k .s .n .f .c).
const staticHighlight = tagHighlighter([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier], class: "k" },
  { tag: [tags.string, tags.special(tags.string)], class: "s" },
  { tag: [tags.number, tags.bool, tags.null], class: "n" },
  { tag: [tags.function(tags.variableName), tags.typeName, tags.standard(tags.name)], class: "f" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], class: "c" },
]);

/** Read-only SQL with the editor's syntax colours, as React nodes for a `<pre>`. */
export function highlightSql(code: string): ReactNode[] {
  const out: ReactNode[] = [];
  highlightCode(code, PostgreSQL.language.parser.parse(code), staticHighlight,
    (text, cls) => out.push(cls ? <span key={out.length} className={cls}>{text}</span> : text),
    () => out.push("\n"));
  return out;
}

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
  ".cm-tooltip": { backgroundColor: "var(--surface-high)", color: "var(--on-surface)", border: "1px solid var(--outline-var)", borderRadius: "8px", boxShadow: "var(--shadow)", overflow: "hidden" },
  ".cm-tooltip.cm-tooltip-autocomplete > ul": { fontFamily: "var(--mono)", fontSize: "12px", maxHeight: "16em" },
  ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: "var(--primary-c)", color: "var(--on-primary-c)" },
  ".cm-completionDetail": { color: "var(--on-surface-var)", fontStyle: "normal", marginLeft: "1em" },
  ".cm-tooltip-autocomplete ul li[aria-selected] .cm-completionDetail": { color: "inherit", opacity: "0.8" },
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
const handlers = new Map<string, { onChange(sql: string): void; onRun(): void; onSave(): void; onComplete: Props["onComplete"] }>();

/** Schema names from the tab's connection, next to the SQL keywords the language already offers. */
const schemaSource = (tabId: string) => async (ctx: CompletionContext): Promise<CompletionResult | null> => {
  if (/String|Comment/.test(syntaxTree(ctx.state).resolveInner(ctx.pos, -1).name)) return null;
  const found = await handlers.get(tabId)?.onComplete(ctx.state.doc.toString(), ctx.pos, ctx.explicit);
  if (!found?.options.length || ctx.aborted) return null;
  return { from: found.from, options: found.options, validFor: /^[\w$]*$/ };
};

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
  /** Names to offer at `pos`; may load them first. */
  onComplete(doc: string, pos: number, explicit: boolean): Promise<Suggestions | null>;
}

export const SqlEditor = forwardRef<SqlEditorHandle, Props>(function SqlEditor({ tabId, initial, placeholderText, onChange, onRun, onSave, onComplete }, ref) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  handlers.set(tabId, { onChange, onRun, onSave, onComplete });

  useImperativeHandle(ref, () => ({
    view: () => view.current,
    mark: (range) => view.current?.dispatch({ effects: setMark.of(range) }),
  }));

  useEffect(() => {
    const extensions: Extension[] = [
      lineNumbers(), highlightActiveLineGutter(), history(), drawSelection(), highlightActiveLine(), bracketMatching(),
      sql({ dialect: PostgreSQL, upperCaseKeywords: true }),
      PostgreSQL.language.data.of({ autocomplete: schemaSource(tabId) }),
      autocompletion({ icons: false }),
      syntaxHighlighting(highlight), theme, markField, placeholder(placeholderText),
      keymap.of([
        { key: "Mod-Enter", preventDefault: true, run: () => { handlers.get(tabId)?.onRun(); return true; } },
        { key: "Mod-s", preventDefault: true, run: () => { handlers.get(tabId)?.onSave(); return true; } },
        ...completionKeymap, ...defaultKeymap, ...historyKeymap, indentWithTab,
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
