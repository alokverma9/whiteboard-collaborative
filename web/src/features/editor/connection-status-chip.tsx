import { CheckCircle2, RefreshCw, WifiOff } from "lucide-react";
import { Badge, type BadgeVariant } from "../../components/ui/badge";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import type { ConnectionStatus } from "../../lib/ws";

export interface ConnectionStatusChipProps {
  readonly status: ConnectionStatus;
}

function resolveStatusDisplay(status: ConnectionStatus): {
  readonly label: string;
  readonly variant: BadgeVariant;
  readonly icon: typeof CheckCircle2;
  readonly spinning: boolean;
} {
  switch (status) {
    case "connected":
      return {
        label: EDITOR_CONTENT.statusChip.connected,
        variant: "success",
        icon: CheckCircle2,
        spinning: false,
      };
    case "connecting":
    case "syncing":
      return {
        label: EDITOR_CONTENT.statusChip.syncing,
        variant: "accent",
        icon: RefreshCw,
        spinning: true,
      };
    case "reconnecting":
      return {
        label: EDITOR_CONTENT.statusChip.reconnecting,
        variant: "warning",
        icon: RefreshCw,
        spinning: true,
      };
    case "offline":
    case "disconnected":
      return {
        label: EDITOR_CONTENT.statusChip.offline,
        variant: "warning",
        icon: WifiOff,
        spinning: false,
      };
  }
}

export function ConnectionStatusChip({ status }: ConnectionStatusChipProps) {
  const { label, variant, icon: Icon, spinning } = resolveStatusDisplay(status);

  return (
    <span
      data-testid="connection-status-chip"
      data-status={status}
      aria-label={`${EDITOR_CONTENT.statusChip.ariaLabel}: ${label}`}
    >
      <Badge
        variant={variant}
        icon={
          <Icon
            className={`h-3.5 w-3.5 ${spinning ? "animate-spin motion-reduce:animate-none" : ""}`.trim()}
            strokeWidth={1.5}
          />
        }
      >
        {label}
      </Badge>
    </span>
  );
}
