//! The pictures of a page in its form: the saved ones, and what an upload will look like.

use base64ct::{Base64, Encoding};
use laravel::http::UploadedFile;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::actions::status_images;
use crate::http::handlers::status;
use crate::models::{ImageKind, StatusPage, StatusPageImage, StatusPagePolicy, User};

#[derive(Deserialize)]
pub struct File {
    /// The image's version with `.png`.
    file: String,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    status_page: StatusPage,
    Params(File { file }): Params<File>,
) -> laravel::Result<Response> {
    user.authorize(StatusPagePolicy::update, &status_page).await?;
    let version = file.strip_suffix(".png").or_abort(404)?;
    let bytes = StatusPageImage::query()
        .filter(StatusPageImage::status_page_id.eq(status_page.id) & StatusPageImage::version.eq(version))
        .value(StatusPageImage::bytes)
        .await?
        .or_abort(404)?;
    Ok(status::png(bytes))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Upload {
    kind: ImageKind,
    #[validate(
        required.message("Choose a picture."),
        max_kilobytes(1_024).message("Choose a picture of at most 1 MB."),
    )]
    file: UploadedFile,
}

/// Keeps nothing: the form sends the file again when it is saved.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Upload>,
) -> laravel::Result<Json<Value>> {
    user.authorize(StatusPagePolicy::create, ()).await?;
    match status_images::clean(input.kind, input.file.bytes().await?.to_vec()).await? {
        Ok(image) => Ok(Json(json!({
            "kind": input.kind,
            "src": format!("data:image/png;base64,{}", Base64::encode_string(&image.bytes)),
            "width": image.width,
            "height": image.height,
            "clear_on_light": image.clear_on_light,
            "clear_on_dark": image.clear_on_dark,
        }))),
        Err(refused) => invalid!(file => refused.to_string()),
    }
}
