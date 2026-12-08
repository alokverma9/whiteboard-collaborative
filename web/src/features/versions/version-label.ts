import type { BoardVersion } from "../../lib/api/types";
import { VERSION_HISTORY_CONTENT } from "../../lib/content/strings";

export function resolveVersionDisplayLabel(version: Pick<BoardVersion, "kind" | "label">): string {
  if (version.label !== null && version.label.length > 0) {
    return version.label;
  }
  switch (version.kind) {
    case "auto":
      return VERSION_HISTORY_CONTENT.autoCheckpointLabel;
    case "pre_restore":
      return VERSION_HISTORY_CONTENT.preRestoreLabel;
    case "manual":
      return VERSION_HISTORY_CONTENT.autoCheckpointLabel;
  }
}
