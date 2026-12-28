use std::{
    fmt::Write,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::anyhow;
use argon2::{
    Argon2,
    password_hash::{self, PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::http::{ApiError, App};

const COOKIE: &str = "piggy_session";
const DAY: i64 = 24 * 60 * 60;
/// Counted from the last use, in seconds.
pub const SESSION_LIFETIME: i64 = 90 * DAY;
const MIN_PASSWORD_LENGTH: usize = 12;

const ATTEMPTS_PER_WINDOW: u32 = 5;
const WINDOW: Duration = Duration::from_secs(60);

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionState {
    Setup,
    SignedOut,
    SignedIn,
}

#[derive(Deserialize)]
pub struct SetUp {
    code: String,
    password: String,
}

#[derive(Deserialize)]
pub struct SignIn {
    password: String,
}

/// `GET /api/session`. The web app calls it on every start, so this is also what keeps a session
/// that is in use from expiring.
pub async fn session(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let token = session_token(&headers);
    let token_hash = token.map(hash_token);
    let now = unix_now();
    let (state, renewed) = app
        .db
        .call(move |conn| {
            if !has_owner(conn)? {
                return Ok((SessionState::Setup, false));
            }
            let Some(token_hash) = token_hash else {
                return Ok((SessionState::SignedOut, false));
            };
            let expires_at: Option<i64> = conn
                .query_row(
                    "SELECT expires_at FROM session WHERE token_hash = ?1 AND expires_at > ?2",
                    (token_hash, now),
                    |row| row.get(0),
                )
                .optional()?;
            let Some(expires_at) = expires_at else {
                return Ok((SessionState::SignedOut, false));
            };
            // At most one write a day.
            let renew = expires_at < now + SESSION_LIFETIME - DAY;
            if renew {
                conn.execute(
                    "UPDATE session SET expires_at = ?2 WHERE token_hash = ?1",
                    (token_hash, now + SESSION_LIFETIME),
                )?;
            }
            Ok((SessionState::SignedIn, renew))
        })
        .await?;

    let body = Json(state);
    Ok(match token {
        Some(token) if renewed => (
            [(header::SET_COOKIE, cookie(&app, token, SESSION_LIFETIME))],
            body,
        )
            .into_response(),
        _ => body.into_response(),
    })
}

/// `POST /api/setup`: chooses the password and signs in.
pub async fn set_up(
    State(app): State<Arc<App>>,
    body: Result<Json<SetUp>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(SetUp { code, password }) = body?;
    if app.db.call(|conn| has_owner(conn)).await? {
        return Err(already_set_up());
    }
    if password.chars().count() < MIN_PASSWORD_LENGTH {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("Use a password with at least {MIN_PASSWORD_LENGTH} characters."),
        ));
    }
    count_attempt(&app)?;
    // Comparing hashes hides how many characters were right.
    if hash_token(&normalize_code(&code)) != hash_token(&normalize_code(&app.setup_code)) {
        warn!("wrong setup code");
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Wrong setup code. Use the one that Piggy printed when it last started.",
        ));
    }

    let password_hash =
        with_argon2(move |argon2| Ok(argon2.hash_password(password.as_bytes())?.to_string()))
            .await?;
    let token = new_token()?;
    let token_hash = hash_token(&token);
    let created = app
        .db
        .call(move |conn| {
            let transaction = conn.transaction()?;
            let created = transaction.execute(
                "INSERT INTO owner (id, password_hash) VALUES (1, ?1) ON CONFLICT DO NOTHING",
                [password_hash],
            )? == 1;
            if created {
                create_session(&transaction, token_hash)?;
            }
            transaction.commit()?;
            Ok(created)
        })
        .await?;
    if !created {
        return Err(already_set_up());
    }
    info!("setup finished");
    Ok(signed_in(&app, &token))
}

/// `POST /api/session`
pub async fn sign_in(
    State(app): State<Arc<App>>,
    body: Result<Json<SignIn>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(SignIn { password }) = body?;
    let password_hash: Option<String> = app
        .db
        .call(|conn| {
            conn.query_row("SELECT password_hash FROM owner", (), |row| row.get(0))
                .optional()
        })
        .await?;
    let Some(password_hash) = password_hash else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Piggy is not set up yet. Reload the page to choose a password.",
        ));
    };

    count_attempt(&app)?;
    let is_correct = with_argon2(move |argon2| {
        let password_hash = PasswordHash::new(&password_hash)?;
        match argon2.verify_password(password.as_bytes(), &password_hash) {
            Ok(()) => Ok(true),
            Err(password_hash::Error::PasswordInvalid) => Ok(false),
            Err(error) => Err(error),
        }
    })
    .await?;
    if !is_correct {
        warn!("wrong password");
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "Wrong password."));
    }

    let token = new_token()?;
    let token_hash = hash_token(&token);
    app.db
        .call(move |conn| create_session(conn, token_hash))
        .await?;
    Ok(signed_in(&app, &token))
}

