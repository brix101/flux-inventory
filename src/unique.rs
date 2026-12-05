//! Turning a unique index violation into the form error people would have got from the check.

use laravel::db;

/// When a save hits a unique index, because a second request saved the same value at the same
/// moment and slipped past `check`, runs `check` again: the other save has committed by then,
/// so it names the clash ("Already used by ..."). Any other result passes through.
pub async fn explain_unique_violation<T>(
    result: laravel::Result<T>,
    check: impl AsyncFnOnce() -> laravel::Result<()>,
) -> laravel::Result<T> {
    match result {
        Err(error) if db::is_unique_violation(&error) => {
            check().await?;
            Err(error)
        }
        other => other,
    }
}
