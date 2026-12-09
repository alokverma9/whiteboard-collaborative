import { useState } from "react";
import { Link } from "react-router";
import { Download } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { useToast } from "../../components/ui/toast-context";
import { ApiError } from "../../lib/api/client";
import { useApi } from "../../lib/api/api-context";
import type { ExportBackground, ExportFormat } from "../../lib/api/types";
import { EXPORT_CONTENT } from "../../lib/content/strings";

export interface ExportDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly boardId: string;
  readonly boardTitle: string;
  readonly allowedFormats: readonly ExportFormat[];
  readonly versionId?: string | null;
}

function sanitizeFileStem(title: string): string {
  const cleaned = title
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9-_]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return cleaned.length > 0 ? cleaned.slice(0, 64) : "inkroom-board";
}

function triggerBlobDownload(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, 1_000);
}

export function ExportDialog({
  open,
  onOpenChange,
  boardId,
  boardTitle,
  allowedFormats,
  versionId = null,
}: ExportDialogProps) {
  const apiClient = useApi();
  const { pushToast } = useToast();

  const [format, setFormat] = useState<ExportFormat>("png");
  const [background, setBackground] = useState<ExportBackground>("white");
  const [scale, setScale] = useState<number>(2);
  const [submitting, setSubmitting] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const pdfAllowed = allowedFormats.includes("pdf");
  const isPdfBlocked = format === "pdf" && !pdfAllowed;

  const handleDownload = async () => {
    if (submitting || isPdfBlocked) return;
    setSubmitting(true);
    setErrorMessage(null);
    try {
      const blob = await apiClient.exportBoard(boardId, {
        format,
        scope: "all",
        scale: format === "png" ? scale : 1,
        background,
        ...(versionId !== null ? { versionId } : {}),
      });
      triggerBlobDownload(blob, `${sanitizeFileStem(boardTitle)}.${format}`);
      pushToast({ title: EXPORT_CONTENT.successToast(format), variant: "success" });
      onOpenChange(false);
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === "busy" || err.status === 503) {
          setErrorMessage(EXPORT_CONTENT.busyError);
        } else if (err.code === "validation_failed" || err.status === 422) {
          setErrorMessage(EXPORT_CONTENT.pixelCapError);
        } else if (err.code === "plan_limit_reached") {
          setErrorMessage(EXPORT_CONTENT.pdfUpgradeHint);
        } else {
          setErrorMessage(err.detail || EXPORT_CONTENT.genericError);
        }
      } else {
        setErrorMessage(EXPORT_CONTENT.genericError);
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!submitting) {
          setErrorMessage(null);
          onOpenChange(next);
        }
      }}
      title={EXPORT_CONTENT.title}
      description={EXPORT_CONTENT.description}
    >
      <div className="space-y-4">
        <fieldset className="space-y-2">
          <legend className="type-caption font-medium text-ink">
            {EXPORT_CONTENT.formatLabel}
          </legend>
          <div className="grid grid-cols-3 gap-2">
            {(["png", "svg", "pdf"] as const).map((opt) => {
              const selected = format === opt;
              const locked = opt === "pdf" && !pdfAllowed;
              return (
                <button
                  key={opt}
                  type="button"
                  data-testid={`export-format-${opt}`}
                  aria-pressed={selected}
                  onClick={() => {
                    setFormat(opt);
                    setErrorMessage(null);
                  }}
                  className={`flex items-center justify-center gap-1.5 rounded-md border px-3 py-2 type-caption font-medium transition-colors cursor-pointer ${
                    selected
                      ? "border-accent bg-accent-tint text-accent"
                      : "border-hairline bg-surface-2 text-ink hover:bg-surface-3"
                  }`}
                >
                  <span>{EXPORT_CONTENT.formats[opt]}</span>
                  {locked && <Badge variant="default">{EXPORT_CONTENT.proBadge}</Badge>}
                </button>
              );
            })}
          </div>
          {isPdfBlocked && (
            <div className="flex items-center justify-between gap-2 rounded-md border border-warning/40 bg-surface-2 px-3 py-2 type-caption text-ink">
              <span>{EXPORT_CONTENT.pdfUpgradeHint}</span>
              <Link
                to="/pricing"
                className="shrink-0 font-medium text-accent underline-offset-2 hover:underline"
              >
                {EXPORT_CONTENT.upgradeLink}
              </Link>
            </div>
          )}
        </fieldset>

        <fieldset className="space-y-2">
          <legend className="type-caption font-medium text-ink">
            {EXPORT_CONTENT.backgroundLabel}
          </legend>
          <div className="grid grid-cols-3 gap-2">
            {(["white", "dark", "transparent"] as const).map((bg) => {
              const selected = background === bg;
              return (
                <button
                  key={bg}
                  type="button"
                  data-testid={`export-bg-${bg}`}
                  aria-pressed={selected}
                  onClick={() => {
                    setBackground(bg);
                  }}
                  className={`rounded-md border px-3 py-2 type-caption font-medium transition-colors cursor-pointer ${
                    selected
                      ? "border-accent bg-accent-tint text-accent"
                      : "border-hairline bg-surface-2 text-ink hover:bg-surface-3"
                  }`}
                >
                  {EXPORT_CONTENT.backgrounds[bg]}
                </button>
              );
            })}
          </div>
        </fieldset>

        {format === "png" && (
          <fieldset className="space-y-2">
            <legend className="type-caption font-medium text-ink">
              {EXPORT_CONTENT.scaleLabel}
            </legend>
            <div className="grid grid-cols-3 gap-2">
              {EXPORT_CONTENT.scales.map((s) => {
                const selected = scale === s;
                return (
                  <button
                    key={s}
                    type="button"
                    data-testid={`export-scale-${String(s)}`}
                    aria-pressed={selected}
                    onClick={() => {
                      setScale(s);
                    }}
                    className={`rounded-md border px-3 py-2 type-caption font-medium transition-colors cursor-pointer ${
                      selected
                        ? "border-accent bg-accent-tint text-accent"
                        : "border-hairline bg-surface-2 text-ink hover:bg-surface-3"
                    }`}
                  >
                    {s}x
                  </button>
                );
              })}
            </div>
          </fieldset>
        )}

        {errorMessage !== null && (
          <p
            role="alert"
            data-testid="export-error"
            className="rounded-md border border-danger/40 bg-surface-2 px-3 py-2 type-caption text-danger"
          >
            {errorMessage}
          </p>
        )}

        <div className="flex justify-end gap-2 pt-2">
          <Button
            type="button"
            variant="ghost"
            disabled={submitting}
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {EXPORT_CONTENT.cancel}
          </Button>
          <Button
            type="button"
            variant="primary"
            disabled={submitting || isPdfBlocked}
            onClick={() => {
              void handleDownload();
            }}
            data-testid="export-download-submit"
          >
            <Download className="h-4 w-4" aria-hidden="true" />
            <span>{submitting ? EXPORT_CONTENT.exporting : EXPORT_CONTENT.download}</span>
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
