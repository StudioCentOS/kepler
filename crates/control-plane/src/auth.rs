use argon2::{password_hash::SaltString, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

/// How long a session lasts after its last use. A person stays signed in until they sign out, so
/// every request that finds the session more than a day old pushes its end out again.
pub const SESSION_DAYS: i64 = 30;
/// A session never outlives this many days from sign-in, however often it is used: a token stolen
/// once cannot be kept alive for ever, and the person signs in again twice a year.
pub const SESSION_MAX_DAYS: i64 = 180;

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct Organization {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

/// The user shape the Command Center renders. `created_at` rides along for the Rust API
/// clients that already read it; both spellings carry the same instant during the transition.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublicUser {
    pub id: Uuid,
    #[serde(rename = "organizationId")]
    pub organization_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: String,
    #[serde(rename = "teamIds")]
    pub team_ids: Vec<String>,
    pub status: String,
    pub created_at: DateTime<Utc>,
    #[serde(rename = "createdAt")]
    pub created_at_camel: DateTime<Utc>,
    #[serde(rename = "lastLoginAt", skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<DateTime<Utc>>,
}

#[derive(Debug, sqlx::FromRow)]
struct PublicUserRow {
    id: Uuid,
    email: String,
    created_at: DateTime<Utc>,
    name: String,
    status: String,
    last_login_at: Option<DateTime<Utc>>,
    organization_id: Uuid,
    role: String,
}

impl PublicUserRow {
    fn into_public(self) -> PublicUser {
        PublicUser {
            id: self.id,
            organization_id: self.organization_id,
            email: self.email,
            name: self.name,
            role: self.role,
            team_ids: Vec::new(),
            status: self.status,
            created_at: self.created_at,
            created_at_camel: self.created_at,
            last_login_at: self.last_login_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct TeamInvite {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    #[serde(rename = "invitedByUserId")]
    pub invited_by_user_id: Uuid,
    #[serde(rename = "invitedByEmail")]
    pub invited_by_email: String,
    pub status: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: DateTime<Utc>,
    #[serde(rename = "acceptedAt", skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct ServiceToken {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub role: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct ServiceTokenContext {
    pub token_id: Uuid,
    pub organization: Organization,
    pub role: String,
}

#[derive(Debug, sqlx::FromRow)]
struct ServiceTokenContextRow {
    token_id: Uuid,
    organization_id: Uuid,
    organization_name: String,
    organization_created_at: DateTime<Utc>,
    role: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimError {
    AlreadyInitialized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteError {
    Invalid,
    Expired,
    EmailExists,
}

#[derive(Debug)]
pub enum GoogleSignInOutcome {
    Authenticated(AuthContext, String),
    NotAllowed,
}

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: User,
    pub organization: Organization,
    pub role: Role,
    /// A program Kepler started for this person, not the person: it never sees a private project.
    pub agent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Role {
    Owner,
    Admin,
    Member,
    Viewer,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::Member => "member",
            Role::Viewer => "viewer",
        }
    }

    pub fn can_create_project(&self) -> bool {
        matches!(self, Role::Owner | Role::Admin | Role::Member)
    }

    pub fn can_manage_members(&self) -> bool {
        matches!(self, Role::Owner | Role::Admin)
    }
}

#[derive(Debug, sqlx::FromRow)]
struct AuthContextRow {
    user_id: Uuid,
    email: String,
    user_created_at: DateTime<Utc>,
    organization_id: Uuid,
    organization_name: String,
    organization_created_at: DateTime<Utc>,
    role: String,
    session_expires_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct AuthStore {
    pool: PgPool,
}

impl AuthStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn register(
        &self,
        email: &str,
        password: &str,
    ) -> anyhow::Result<(User, Organization)> {
        let email = email.trim().to_lowercase();

        if email.is_empty() || !email.contains('@') {
            anyhow::bail!("invalid email");
        }

        if password.len() < 8 {
            anyhow::bail!("password must be at least 8 characters");
        }

        let existing = sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE email = $1")
            .bind(&email)
            .fetch_optional(&self.pool)
            .await?;

        if existing.is_some() {
            anyhow::bail!("email already registered");
        }

        let password_hash = hash_password(password)?;
        let mut transaction = self.pool.begin().await?;

        let display_name = email
            .split('@')
            .next()
            .map(str::trim)
            .filter(|local| !local.is_empty())
            .unwrap_or("Owner");
        let user = sqlx::query_as::<_, User>(
            "INSERT INTO users (email, password_hash, name) VALUES ($1, $2, $3) RETURNING id, email, created_at",
        )
        .bind(&email)
        .bind(&password_hash)
        .bind(display_name)
        .fetch_one(&mut *transaction)
        .await?;

        let organization = sqlx::query_as::<_, Organization>(
            "INSERT INTO organizations (name) VALUES ($1) RETURNING id, name, created_at",
        )
        .bind(format!("{} organization", email))
        .fetch_one(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')",
        )
        .bind(organization.id)
        .bind(user.id)
        .execute(&mut *transaction)
        .await?;

        crate::governance::seed_policies_tx(&mut transaction, organization.id).await?;

        transaction.commit().await?;

        Ok((user, organization))
    }

    pub async fn login(&self, email: &str, password: &str) -> anyhow::Result<String> {
        let email = email.trim().to_lowercase();

        let user =
            sqlx::query_as::<_, User>("SELECT id, email, created_at FROM users WHERE email = $1")
                .bind(&email)
                .fetch_optional(&self.pool)
                .await?;

        let user = user.ok_or_else(|| anyhow::anyhow!("invalid credentials"))?;

        let password_hash =
            sqlx::query_scalar::<_, String>("SELECT password_hash FROM users WHERE id = $1")
                .bind(user.id)
                .fetch_one(&self.pool)
                .await?;

        if !verify_password(password, &password_hash)? {
            anyhow::bail!("invalid credentials");
        }

        // Accounts imported from the Node store still carry scrypt hashes. A successful login
        // is the one moment the plaintext exists, so upgrade the stored hash to argon2 then.
        let now = Utc::now();
        if password_hash.starts_with("scrypt:") {
            let upgraded = hash_password(password)?;
            sqlx::query("UPDATE users SET password_hash = $2, last_login_at = $3 WHERE id = $1")
                .bind(user.id)
                .bind(&upgraded)
                .bind(now)
                .execute(&self.pool)
                .await?;
        } else {
            sqlx::query("UPDATE users SET last_login_at = $2 WHERE id = $1")
                .bind(user.id)
                .bind(now)
                .execute(&self.pool)
                .await?;
        }

        let (token, _) = self.create_session(user.id).await?;
        Ok(token)
    }

    /// Signs in a verified Google address. Existing users keep their organization and role;
    /// a new address is created only when `allow_new` is true, joining the oldest organization
    /// with members as `member` (or creating the first organization as `owner`).
    pub async fn google_sign_in(
        &self,
        email: &str,
        name: Option<&str>,
        allow_new: bool,
    ) -> anyhow::Result<GoogleSignInOutcome> {
        let email = email.trim().to_lowercase();
        if email.is_empty() || !email.contains('@') {
            anyhow::bail!("invalid email");
        }
        let existing: Option<(Uuid, String)> =
            sqlx::query_as("SELECT id, status FROM users WHERE email = $1")
                .bind(&email)
                .fetch_optional(&self.pool)
                .await?;
        if let Some((user_id, status)) = existing {
            if status != "active" {
                anyhow::bail!("account is suspended");
            }
            sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
                .bind(user_id)
                .execute(&self.pool)
                .await?;
            let (token, _) = self.create_session(user_id).await?;
            let context = self
                .authenticate(&token)
                .await?
                .ok_or_else(|| anyhow::anyhow!("failed to resolve Google session"))?;
            return Ok(GoogleSignInOutcome::Authenticated(context, token));
        }
        if !allow_new {
            return Ok(GoogleSignInOutcome::NotAllowed);
        }

        let password_hash = hash_password(&generate_token())?;
        let display_name = name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(100).collect::<String>())
            .unwrap_or_else(|| {
                email
                    .split('@')
                    .next()
                    .map(str::trim)
                    .filter(|local| !local.is_empty())
                    .unwrap_or("Member")
                    .to_string()
            });
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(77032)")
            .execute(&mut *transaction)
            .await?;
        let existing_org = sqlx::query_as::<_, Organization>(
            r#"
            SELECT o.id, o.name, o.created_at FROM organizations o
            WHERE EXISTS (SELECT 1 FROM memberships m WHERE m.organization_id = o.id)
            ORDER BY o.created_at
            LIMIT 1
            "#,
        )
        .fetch_optional(&mut *transaction)
        .await?;
        let (organization, role) = match existing_org {
            Some(organization) => (organization, "member"),
            None => {
                let organization = sqlx::query_as::<_, Organization>(
                    "INSERT INTO organizations (name) VALUES ($1) RETURNING id, name, created_at",
                )
                .bind(format!("{} organization", email))
                .fetch_one(&mut *transaction)
                .await?;
                crate::governance::seed_policies_tx(&mut transaction, organization.id).await?;
                (organization, "owner")
            }
        };
        let user = sqlx::query_as::<_, User>(
            "INSERT INTO users (email, password_hash, name, status, last_login_at) \
             VALUES ($1, $2, $3, 'active', now()) RETURNING id, email, created_at",
        )
        .bind(&email)
        .bind(&password_hash)
        .bind(&display_name)
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query("INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)")
            .bind(organization.id)
            .bind(user.id)
            .bind(role)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        let (token, _) = self.create_session(user.id).await?;
        let context = self
            .authenticate(&token)
            .await?
            .ok_or_else(|| anyhow::anyhow!("failed to resolve Google session"))?;
        Ok(GoogleSignInOutcome::Authenticated(context, token))
    }

    async fn create_session(&self, user_id: Uuid) -> anyhow::Result<(String, DateTime<Utc>)> {
        let token = generate_token();
        let token_hash = hash_token(&token);
        let expires_at = Utc::now() + Duration::days(SESSION_DAYS);

        sqlx::query("INSERT INTO sessions (user_id, token_hash, expires_at) VALUES ($1, $2, $3)")
            .bind(user_id)
            .bind(&token_hash)
            .bind(expires_at)
            .execute(&self.pool)
            .await?;

        Ok((token, expires_at))
    }

    pub async fn user_count(&self) -> anyhow::Result<i64> {
        Ok(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
            .fetch_one(&self.pool)
            .await?)
    }

    /// The public user shape the Command Center renders (its `UserPublic` type).
    pub async fn public_user(&self, user_id: Uuid) -> anyhow::Result<Option<PublicUser>> {
        sqlx::query_as::<_, PublicUserRow>(
            r#"
            SELECT u.id, u.email, u.created_at, u.name, u.status, u.last_login_at,
                   m.organization_id, m.role
            FROM users u
            JOIN memberships m ON m.user_id = u.id
            WHERE u.id = $1
            ORDER BY m.created_at
            LIMIT 1
            "#,
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|row| Ok::<PublicUser, anyhow::Error>(row.into_public()))
        .transpose()
    }

    /// Every public user of one organization, for the team roster surface.
    pub async fn list_public_users(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<PublicUser>> {
        let rows = sqlx::query_as::<_, PublicUserRow>(
            r#"
            SELECT u.id, u.email, u.created_at, u.name, u.status, u.last_login_at,
                   m.organization_id, m.role
            FROM users u
            JOIN memberships m ON m.user_id = u.id
            WHERE m.organization_id = $1
            ORDER BY u.created_at ASC, u.id ASC
            "#,
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(PublicUserRow::into_public).collect())
    }

    /// Drops every session of a user (Node `revokeAllForUser` on suspension).
    pub async fn revoke_user_sessions(&self, user_id: Uuid) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1")
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// First-run owner creation, the Node workspace claim: refused once any account exists.
    pub async fn claim(
        &self,
        email: &str,
        name: &str,
        password: &str,
        organization_name: &str,
    ) -> anyhow::Result<Result<(AuthContext, String, DateTime<Utc>), ClaimError>> {
        let email = email.trim().to_lowercase();
        let name = name.trim();
        let org_name = if organization_name.trim().is_empty() {
            "Workspace"
        } else {
            organization_name.trim()
        };
        let password_hash = hash_password(password)?;

        let mut transaction = self.pool.begin().await?;
        // Two first-run claims racing must not both win.
        sqlx::query("SELECT pg_advisory_xact_lock(77031)")
            .execute(&mut *transaction)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut *transaction)
            .await?;
        if count > 0 {
            return Ok(Err(ClaimError::AlreadyInitialized));
        }

        let organization = sqlx::query_as::<_, Organization>(
            "INSERT INTO organizations (name) VALUES ($1) RETURNING id, name, created_at",
        )
        .bind(org_name)
        .fetch_one(&mut *transaction)
        .await?;
        let user = sqlx::query_as::<_, User>(
            "INSERT INTO users (email, password_hash, name, status, last_login_at) \
             VALUES ($1, $2, $3, 'active', now()) RETURNING id, email, created_at",
        )
        .bind(&email)
        .bind(&password_hash)
        .bind(name)
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query(
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')",
        )
        .bind(organization.id)
        .bind(user.id)
        .execute(&mut *transaction)
        .await?;
        crate::governance::seed_policies_tx(&mut transaction, organization.id).await?;
        transaction.commit().await?;

        let (token, expires_at) = self.create_session(user.id).await?;
        let context = self
            .authenticate(&token)
            .await?
            .ok_or_else(|| anyhow::anyhow!("failed to resolve claimed session"))?;
        Ok(Ok((context, token, expires_at)))
    }

    pub async fn create_invite(
        &self,
        organization_id: Uuid,
        invited_by: Uuid,
        invited_by_email: &str,
        email: &str,
        role: Role,
        ttl_hours: i64,
    ) -> anyhow::Result<(TeamInvite, String)> {
        let raw_token = format!("kpi_{}", generate_token());
        let invite = sqlx::query_as::<_, TeamInvite>(
            r#"
            INSERT INTO team_invites
                (organization_id, email, role, invited_by_user_id, invited_by_email, status, token_hash, expires_at)
            VALUES ($1, $2, $3, $4, $5, 'pending', $6, now() + ($7::int * INTERVAL '1 hour'))
            RETURNING id, email, role, invited_by_user_id, invited_by_email, status, expires_at, accepted_at, created_at
            "#,
        )
        .bind(organization_id)
        .bind(email)
        .bind(role.as_str())
        .bind(invited_by)
        .bind(invited_by_email)
        .bind(hash_token(&raw_token))
        .bind(ttl_hours as i32)
        .fetch_one(&self.pool)
        .await?;
        Ok((invite, raw_token))
    }

    pub async fn list_invites(&self, organization_id: Uuid) -> anyhow::Result<Vec<TeamInvite>> {
        sqlx::query(
            "UPDATE team_invites SET status = 'expired' \
             WHERE organization_id = $1 AND status = 'pending' AND expires_at <= now()",
        )
        .bind(organization_id)
        .execute(&self.pool)
        .await?;
        Ok(sqlx::query_as::<_, TeamInvite>(
            r#"
            SELECT id, email, role, invited_by_user_id, invited_by_email, status, expires_at, accepted_at, created_at
            FROM team_invites
            WHERE organization_id = $1
            ORDER BY created_at DESC
            "#,
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn revoke_invite(
        &self,
        organization_id: Uuid,
        invite_id: Uuid,
    ) -> anyhow::Result<bool> {
        let result = sqlx::query(
            "UPDATE team_invites SET status = 'revoked' WHERE id = $1 AND organization_id = $2",
        )
        .bind(invite_id)
        .bind(organization_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Accepts an invite token: creates the account in the invite's organization and opens a
    /// session, exactly like the Node acceptance endpoint did.
    pub async fn accept_invite(
        &self,
        raw_token: &str,
        name: &str,
        password: &str,
    ) -> anyhow::Result<Result<(AuthContext, String, DateTime<Utc>), InviteError>> {
        let token_hash = hash_token(raw_token);
        let invite = sqlx::query_as::<_, TeamInvite>(
            r#"
            SELECT id, email, role, invited_by_user_id, invited_by_email, status, expires_at, accepted_at, created_at
            FROM team_invites WHERE token_hash = $1
            "#,
        )
        .bind(&token_hash)
        .fetch_optional(&self.pool)
        .await?;

        let invite = match invite {
            Some(invite) if invite.status == "pending" => invite,
            _ => return Ok(Err(InviteError::Invalid)),
        };
        if invite.expires_at <= Utc::now() {
            sqlx::query("UPDATE team_invites SET status = 'expired' WHERE id = $1")
                .bind(invite.id)
                .execute(&self.pool)
                .await?;
            return Ok(Err(InviteError::Expired));
        }
        let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(&invite.email)
            .fetch_optional(&self.pool)
            .await?;
        if existing.is_some() {
            return Ok(Err(InviteError::EmailExists));
        }

        let role = match invite.role.as_str() {
            "admin" => Role::Admin,
            "member" => Role::Member,
            "viewer" => Role::Viewer,
            _ => Role::Member,
        };
        let organization_id: Uuid =
            sqlx::query_scalar("SELECT organization_id FROM team_invites WHERE id = $1")
                .bind(invite.id)
                .fetch_one(&self.pool)
                .await?;

        let password_hash = hash_password(password)?;
        let mut transaction = self.pool.begin().await?;
        let user = sqlx::query_as::<_, User>(
            "INSERT INTO users (email, password_hash, name, status, last_login_at) \
             VALUES ($1, $2, $3, 'active', now()) RETURNING id, email, created_at",
        )
        .bind(&invite.email)
        .bind(&password_hash)
        .bind(name.trim())
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query("INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)")
            .bind(organization_id)
            .bind(user.id)
            .bind(role.as_str())
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "UPDATE team_invites SET status = 'accepted', accepted_at = now() WHERE id = $1",
        )
        .bind(invite.id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let (token, expires_at) = self.create_session(user.id).await?;
        let context = self
            .authenticate(&token)
            .await?
            .ok_or_else(|| anyhow::anyhow!("failed to resolve invite session"))?;
        Ok(Ok((context, token, expires_at)))
    }

    pub async fn create_service_token(
        &self,
        organization_id: Uuid,
        created_by: Uuid,
        name: &str,
        role: &str,
    ) -> anyhow::Result<(ServiceToken, String)> {
        let prefix = if role == "agent" {
            AGENT_TOKEN_PREFIX
        } else {
            RUNNER_TOKEN_PREFIX
        };
        let raw_token = format!("{prefix}{}", generate_token());
        let token = sqlx::query_as::<_, ServiceToken>(
            r#"
            INSERT INTO service_tokens (organization_id, name, role, token_hash, created_by)
            VALUES ($1, $2, $5, $3, $4)
            RETURNING id, organization_id, name, role, created_by, created_at, revoked_at
            "#,
        )
        .bind(organization_id)
        .bind(name)
        .bind(hash_token(&raw_token))
        .bind(created_by)
        .bind(role)
        .fetch_one(&self.pool)
        .await?;
        Ok((token, raw_token))
    }

    pub async fn list_service_tokens(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<ServiceToken>> {
        Ok(sqlx::query_as::<_, ServiceToken>(
            r#"
            SELECT id, organization_id, name, role, created_by, created_at, revoked_at
            FROM service_tokens
            WHERE organization_id = $1
            ORDER BY created_at DESC, id DESC
            "#,
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn revoke_service_token(
        &self,
        organization_id: Uuid,
        token_id: Uuid,
    ) -> anyhow::Result<bool> {
        let result = sqlx::query(
            "UPDATE service_tokens SET revoked_at = now() \
             WHERE id = $1 AND organization_id = $2 AND revoked_at IS NULL",
        )
        .bind(token_id)
        .bind(organization_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// The rights of a CLI started by the server for one turn: the person's own, but never above a
    /// member, so it cannot manage people or billing.
    async fn delegated_context(
        &self,
        user: Uuid,
        organization: Uuid,
    ) -> anyhow::Result<Option<AuthContext>> {
        let row = sqlx::query_as::<_, AuthContextRow>(
            r#"
            SELECT
                u.id AS user_id,
                u.email,
                u.created_at AS user_created_at,
                o.id AS organization_id,
                o.name AS organization_name,
                o.created_at AS organization_created_at,
                m.role,
                now() AS session_expires_at
            FROM users u
            JOIN memberships m ON m.user_id = u.id
            JOIN organizations o ON o.id = m.organization_id
            WHERE u.id = $1 AND o.id = $2
            LIMIT 1
            "#,
        )
        .bind(user)
        .bind(organization)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let role = match row.role.as_str() {
            "owner" | "admin" | "member" => Role::Member,
            "viewer" => Role::Viewer,
            _ => return Ok(None),
        };
        Ok(Some(AuthContext {
            user: User {
                id: row.user_id,
                email: row.email,
                created_at: row.user_created_at,
            },
            organization: Organization {
                id: row.organization_id,
                name: row.organization_name,
                created_at: row.organization_created_at,
            },
            role,
            agent: true,
        }))
    }

    pub async fn authenticate_service_token(
        &self,
        token: &str,
    ) -> anyhow::Result<Option<ServiceTokenContext>> {
        let token_hash = hash_token(token);
        let row = sqlx::query_as::<_, ServiceTokenContextRow>(
            r#"
            SELECT
                st.id AS token_id,
                o.id AS organization_id,
                o.name AS organization_name,
                o.created_at AS organization_created_at,
                st.role
            FROM service_tokens st
            JOIN organizations o ON o.id = st.organization_id
            WHERE st.token_hash = $1 AND st.revoked_at IS NULL
            "#,
        )
        .bind(&token_hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| ServiceTokenContext {
            token_id: row.token_id,
            organization: Organization {
                id: row.organization_id,
                name: row.organization_name,
                created_at: row.organization_created_at,
            },
            role: row.role,
        }))
    }

    /// The agents of a machine: the rights of an agent of the person who made the token, and the name of the
    /// machine. `None` is not such a token, or one revoked. Only the Roadmap accepts it.
    pub(crate) async fn authenticate_agent_token(
        &self,
        token: &str,
    ) -> anyhow::Result<Option<(AuthContext, String)>> {
        if !token.starts_with(AGENT_TOKEN_PREFIX) {
            return Ok(None);
        }
        let found: Option<(Uuid, Uuid, String)> = sqlx::query_as(
            "SELECT created_by, organization_id, name FROM service_tokens \
             WHERE token_hash = $1 AND role = 'agent' AND revoked_at IS NULL AND created_by IS NOT NULL",
        )
        .bind(hash_token(token))
        .fetch_optional(&self.pool)
        .await?;
        let Some((person, organization, machine)) = found else {
            return Ok(None);
        };
        Ok(self
            .delegated_context(person, organization)
            .await?
            .map(|context| (context, machine)))
    }

    /// Whether the person behind this session signed in within the last `minutes`.
    pub async fn signed_in_within(
        &self,
        headers: &axum::http::HeaderMap,
        minutes: i32,
    ) -> anyhow::Result<bool> {
        let Some(token) = crate::api::auth::bearer_token(headers) else {
            return Ok(false);
        };
        let fresh: Option<bool> = sqlx::query_scalar(
            "SELECT created_at > now() - make_interval(mins => $2) FROM sessions WHERE token_hash = $1",
        )
        .bind(hash_token(&token))
        .bind(minutes)
        .fetch_optional(&self.pool)
        .await?;
        Ok(fresh == Some(true))
    }

    pub async fn authenticate(&self, token: &str) -> anyhow::Result<Option<AuthContext>> {
        if let Some((user, organization)) =
            crate::auth_delegated::verify(token, Utc::now().timestamp())
        {
            return self.delegated_context(user, organization).await;
        }
        let token_hash = hash_token(token);

        let row = sqlx::query_as::<_, AuthContextRow>(
            r#"
            SELECT
                u.id AS user_id,
                u.email,
                u.created_at AS user_created_at,
                o.id AS organization_id,
                o.name AS organization_name,
                o.created_at AS organization_created_at,
                m.role,
                s.expires_at AS session_expires_at
            FROM sessions s
            JOIN users u ON u.id = s.user_id
            JOIN memberships m ON m.user_id = u.id
            JOIN organizations o ON o.id = m.organization_id
            WHERE s.token_hash = $1
              AND s.expires_at > now()
              AND s.created_at > now() - make_interval(days => $2)
            ORDER BY m.created_at
            LIMIT 1
            "#,
        )
        .bind(&token_hash)
        .bind(SESSION_MAX_DAYS as i32)
        .fetch_optional(&self.pool)
        .await?;

        let row = match row {
            Some(row) => row,
            None => return Ok(None),
        };

        // Sliding expiry: a session with less than 29 of its 30 days left is pushed out again, so the
        // write happens at most once a day per session and the common request costs no second query.
        // A failed write never fails the request that found the session valid, and the sign-in's own
        // date still ends it (`SESSION_MAX_DAYS`).
        if row.session_expires_at < Utc::now() + Duration::days(SESSION_DAYS - 1) {
            if let Err(error) = sqlx::query(
                "UPDATE sessions SET expires_at = now() + make_interval(days => $2) \
                 WHERE token_hash = $1 AND expires_at > now()",
            )
            .bind(&token_hash)
            .bind(SESSION_DAYS as i32)
            .execute(&self.pool)
            .await
            {
                tracing::warn!(%error, "could not extend the session");
            }
        }

        let role = match row.role.as_str() {
            "owner" => Role::Owner,
            "admin" => Role::Admin,
            "member" => Role::Member,
            "viewer" => Role::Viewer,
            _ => anyhow::bail!("unknown role"),
        };

        Ok(Some(AuthContext {
            user: User {
                id: row.user_id,
                email: row.email,
                created_at: row.user_created_at,
            },
            organization: Organization {
                id: row.organization_id,
                name: row.organization_name,
                created_at: row.organization_created_at,
            },
            role,
            agent: false,
        }))
    }

    pub async fn logout(&self, token: &str) -> anyhow::Result<bool> {
        let token_hash = hash_token(token);

        let result = sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(&token_hash)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    async fn local_account(&self) -> anyhow::Result<Uuid> {
        let email = "local-owner@kepler.local";
        let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(email)
            .fetch_optional(&self.pool)
            .await?;
        let user_id = match existing {
            Some(id) => id,
            None => {
                let random_pw = generate_token();
                let (user, _) = self.register(email, &random_pw).await?;
                user.id
            }
        };
        // The reserved local account greets by role, not by its email prefix.
        sqlx::query("UPDATE users SET name = 'Local' WHERE id = $1 AND name <> 'Local'")
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(user_id)
    }

    /// The app on this computer signs in as the person the server belongs to, so the app and the page show one
    /// account. Before anybody signed up, or after that person left, it is the reserved local account.
    pub async fn issue_desktop_session(&self) -> anyhow::Result<(AuthContext, String)> {
        let owner: Option<Uuid> = sqlx::query_scalar(
            "SELECT o.user_id FROM server_owner o \
             JOIN memberships m ON m.organization_id = o.organization_id AND m.user_id = o.user_id \
             JOIN users u ON u.id = o.user_id \
             WHERE m.role = 'owner' AND u.status = 'active'",
        )
        .fetch_optional(&self.pool)
        .await?;
        let user_id = match owner {
            Some(person) => person,
            None => self.local_account().await?,
        };

        let token = generate_token();
        let token_hash = hash_token(&token);
        let session_id = Uuid::new_v4();
        let now = Utc::now();
        let expires_at = now + Duration::days(SESSION_DAYS);

        sqlx::query(
            "INSERT INTO sessions (id, user_id, token_hash, expires_at, created_at) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(session_id)
        .bind(user_id)
        .bind(&token_hash)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await?;

        let context = self
            .authenticate(&token)
            .await?
            .ok_or_else(|| anyhow::anyhow!("failed to resolve desktop session"))?;

        Ok((context, token))
    }
}

pub(crate) fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    let argon2 = Argon2::default();

    Ok(argon2
        .hash_password(password.as_bytes(), &salt)?
        .to_string())
}

fn verify_password(password: &str, password_hash: &str) -> anyhow::Result<bool> {
    // Accounts imported from the Node store carry its scrypt format; verify those natively
    // and let login upgrade the stored hash to argon2 (see AuthStore::login).
    if let Some(rest) = password_hash.strip_prefix("scrypt:") {
        return Ok(verify_scrypt(password, rest));
    }
    let parsed = PasswordHash::new(password_hash)?;

    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// Verifies the Node store's scrypt formats: `v2:N:r:p:saltHex:hashHex` and the older
/// `v1:saltHex:hashHex` (Node's default parameters). The salt is the hex text's own bytes,
/// because that is what Node passes to crypto.scryptSync.
fn verify_scrypt(password: &str, rest: &str) -> bool {
    let parts: Vec<&str> = rest.split(':').collect();
    let (n, r, p, salt, hash_hex) = match parts.first() {
        Some(&"v2") if parts.len() == 6 => {
            let (Ok(n), Ok(r), Ok(p)) = (
                parts[1].parse::<usize>(),
                parts[2].parse::<usize>(),
                parts[3].parse::<usize>(),
            ) else {
                return false;
            };
            (n, r, p, parts[4], parts[5])
        }
        Some(&"v1") if parts.len() == 3 => (16_384, 8, 1, parts[1], parts[2]),
        _ => return false,
    };
    if n < 16_384
        || !n.is_power_of_two()
        || n > (1 << 20)
        || !(8..=32).contains(&r)
        || !(1..=32).contains(&p)
    {
        return false;
    }
    let Ok(expected) = hex_decode(hash_hex) else {
        return false;
    };
    if !(16..=128).contains(&expected.len()) {
        return false;
    }
    let actual = scrypt_kdf(
        password.as_bytes(),
        salt.as_bytes(),
        n,
        r,
        p,
        expected.len(),
    );
    constant_time_eq(&actual, &expected)
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

pub(crate) fn hex_decode(text: &str) -> Result<Vec<u8>, ()> {
    if text.len() % 2 != 0 {
        return Err(());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = hex_value(pair[0])?;
        let lo = hex_value(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_value(byte: u8) -> Result<u8, ()> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(()),
    }
}

pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.iter().map(|byte| byte ^ 0x36).collect::<Vec<_>>());
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.iter().map(|byte| byte ^ 0x5c).collect::<Vec<_>>());
    outer.update(inner_hash);
    outer.finalize().into()
}

/// PBKDF2-HMAC-SHA256 at one iteration: the only form the scrypt construction uses.
fn pbkdf2_one(password: &[u8], salt: &[u8], dklen: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(dklen);
    let mut block_index = 1u32;
    while out.len() < dklen {
        let mut message = salt.to_vec();
        message.extend_from_slice(&block_index.to_be_bytes());
        out.extend_from_slice(&hmac_sha256(password, &message));
        block_index += 1;
    }
    out.truncate(dklen);
    out
}

fn salsa208(block: &mut [u8; 64]) {
    let mut x = [0u32; 16];
    for (i, word) in x.iter_mut().enumerate() {
        *word = u32::from_le_bytes(block[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
    }
    let original = x;
    macro_rules! quarter {
        ($a:expr, $b:expr, $c:expr, $d:expr) => {{
            x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
            x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
            x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
            x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
        }};
    }
    for _ in 0..4 {
        quarter!(0, 4, 8, 12);
        quarter!(5, 9, 13, 1);
        quarter!(10, 14, 2, 6);
        quarter!(15, 3, 7, 11);
        quarter!(0, 1, 2, 3);
        quarter!(5, 6, 7, 4);
        quarter!(10, 11, 8, 9);
        quarter!(15, 12, 13, 14);
    }
    for (i, word) in x.iter().enumerate() {
        block[i * 4..i * 4 + 4].copy_from_slice(&word.wrapping_add(original[i]).to_le_bytes());
    }
}

fn block_mix(input: &[u8], r: usize) -> Vec<u8> {
    let mut x = [0u8; 64];
    x.copy_from_slice(&input[(2 * r - 1) * 64..2 * r * 64]);
    let mut y = vec![0u8; input.len()];
    for i in 0..2 * r {
        for j in 0..64 {
            x[j] ^= input[i * 64 + j];
        }
        salsa208(&mut x);
        y[i * 64..(i + 1) * 64].copy_from_slice(&x);
    }
    let mut out = vec![0u8; input.len()];
    for i in 0..r {
        out[i * 64..(i + 1) * 64].copy_from_slice(&y[2 * i * 64..(2 * i + 1) * 64]);
        out[(r + i) * 64..(r + i + 1) * 64].copy_from_slice(&y[(2 * i + 1) * 64..(2 * i + 2) * 64]);
    }
    out
}

fn romix(block: &mut [u8], n: usize, r: usize) {
    let width = block.len();
    let mut history = vec![0u8; n * width];
    let mut x = block.to_vec();
    for i in 0..n {
        history[i * width..(i + 1) * width].copy_from_slice(&x);
        x = block_mix(&x, r);
    }
    for _ in 0..n {
        let tail = &x[(2 * r - 1) * 64..(2 * r - 1) * 64 + 8];
        let j = (u64::from_le_bytes(tail.try_into().expect("8 bytes")) % n as u64) as usize;
        for k in 0..width {
            x[k] ^= history[j * width + k];
        }
        x = block_mix(&x, r);
    }
    block.copy_from_slice(&x);
}

fn scrypt_kdf(password: &[u8], salt: &[u8], n: usize, r: usize, p: usize, dklen: usize) -> Vec<u8> {
    let mut mixed = pbkdf2_one(password, salt, p * 128 * r);
    for i in 0..p {
        romix(&mut mixed[i * 128 * r..(i + 1) * 128 * r], n, r);
    }
    pbkdf2_one(password, &mixed, dklen)
}

pub(crate) const RUNNER_TOKEN_PREFIX: &str = "kep_runner_";
const AGENT_TOKEN_PREFIX: &str = "kep_agent_";

fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);

    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());

    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_deterministic() {
        let token = "test-token";
        assert_eq!(hash_token(token), hash_token(token));
    }

    #[test]
    fn viewer_cannot_create_project() {
        assert!(!Role::Viewer.can_create_project());
    }

    #[test]
    fn member_can_create_project() {
        assert!(Role::Member.can_create_project());
    }

    #[test]
    fn admin_can_manage_members() {
        assert!(Role::Admin.can_manage_members());
    }

    #[test]
    fn viewer_cannot_manage_members() {
        assert!(!Role::Viewer.can_manage_members());
    }

    #[test]
    fn password_hash_and_verify_roundtrip() {
        let hash = hash_password("correct-password").unwrap();
        assert!(verify_password("correct-password", &hash).unwrap());
        assert!(!verify_password("wrong-password", &hash).unwrap());
    }

    #[test]
    fn scrypt_matches_rfc7914_vector() {
        let derived = scrypt_kdf(b"", b"", 16, 1, 1, 64);
        let expected = hex_decode(
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906",
        )
        .unwrap();
        assert_eq!(derived, expected);
    }

    /// Generated by Node's crypto.scryptSync with the store's v2 parameters, for the
    /// throwaway password below. This is the exact string an imported account carries.
    const NODE_SCRYPT_FIXTURE: &str = "scrypt:v2:32768:8:1:00112233445566778899aabbccddeeff:de24605660a4b91dbbb44f3ddbd5ddc1c751aa666d79fc221a3a0c0d006fa4de8e9d82de87557bcdf939c7259db99a01755ae1a535f0a398f883b6d2e8bf31e8";

    #[test]
    fn node_scrypt_hashes_verify() {
        assert!(verify_password("correct horse battery staple", NODE_SCRYPT_FIXTURE).unwrap());
        assert!(!verify_password("wrong horse", NODE_SCRYPT_FIXTURE).unwrap());
        assert!(!verify_password("correct horse battery staple", "scrypt:v9:1:2:3").unwrap());
    }
}
