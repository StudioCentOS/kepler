//! Team members surface (R7): the organization roster the Command Center renders.
//! Node role names map onto the four Rust roles; both spellings are accepted.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::{AuthContext, PublicUser},
    error::ApiError,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/team/members",
            get(list_members).post(create_member),
        )
        .route(
            "/api/v1/team/members/{member_id}",
            axum::routing::patch(patch_member),
        )
}

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_governance(role: crate::auth::Role) -> Result<(), Response> {
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (governance:write required)",
        ))
    }
}

fn map_role(raw: Option<&str>) -> Option<&'static str> {
    match raw?.trim().to_lowercase().as_str() {
        "owner" => Some("owner"),
        "admin" | "tech_lead" => Some("admin"),
        "member" | "devops" | "developer" | "reviewer" => Some("member"),
        "viewer" | "observer" => Some("viewer"),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OrganizationRecord {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TeamRecord {
    pub id: Uuid,
    #[serde(rename = "organizationId")]
    pub organization_id: Uuid,
    pub name: String,
    pub slug: String,
    pub description: String,
    #[serde(rename = "memberIds")]
    pub member_ids: Vec<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TeamMembersResponse {
    pub organization: OrganizationRecord,
    pub teams: Vec<TeamRecord>,
    pub members: Vec<PublicUser>,
}

fn slugify(name: &str) -> String {
    let mapped: String = name
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let trimmed = mapped.trim_matches('-');
    if trimmed.is_empty() {
        "organization".to_string()
    } else {
        trimmed.to_string()
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/team/members",
    tag = "brain",
    responses(
        (status = 200, description = "Organization, teams and members", body = TeamMembersResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_members(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = &context.organization;
    let visible = match super::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible.ids(),
        Err(error) => return error.into_response(),
    };
    let teams: Vec<TeamRecord> = sqlx::query_as::<_, (Uuid, String, DateTime<Utc>)>(
        "SELECT pt.id, p.name, pt.created_at FROM project_teams pt \
         JOIN projects p ON p.id = pt.project_id \
         WHERE pt.organization_id = $1 AND ($2::uuid[] IS NULL OR p.id = ANY($2)) \
         ORDER BY pt.created_at ASC",
    )
    .bind(org.id)
    .bind(visible)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(id, project_name, created_at)| TeamRecord {
        id,
        organization_id: org.id,
        slug: slugify(&project_name),
        name: project_name,
        description: String::new(),
        member_ids: Vec::new(),
        created_at,
    })
    .collect();
    let members = match state.auth.list_public_users(org.id).await {
        Ok(members) => members,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(TeamMembersResponse {
        organization: OrganizationRecord {
            id: org.id,
            name: org.name.clone(),
            slug: slugify(&org.name),
            created_at: org.created_at,
        },
        teams,
        members,
    })
    .into_response()
}

fn str_field(body: &Value, key: &str, max_chars: usize) -> String {
    match body.get(key).and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MemberResponse {
    pub member: PublicUser,
}

async fn audit_member(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    member_id: Uuid,
    details: String,
) {
    crate::audit::audit_best_effort(
        &state.db,
        context.organization.id,
        crate::audit::NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: action.to_string(),
            resource_type: "user".to_string(),
            resource_id: Some(member_id.to_string()),
            outcome: "success",
            details,
        },
    )
    .await;
}

#[utoipa::path(
    post,
    path = "/api/v1/team/members",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `email`, `name`, `password`, `role`."),
    responses(
        (status = 201, description = "Member created", body = MemberResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Email already exists", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let email = str_field(&body, "email", 160).to_lowercase();
    let name = str_field(&body, "name", 120);
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    if email.is_empty() || !email.contains('@') {
        return node_error(StatusCode::BAD_REQUEST, "Valid email is required");
    }
    if name.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Member name must be at least 2 characters",
        );
    }
    if password.chars().count() < 10 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Initial password must be at least 10 characters",
        );
    }
    let Some(role) = map_role(body.get("role").and_then(Value::as_str)) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid RBAC role");
    };
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE email = $1)")
        .bind(&email)
        .fetch_one(&state.db)
        .await
        .unwrap_or(false);
    if exists {
        return node_error(
            StatusCode::CONFLICT,
            "A member with this email already exists",
        );
    }
    let password_hash = match crate::auth::hash_password(password) {
        Ok(hash) => hash,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let user_id = Uuid::new_v4();
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let inserted = sqlx::query(
        "INSERT INTO users (id, email, password_hash, name, status) \
         VALUES ($1, $2, $3, $4, 'active')",
    )
    .bind(user_id)
    .bind(&email)
    .bind(&password_hash)
    .bind(&name)
    .execute(&mut *tx)
    .await;
    if let Err(error) = inserted {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) =
        sqlx::query("INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)")
            .bind(context.organization.id)
            .bind(user_id)
            .bind(role)
            .execute(&mut *tx)
            .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    let member = match state.auth.public_user(user_id).await {
        Ok(Some(member)) => member,
        Ok(None) => return node_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load member."),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    audit_member(
        &state,
        &context,
        "team:member_add",
        user_id,
        format!("Added {email} with role \"{role}\""),
    )
    .await;
    (StatusCode::CREATED, Json(MemberResponse { member })).into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/team/members/{member_id}",
    tag = "brain",
    params(("member_id" = String, Path, description = "Member identifier")),
    request_body(content = serde_json::Value, description = "Fields: `role`, `status`."),
    responses(
        (status = 200, description = "Member updated", body = MemberResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Member not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let org = context.organization.id;
    let Ok(member_uuid) = member_id.trim().parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Member not found");
    };
    let member_row: Option<(String, String)> = sqlx::query_as(
        "SELECT u.email, u.status FROM users u \
         JOIN memberships m ON m.user_id = u.id \
         WHERE m.organization_id = $1 AND u.id = $2",
    )
    .bind(org)
    .bind(member_uuid)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None);
    let Some((email, current_status)) = member_row else {
        return node_error(StatusCode::NOT_FOUND, "Member not found");
    };
    let new_role = map_role(body.get("role").and_then(Value::as_str));
    let new_status = match body.get("status").and_then(Value::as_str) {
        Some("active") => Some("active"),
        Some("suspended") => Some("suspended"),
        _ => None,
    };
    if let Some(role) = new_role {
        if let Err(error) = sqlx::query(
            "UPDATE memberships SET role = $3 WHERE organization_id = $1 AND user_id = $2",
        )
        .bind(org)
        .bind(member_uuid)
        .bind(role)
        .execute(&state.db)
        .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    if let Some(status) = new_status {
        if let Err(error) = sqlx::query("UPDATE users SET status = $2 WHERE id = $1")
            .bind(member_uuid)
            .bind(status)
            .execute(&state.db)
            .await
        {
            return ApiError::internal(error).into_response();
        }
        if status == "suspended" {
            if let Err(error) = state.auth.revoke_user_sessions(member_uuid).await {
                tracing::warn!(%error, "failed to revoke suspended member sessions");
            }
        }
    }
    let member = match state.auth.public_user(member_uuid).await {
        Ok(Some(member)) => member,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Member not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let effective_status = new_status.unwrap_or(current_status.as_str());
    audit_member(
        &state,
        &context,
        "team:member_update",
        member_uuid,
        format!(
            "Updated {email} (role={}, status={effective_status})",
            member.role
        ),
    )
    .await;
    Json(MemberResponse { member }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_roles_map_onto_rust_roles() {
        assert_eq!(map_role(Some("owner")), Some("owner"));
        assert_eq!(map_role(Some("tech_lead")), Some("admin"));
        assert_eq!(map_role(Some("devops")), Some("member"));
        assert_eq!(map_role(Some("reviewer")), Some("member"));
        assert_eq!(map_role(Some("observer")), Some("viewer"));
        assert_eq!(map_role(Some("member")), Some("member"));
        assert_eq!(map_role(Some("wizard")), None);
        assert_eq!(map_role(None), None);
    }
}
