import { Dialog } from "../../components/ui/dialog";
import { EDITOR_CONTENT } from "../../lib/content/strings";

export interface ShortcutsDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}

export function ShortcutsDialog({ open, onOpenChange }: ShortcutsDialogProps) {
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={EDITOR_CONTENT.shortcutsDialog.title}
      description={EDITOR_CONTENT.shortcutsDialog.description}
    >
      <div className="flex max-h-[60vh] flex-col gap-4 overflow-y-auto pr-1">
        {EDITOR_CONTENT.shortcutsDialog.groups.map((group) => (
          <section key={group.heading}>
            <h3 className="type-caption font-medium text-ink-subtle">{group.heading}</h3>
            <ul className="mt-1.5 divide-y divide-hairline rounded-md border border-hairline bg-surface-2">
              {group.items.map((item) => (
                <li key={item.keys} className="flex items-center justify-between gap-4 px-3 py-2">
                  <span className="type-body text-ink">{item.label}</span>
                  <kbd className="rounded-xs border border-hairline-strong bg-surface-1 px-2 py-0.5 type-mono text-ink-muted">
                    {item.keys}
                  </kbd>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
