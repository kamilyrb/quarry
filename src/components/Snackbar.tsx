import { useEffect } from "react";
import { useApp } from "../state/store";
import { Icon } from "./Icon";

export function Snackbar() {
  const snack = useApp((s) => s.snack);
  const clear = useApp((s) => s.clearSnack);
  useEffect(() => {
    if (!snack) return;
    const timer = setTimeout(clear, 3500);
    return () => clearTimeout(timer);
  }, [snack, clear]);
  return (
    <div className={`snack ${snack ? "show" : ""}`} role="status" aria-live="polite">
      {snack && <><Icon name={snack.icon} />{snack.text}</>}
    </div>
  );
}
