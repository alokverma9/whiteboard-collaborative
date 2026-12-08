import { Avatar as RadixAvatar } from "radix-ui";

export interface AvatarProps {
  name: string;
  src?: string | null;
  ringColor?: string;
  size?: "sm" | "md";
  className?: string;
}

function getInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) {
    return "?";
  }
  const first = parts[0]?.[0] ?? "";
  const second = parts.length > 1 ? (parts[parts.length - 1]?.[0] ?? "") : "";
  return `${first}${second}`.toUpperCase();
}

export function Avatar({ name, src, ringColor, size = "sm", className = "" }: AvatarProps) {
  const dimensions = size === "md" ? "h-8 w-8 text-[12px]" : "h-7 w-7 text-[11px]";
  const ringStyle = ringColor !== undefined ? { boxShadow: `0 0 0 2px ${ringColor}` } : undefined;

  return (
    <RadixAvatar.Root
      style={ringStyle}
      className={`inline-flex shrink-0 select-none items-center justify-center overflow-hidden rounded-full border border-hairline bg-surface-2 align-middle ${dimensions} ${className}`.trim()}
    >
      {src !== undefined && src !== null && src.length > 0 && (
        <RadixAvatar.Image src={src} alt={name} className="h-full w-full object-cover" />
      )}
      <RadixAvatar.Fallback
        delayMs={0}
        aria-label={name}
        className="flex h-full w-full items-center justify-center bg-surface-2 font-medium text-ink-muted"
      >
        {getInitials(name)}
      </RadixAvatar.Fallback>
    </RadixAvatar.Root>
  );
}

export interface AvatarStackProps {
  users: readonly { id: string; name: string; avatarUrl?: string | null; color?: string }[];
  maxVisible?: number;
}

export function AvatarStack({ users, maxVisible = 4 }: AvatarStackProps) {
  const visible = users.slice(0, maxVisible);
  const overflow = users.length - visible.length;

  return (
    <div
      role="group"
      className="flex items-center -space-x-1.5"
      aria-label={`${String(users.length)} collaborators`}
    >
      {visible.map((user) => (
        <Avatar
          key={user.id}
          name={user.name}
          src={user.avatarUrl ?? null}
          {...(user.color !== undefined ? { ringColor: user.color } : {})}
        />
      ))}
      {overflow > 0 && (
        <span className="inline-flex h-7 items-center justify-center rounded-pill border border-hairline bg-surface-2 px-2 type-caption font-medium text-ink-muted">
          +{String(overflow)}
        </span>
      )}
    </div>
  );
}
