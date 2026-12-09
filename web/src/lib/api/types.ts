import { z } from "zod";

export const PlanTierSchema = z.enum(["free", "pro", "team", "enterprise"]);
export type PlanTier = z.infer<typeof PlanTierSchema>;

export const ExportFormatSchema = z.enum(["png", "svg", "pdf"]);
export type ExportFormat = z.infer<typeof ExportFormatSchema>;

export const PlanLimitsSchema = z.object({
  tier: PlanTierSchema,
  maxBoards: z.number().int().nonnegative().nullable(),
  maxCollaboratorsPerBoard: z.number().int().nonnegative().nullable(),
  maxObjectsPerBoard: z.number().int().nonnegative().nullable(),
  maxDocBytes: z.number().int().nonnegative(),
  exportFormats: z.array(ExportFormatSchema),
  versionHistoryDays: z.number().int().nonnegative().nullable(),
  workspacesEnabled: z.boolean(),
  configurable: z.boolean(),
});
export type PlanLimits = z.infer<typeof PlanLimitsSchema>;

export const PlansResponseSchema = z.object({
  plans: z.array(PlanLimitsSchema),
});
export type PlansResponse = z.infer<typeof PlansResponseSchema>;

export const MeResponseSchema = z.object({
  id: z.uuid(),
  displayName: z.string(),
  avatarUrl: z.string().nullable(),
  plan: PlanTierSchema,
  boardCount: z.number().int().nonnegative(),
  limits: PlanLimitsSchema,
});
export type MeResponse = z.infer<typeof MeResponseSchema>;

export const BoardVisibilitySchema = z.enum(["private", "link_read", "link_write"]);
export type BoardVisibility = z.infer<typeof BoardVisibilitySchema>;

export const RoleSchema = z.enum(["owner", "admin", "editor", "viewer"]);
export type Role = z.infer<typeof RoleSchema>;

export const BoardSchema = z.object({
  id: z.uuid(),
  title: z.string(),
  visibility: BoardVisibilitySchema,
  ownerId: z.uuid(),
  workspaceId: z.uuid().nullable(),
  myRole: RoleSchema,
  objectCount: z.number().int().nonnegative(),
  updatedAt: z.string(),
  createdAt: z.string(),
});
export type Board = z.infer<typeof BoardSchema>;

export const ListBoardsResponseSchema = z.object({
  items: z.array(BoardSchema),
  nextCursor: z.string().nullable(),
});
export type ListBoardsResponse = z.infer<typeof ListBoardsResponseSchema>;

export const BoardScopeSchema = z.enum(["all", "owned", "shared"]);
export type BoardScope = z.infer<typeof BoardScopeSchema>;

export const ProblemDetailsSchema = z.object({
  type: z.string(),
  title: z.string(),
  status: z.number().int(),
  code: z.string(),
  detail: z.string(),
  requestId: z.string(),
});
export type ProblemDetails = z.infer<typeof ProblemDetailsSchema>;

export const WsTicketResponseSchema = z.object({
  ticket: z.string().min(1),
  expiresAt: z.string(),
  wsUrl: z.string().min(1),
});
export type WsTicketResponse = z.infer<typeof WsTicketResponseSchema>;

export const CollaboratorRoleSchema = z.enum(["editor", "viewer"]);
export type CollaboratorRole = z.infer<typeof CollaboratorRoleSchema>;

export const BoardMemberSchema = z.object({
  userId: z.uuid(),
  displayName: z.string(),
  avatarUrl: z.string().nullable(),
  role: RoleSchema,
});
export type BoardMember = z.infer<typeof BoardMemberSchema>;

export const BoardMemberListSchema = z.array(BoardMemberSchema);

export const ShareLinkMetadataSchema = z.object({
  id: z.uuid(),
  boardId: z.uuid(),
  role: CollaboratorRoleSchema,
  expiresAt: z.string().nullable(),
  maxUses: z.number().int().nullable(),
  uses: z.number().int().nonnegative(),
  createdBy: z.uuid(),
  createdAt: z.string(),
  revokedAt: z.string().nullable(),
});
export type ShareLinkMetadata = z.infer<typeof ShareLinkMetadataSchema>;

export const ShareLinkMetadataListSchema = z.array(ShareLinkMetadataSchema);

export const CreateShareLinkResponseSchema = z.object({
  id: z.uuid(),
  token: z.string().min(1),
  url: z.string().min(1),
});
export type CreateShareLinkResponse = z.infer<typeof CreateShareLinkResponseSchema>;

export interface CreateShareLinkInput {
  readonly role: CollaboratorRole;
  readonly expiresInSeconds?: number;
  readonly maxUses?: number;
}

export const VersionKindSchema = z.enum(["auto", "manual", "pre_restore"]);
export type VersionKind = z.infer<typeof VersionKindSchema>;

export const BoardVersionSchema = z.object({
  id: z.uuid(),
  kind: VersionKindSchema,
  label: z.string().nullable(),
  createdAt: z.string(),
  createdBy: z.uuid().nullable(),
  objectCount: z.number().int().nonnegative(),
});
export type BoardVersion = z.infer<typeof BoardVersionSchema>;

export const BoardVersionListSchema = z.array(BoardVersionSchema);

export const RestoreVersionResponseSchema = z.object({
  restoredVersionId: z.uuid(),
  preRestoreVersionId: z.uuid(),
});
export type RestoreVersionResponse = z.infer<typeof RestoreVersionResponseSchema>;

export type ExportScope = "all" | "bounds";
export type ExportBackground = "transparent" | "white" | "dark";

export interface ExportBounds {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

export interface ExportBoardInput {
  readonly format: ExportFormat;
  readonly scope: ExportScope;
  readonly bounds?: ExportBounds;
  readonly scale: number;
  readonly background: ExportBackground;
  readonly versionId?: string | null;
}
