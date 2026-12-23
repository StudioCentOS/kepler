use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: "validation_error".to_string(),
            message: message.into(),
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            code: "unauthorized".to_string(),
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            code: "forbidden".to_string(),
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "not_found".to_string(),
            message: message.into(),
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            code: "conflict".to_string(),
            message: message.into(),
        }
    }

    /// The part of Kepler that was asked is a plugin nobody turned on.
    pub fn plugin_off(name: &str) -> Self {
        Self {
            code: "plugin_off".to_string(),
            message: format!("The {name} plugin is off. Install it from the Market."),
        }
    }

    /// An outside service refused or did not answer. Its reason is what the person needs.
    pub fn provider(message: impl Into<String>) -> Self {
        Self {
            code: "provider_error".to_string(),
            message: message.into(),
        }
    }

    /// The detail goes to the server log. The caller never sees SQL or driver text.
    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(%error, "internal error");
        Self {
            code: "internal_error".to_string(),
            message: "Internal server error".to_string(),
        }
    }

    /// A Brain write can be refused by the memory defense policy. Its error already contains
    /// only pattern labels and fingerprints, so it is safe to return as a 422.
    pub fn from_brain_error(error: anyhow::Error) -> Self {
        if let Some(blocked) = error.downcast_ref::<crate::brain::defense::MemoryDefenseBlocked>() {
            return Self::validation(blocked.to_string());
        }
        Self::internal(error)
    }

    /// A store failure. Database errors stay generic, like `internal`: the caller never sees
    /// SQL or driver text. Domain errors (a bail in the store) keep their message.
    pub fn from_store_error(error: anyhow::Error) -> Self {
        if let Some(blocked) = error.downcast_ref::<crate::brain::defense::MemoryDefenseBlocked>() {
            return Self::validation(blocked.to_string());
        }
        match error.downcast_ref::<sqlx::Error>() {
            Some(_) => Self::internal(error),
            None => Self::validation(error.to_string()),
        }
    }

    /// The server is well but the feature is not configured. 501, not 500: nothing is broken, and
    /// nothing is invented to fill the gap.
    pub fn not_configured(message: impl Into<String>) -> Self {
        Self {
            code: "not_configured".to_string(),
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.code.as_str() {
            "unauthorized" => StatusCode::UNAUTHORIZED,
            "forbidden" => StatusCode::FORBIDDEN,
            "validation_error" => StatusCode::UNPROCESSABLE_ENTITY,
            "not_found" => StatusCode::NOT_FOUND,
            "conflict" | "plugin_off" => StatusCode::CONFLICT,
            "provider_error" => StatusCode::BAD_GATEWAY,
            "not_configured" => StatusCode::NOT_IMPLEMENTED,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };

        (status, Json(self)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::ApiError;

    #[test]
    fn store_database_errors_stay_generic() {
        let error = ApiError::from_store_error(anyhow::Error::from(sqlx::Error::PoolClosed));
        assert_eq!(error.code, "internal_error");
        assert_eq!(error.message, "Internal server error");
    }

    #[test]
    fn store_domain_errors_keep_their_message() {
        let error = ApiError::from_store_error(anyhow::anyhow!("invalid memory status: bogus"));
        assert_eq!(error.code, "validation_error");
        assert_eq!(error.message, "invalid memory status: bogus");
    }
}
