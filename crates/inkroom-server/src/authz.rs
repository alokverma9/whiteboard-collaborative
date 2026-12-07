//! Single server-side authorization entry point (`P04-06`, `S-10`, `ARCHITECTURE.md` §6).

use inkroom_core::{
    board::{Action, Role, can},
    ids::{BoardId, UserId},
    plans::PlanTier,
};
use inkroom_store::{Board, BoardRepo, PgPool};

use crate::error::{AppError, ErrorCode};

/// Verified board context returned by [`authorize`].
#[derive(Debug, Clone)]
pub struct AuthorizedBoard {
    /// Active board record.
    pub board: Board,
    /// Caller's membership role on the board.
    pub role: Role,
    /// Effective plan resolved for the board.
    pub effective_plan: PlanTier,
}

/// Authorize `user_id` to perform `action` on `board_id`.
///
/// Enforces the `404`-over-`403` rule (`S-10`): if the board does not exist, is soft-deleted,
/// or the caller is not a member of the board, this returns `404 not_found` so non-members
/// cannot probe board existence. Only existing board members lacking permission for `action`
/// receive `403 forbidden`.
pub async fn authorize(
    pool: &PgPool,
    user_id: UserId,
    board_id: BoardId,
    action: Action,
) -> Result<AuthorizedBoard, AppError> {
    let ctx = BoardRepo::find_authorized_context(pool, board_id, user_id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| AppError::not_found("Board not found."))?;

    if !can(ctx.role, action) {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "You do not have permission to perform this action.",
        ));
    }

    Ok(AuthorizedBoard {
        board: ctx.board,
        role: ctx.role,
        effective_plan: ctx.effective_plan,
    })
}
