//! Projects, as the pages show them.

use laravel::str::Uuid;
use serde::Serialize;

use crate::models::Project;

/// The project a page is about or filtered by.
#[derive(Serialize)]
pub struct ProjectRef {
    pub id: Uuid,
    pub name: String,
}

impl From<&Project> for ProjectRef {
    fn from(project: &Project) -> Self {
        Self {
            id: project.public_id,
            name: project.name.clone(),
        }
    }
}
