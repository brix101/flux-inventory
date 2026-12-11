use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    without_database_refresh().refresh_database()
}

/// The only database [`real_database`] runs on: a throwaway one that `scripts/check-stock-locks.sh`
/// creates, migrates and drops again.
pub const STOCK_LOCKS_DATABASE: &str = "flux_stock_locks";

/// The test application on the real database that `STOCK_LOCKS_DATABASE_URL` names, without
/// `refresh_database`: every connection commits, so two transactions can wait on each other's
/// locks (`tests/it/stock_locks.rs` and `tests/it/access_locks.rs`, run by
/// `scripts/check-stock-locks.sh`). Its tests start with [`ensure_throwaway_database`].
///
/// # Panics
///
/// When `STOCK_LOCKS_DATABASE_URL` is unset, picks the database with `dbname=`, or names any
/// database but [`STOCK_LOCKS_DATABASE`]: this app's tests commit what they write.
pub fn real_database() -> Application {
    let url = std::env::var("STOCK_LOCKS_DATABASE_URL").unwrap_or_default();
    assert!(
        !url.trim().is_empty(),
        "Set STOCK_LOCKS_DATABASE_URL to the throwaway {STOCK_LOCKS_DATABASE} database (scripts/check-stock-locks.sh does)."
    );
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let name = path.rsplit_once('/').map_or("", |(_, name)| name);
    assert!(
        name == STOCK_LOCKS_DATABASE && !query.contains("dbname="),
        "STOCK_LOCKS_DATABASE_URL must name the throwaway database, like postgres://user:secret@localhost/{STOCK_LOCKS_DATABASE}."
    );

    without_database_refresh()
        .with_envs([("DATABASE_URL", url.as_str()), ("DB_MAX_CONNECTIONS", "30")])
        .create()
}

/// Fails unless the connection really is on [`STOCK_LOCKS_DATABASE`]: the first statement of every
/// [`real_database`] test, since the URL alone doesn't prove where a connection lands.
pub async fn ensure_throwaway_database() -> laravel::Result<()> {
    let current = laravel::db::query!("select current_database()")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    assert_eq!(
        current, STOCK_LOCKS_DATABASE,
        "Connected to `{current}`, not the throwaway {STOCK_LOCKS_DATABASE} database; stopping before writing anything."
    );
    Ok(())
}

fn without_database_refresh() -> ApplicationBuilder {
    crate::configure().for_testing(env!("CARGO_MANIFEST_DIR")).with_envs([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "true"),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("CACHE_STORE", "memory"),
        ("FEATURE_STORE", "memory"),
        ("INERTIA_SSR", "false"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("QUEUE_CONNECTION", "sync"),
        ("SEARCH_ENGINE", "database"),
        ("SESSION_DRIVER", "memory"),
        ("SMS_SENDER", "log"),
        ("WORKFLOW_STORE", "memory"),
    ])
}
