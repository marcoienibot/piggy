use std::{
    fmt::Write,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::anyhow;
use argon2::{
    Argon2,
    password_hash::{self, PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json,
    extract::{Request, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::{
    http::{ApiError, App},
    time::unix_now,
};

const COOKIE: &str = "piggy_session";
const DAY: i64 = 24 * 60 * 60;
/// Counted from the last use, in seconds.
pub const SESSION_LIFETIME: i64 = 90 * DAY;
const MIN_PASSWORD_LENGTH: usize = 12;

/// For guesses of a secret.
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
            let Some(expires_at) = expiry(conn, token_hash)? else {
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

/// The session that a request belongs to.
#[derive(Clone, Copy)]
pub struct Session {
    token_hash: [u8; 32],
}

impl Session {
    /// Notes that the browser has all changes up to `seq` and nothing of its own to send.
    pub fn set_synced(self, conn: &Connection, seq: i64) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE session SET synced_seq = ?2 WHERE token_hash = ?1 AND synced_seq < ?2",
            (self.token_hash, seq),
        )?;
        Ok(())
    }
}

/// Lets only signed-in browsers through, and tells the handler which [`Session`] it is.
pub async fn require_session(
    State(app): State<Arc<App>>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let signed_out = || ApiError::new(StatusCode::UNAUTHORIZED, "You are signed out.");
    let token = session_token(request.headers()).ok_or_else(signed_out)?;
    let token_hash = hash_token(token);
    let expiry = app.db.call(move |conn| expiry(conn, token_hash)).await?;
    expiry.ok_or_else(signed_out)?;
    request.extensions_mut().insert(Session { token_hash });
    Ok(next.run(request).await)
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

    let password_hash = hash_password(&password)?;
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
    if !is_password(&password, &password_hash)? {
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

/// When the session ends, or `None` if there is no such session.
fn expiry(conn: &Connection, token_hash: [u8; 32]) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT expires_at FROM session WHERE token_hash = ?1 AND expires_at > ?2",
        (token_hash, unix_now()),
        |row| row.get(0),
    )
    .optional()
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
    // Read one by one, because a cookie of another app may not be valid text.
    let cookies = headers.get(header::COOKIE)?.as_bytes();
    cookies.split(|byte| *byte == b';').find_map(|cookie| {
        let cookie = str::from_utf8(cookie.trim_ascii()).ok()?;
        cookie.strip_prefix(COOKIE)?.strip_prefix('=')
    })
}

/// Counts what happens in a minute.
#[derive(Default)]
pub struct RateLimit {
    window_start: Option<Instant>,
    attempts: u32,
}

impl RateLimit {
    /// Counts an attempt, or returns how long to wait before the next one.
    pub fn attempt(&mut self, now: Instant, max: u32) -> Result<(), Duration> {
        let start = match self.window_start {
            Some(start) if now < start + WINDOW => start,
            _ => {
                self.attempts = 0;
                *self.window_start.insert(now)
            }
        };
        if self.attempts >= max {
            return Err(start + WINDOW - now);
        }
        self.attempts += 1;
        Ok(())
    }
}

/// Limits attempts to guess the password or the setup code. There is one limit for everybody:
/// behind a reverse proxy all requests come from the same address. So somebody who keeps guessing
/// can keep the owner from signing in, but sessions that exist keep working.
///
/// Call this before checking a secret, so that parallel requests cannot exceed the limit.
fn count_attempt(app: &App) -> Result<(), ApiError> {
    lock(&app.rate_limit)
        .attempt(Instant::now(), ATTEMPTS_PER_WINDOW)
        .map_err(|wait| ApiError::too_many_attempts(wait.as_secs() + 1))
}

/// Hashes on the server's only thread on purpose. It takes about 20 ms, a few times a minute at most,
/// and needs 19 MiB. On other threads, glibc could keep that much memory for each of them.
fn hash_password(password: &str) -> anyhow::Result<String> {
    let hash = Argon2::default().hash_password(password.as_bytes());
    give_memory_back();
    Ok(hash?.to_string())
}

/// See [`hash_password`].
fn is_password(password: &str, password_hash: &str) -> anyhow::Result<bool> {
    let password_hash = PasswordHash::new(password_hash)?;
    let verified = Argon2::default().verify_password(password.as_bytes(), &password_hash);
    give_memory_back();
    match verified {
        Ok(()) => Ok(true),
        Err(password_hash::Error::PasswordInvalid) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// glibc keeps what was freed for the next time. The memory of a password hash would stay with Piggy until it
/// stops, and is more than everything else together. macOS takes it back by itself when it runs short.
fn give_memory_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it only touches memory that is free, and can be called at any time.
    unsafe {
        libc::malloc_trim(0);
    }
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

/// 64 characters that nobody can guess.
pub fn new_token() -> anyhow::Result<String> {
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

pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token).into()
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_opens_again_after_the_window() {
        let mut limit = RateLimit::default();
        let start = Instant::now();
        for _ in 0..5 {
            assert_eq!(limit.attempt(start, 5), Ok(()));
        }
        let later = start + Duration::from_secs(20);
        assert_eq!(limit.attempt(later, 5), Err(Duration::from_secs(40)));
        assert_eq!(limit.attempt(start + WINDOW, 5), Ok(()));
    }

    #[test]
    fn setup_code_can_be_typed_in_any_case_and_without_the_dash() {
        let code = new_setup_code().unwrap();
        assert_eq!(code.len(), 9);
        let typed = format!(" {} ", code.replace('-', "").to_lowercase());
        assert_eq!(normalize_code(&typed), normalize_code(&code));
    }
}
