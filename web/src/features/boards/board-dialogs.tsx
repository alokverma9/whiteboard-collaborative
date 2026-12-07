import { useState, type SubmitEvent } from "react";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { DASHBOARD_CONTENT } from "../../lib/content/strings";

const MAX_TITLE_CHARS = 120;

function validateBoardTitle(rawTitle: string): string | null {
  const trimmed = rawTitle.trim();
  if (trimmed.length === 0) {
    return DASHBOARD_CONTENT.newBoardDialog.validationEmpty;
  }
  if (Array.from(trimmed).length > MAX_TITLE_CHARS) {
    return DASHBOARD_CONTENT.newBoardDialog.validationTooLong;
  }
  return null;
}

export interface NewBoardDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  isSubmitting: boolean;
  onSubmit: (title: string) => void;
}

export function NewBoardDialog({
  open,
  onOpenChange,
  isSubmitting,
  onSubmit,
}: NewBoardDialogProps) {
  const [title, setTitle] = useState<string>(DASHBOARD_CONTENT.newBoardDialog.defaultTitle);
  const [error, setError] = useState<string | undefined>(undefined);

  const handleOpenChange = (nextOpen: boolean) => {
    if (nextOpen) {
      setTitle(DASHBOARD_CONTENT.newBoardDialog.defaultTitle);
      setError(undefined);
    }
    onOpenChange(nextOpen);
  };

  const handleSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const validationError = validateBoardTitle(title);
    if (validationError !== null) {
      setError(validationError);
      return;
    }
    setError(undefined);
    onSubmit(title.trim());
  };

  return (
    <Dialog
      open={open}
      onOpenChange={handleOpenChange}
      title={DASHBOARD_CONTENT.newBoardDialog.title}
    >
      <form onSubmit={handleSubmit} className="space-y-4">
        <Input
          label={DASHBOARD_CONTENT.newBoardDialog.label}
          value={title}
          onChange={(e) => {
            setTitle(e.target.value);
            if (error !== undefined) {
              setError(undefined);
            }
          }}
          maxLength={MAX_TITLE_CHARS}
          autoFocus
          {...(error !== undefined ? { error } : {})}
        />
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="secondary"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {DASHBOARD_CONTENT.newBoardDialog.cancel}
          </Button>
          <Button type="submit" disabled={isSubmitting}>
            {DASHBOARD_CONTENT.newBoardDialog.submit}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

export interface RenameBoardDialogProps {
  open: boolean;
  initialTitle: string;
  onOpenChange: (open: boolean) => void;
  onSubmit: (title: string) => void;
}

export function RenameBoardDialog({
  open,
  initialTitle,
  onOpenChange,
  onSubmit,
}: RenameBoardDialogProps) {
  const [title, setTitle] = useState(initialTitle);
  const [error, setError] = useState<string | undefined>(undefined);

  const handleSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const validationError = validateBoardTitle(title);
    if (validationError !== null) {
      setError(validationError);
      return;
    }
    setError(undefined);
    onOpenChange(false);
    onSubmit(title.trim());
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={DASHBOARD_CONTENT.renameDialog.title}>
      <form onSubmit={handleSubmit} className="space-y-4">
        <Input
          label={DASHBOARD_CONTENT.renameDialog.label}
          value={title}
          onChange={(e) => {
            setTitle(e.target.value);
            if (error !== undefined) {
              setError(undefined);
            }
          }}
          maxLength={MAX_TITLE_CHARS}
          autoFocus
          {...(error !== undefined ? { error } : {})}
        />
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="secondary"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {DASHBOARD_CONTENT.renameDialog.cancel}
          </Button>
          <Button type="submit">{DASHBOARD_CONTENT.renameDialog.submit}</Button>
        </div>
      </form>
    </Dialog>
  );
}

export interface DeleteBoardDialogProps {
  open: boolean;
  boardTitle: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
}

export function DeleteBoardDialog({
  open,
  boardTitle,
  onOpenChange,
  onConfirm,
}: DeleteBoardDialogProps) {
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={DASHBOARD_CONTENT.deleteDialog.title(boardTitle)}
      description={DASHBOARD_CONTENT.deleteDialog.description}
    >
      <div className="flex justify-end gap-2">
        <Button
          type="button"
          variant="secondary"
          onClick={() => {
            onOpenChange(false);
          }}
        >
          {DASHBOARD_CONTENT.deleteDialog.cancel}
        </Button>
        <Button
          type="button"
          variant="destructive"
          onClick={() => {
            onConfirm();
            onOpenChange(false);
          }}
        >
          {DASHBOARD_CONTENT.deleteDialog.submit}
        </Button>
      </div>
    </Dialog>
  );
}
