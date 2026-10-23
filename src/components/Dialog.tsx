import { useEffect, useRef, type ReactNode } from "react";

interface Props {
  title: ReactNode;
  icon?: ReactNode;
  /** Red outline for production / destructive dialogs (ADR-0008). */
  danger?: boolean;
  onClose(): void;
  children: ReactNode;
  actions: ReactNode;
}

const FOCUSABLE = "input, select, textarea, button, [href], [tabindex]:not([tabindex='-1'])";

/** Modal dialog: focuses the first field, keeps Tab inside, closes on Esc, restores focus on close. */
export function Dialog({ title, icon, danger, onClose, children, actions }: Props) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const first = ref.current?.querySelector<HTMLElement>("input:not([disabled]), select, textarea") ??
      ref.current?.querySelector<HTMLElement>(FOCUSABLE);
    first?.focus();
    return () => previous?.focus?.();
  }, []);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onClose();
    } else if (e.key === "Tab" && ref.current) {
      const items = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.hasAttribute("disabled"));
      if (!items.length) return;
      const [first, last] = [items[0], items[items.length - 1]];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    }
  };

  return (
    <div className="scrim show" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div ref={ref} className={`dialog ${danger ? "danger" : ""}`} role="dialog" aria-modal="true" aria-labelledby="dialog-title" onKeyDown={onKeyDown}>
        <h2 id="dialog-title">{icon}{title}</h2>
        {children}
        <div className="actions">{actions}</div>
      </div>
    </div>
  );
}
