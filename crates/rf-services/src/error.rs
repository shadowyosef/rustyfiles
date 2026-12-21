//! One error type for the server, the client and the configuration, and how an
//! API request answers with it.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    /// The HTTP port could not be taken (another program, or an earlier server).
    #[error("port {0} is already in use")]
    PortInUse(u16),
    /// No root folder chosen yet, or it is gone.
    #[error("the shared folder is not there: {0}")]
    NoRoot(String),
    /// A path that would leave the shared folder (`..`, another drive, a symlink out).
    #[error("that path is outside the shared folder")]
    OutsideRoot,
    #[error("not found: {0}")]
    NotFound(String),
    #[error("not a folder: {0}")]
    NotAFolder(String),
    /// The server is read-only and a request wanted to write.
    #[error("the shared folder is read-only")]
    ReadOnly,
    /// A username or a password is missing, and the settings ask for one.
    #[error("a user name and a password must be set before the server starts")]
    NoPassword,
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Other(String),
}

impl From<std::io::Error> for ShareError {
    fn from(e: std::io::Error) -> Self {
        ShareError::Io(e.to_string())
    }
}

impl IntoResponse for ShareError {
    fn into_response(self) -> Response {
        let status = match self {
            ShareError::OutsideRoot | ShareError::ReadOnly => StatusCode::FORBIDDEN,
            ShareError::NotFound(_) | ShareError::NoRoot(_) => StatusCode::NOT_FOUND,
            ShareError::NotAFolder(_) => StatusCode::BAD_REQUEST,
            ShareError::PortInUse(_) | ShareError::NoPassword | ShareError::Other(_) => StatusCode::INTERNAL_SERVER_ERROR,
            ShareError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}