/// `DELETE /api/session`
pub async fn sign_out(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(token) = session_token(&headers) {
        let token_hash = hash_token(token);
        app.db
            .call(move |conn| {
                conn.execute("DELETE FROM session WHERE token_hash = ?1", [token_hash])
            })
            .await?;
    }
    let cookie = cookie(&app, "", 0);
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}

pub fn has_owner(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM owner)", (), |row| row.get(0))
}

fn already_set_up() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "Piggy is already set up. Reload the page to sign in.",
    )
}

fn create_session(conn: &Connection, token_hash: [u8; 32]) -> rusqlite::Result<()> {
    let now = unix_now();
    conn.execute("DELETE FROM session WHERE expires_at <= ?1", [now])?;
    conn.execute(
        "INSERT INTO session (token_hash, expires_at) VALUES (?1, ?2)",
        (token_hash, now + SESSION_LIFETIME),
    )?;
    Ok(())
}

fn signed_in(app: &App, token: &str) -> Response {
    *lock(&app.rate_limit) = RateLimit::default();
    let cookie = cookie(app, token, SESSION_LIFETIME);
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

fn cookie(app: &App, token: &str, max_age: i64) -> String {
    // Safari does not store `Secure` cookies from http://localhost.
    let secure = if app.public_url.is_https() {
        "; Secure"
    } else {
        ""
    };
    format!("{COOKIE}={token}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}")
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies
        .split(';')
        .find_map(|cookie| cookie.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// Limits attempts to guess the password or the setup code. There is one limit for everybody:
/// behind a reverse proxy all requests come from the same address. So somebody who keeps guessing
/// can keep the owner from signing in, but sessions that exist keep working.
#[derive(Default)]
pub struct RateLimit {
    window_start: Option<Instant>,
    attempts: u32,
}

impl RateLimit {
    /// Counts an attempt, or returns how long to wait before the next one.
    fn attempt(&mut self, now: Instant) -> Result<(), Duration> {
        let start = match self.window_start {
            Some(start) if now < start + WINDOW => start,
            _ => {
                self.attempts = 0;
                *self.window_start.insert(now)
            }
        };
        if self.attempts == ATTEMPTS_PER_WINDOW {
            return Err(start + WINDOW - now);
        }
        self.attempts += 1;
        Ok(())
    }
}

/// Call this before checking a secret, so that parallel requests cannot exceed the limit.
fn count_attempt(app: &App) -> Result<(), ApiError> {
    lock(&app.rate_limit)
        .attempt(Instant::now())
        .map_err(|wait| ApiError::too_many_attempts(wait.as_secs() + 1))
}

/// Runs `work` on a thread where it may block, one at a time: each run needs 19 MiB.
async fn with_argon2<T: Send + 'static>(
    work: impl FnOnce(Argon2) -> password_hash::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    static RUNNING: Mutex<()> = Mutex::new(());
    tokio::task::spawn_blocking(move || {
        let _running = lock(&RUNNING);
        work(Argon2::default())
    })
    .await?
    .map_err(|error| anyhow!("password hashing failed: {error}"))
}

/// 40 random bits, enough with the rate limit, without letters that are easy to confuse.
pub fn new_setup_code() -> anyhow::Result<String> {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let characters = random_bytes::<8>()?.map(|byte| char::from(ALPHABET[usize::from(byte % 32)]));
    let (start, end) = characters.split_at(4);
    Ok(format!(
        "{}-{}",
        String::from_iter(start),
        String::from_iter(end)
    ))
}

fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn new_token() -> anyhow::Result<String> {
    let mut token = String::new();
    for byte in random_bytes::<32>()? {
        write!(token, "{byte:02x}")?;
    }
    Ok(token)
}

fn random_bytes<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| anyhow!("no random numbers: {error}"))?;
    Ok(bytes)
}

fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token).into()
}

fn unix_now() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is set after 1970");
    elapsed.as_secs() as i64
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_opens_again_after_the_window() {
        let mut limit = RateLimit::default();
        let start = Instant::now();
        for _ in 0..ATTEMPTS_PER_WINDOW {
            assert_eq!(limit.attempt(start), Ok(()));
        }
        let later = start + Duration::from_secs(20);
        assert_eq!(limit.attempt(later), Err(Duration::from_secs(40)));
        assert_eq!(limit.attempt(start + WINDOW), Ok(()));
    }

    #[test]
    fn setup_code_can_be_typed_in_any_case_and_without_the_dash() {
        let code = new_setup_code().unwrap();
        assert_eq!(code.len(), 9);
        let typed = format!(" {} ", code.replace('-', "").to_lowercase());
        assert_eq!(normalize_code(&typed), normalize_code(&code));
    }
}
