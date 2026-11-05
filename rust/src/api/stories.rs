use base64::engine::general_purpose;
use base64::Engine;
use flutter_rust_bridge::frb;

#[derive(Debug, thiserror::Error)]
pub enum StoryError {
    #[error("{0}")]
    Operation(String),
    #[error("{0}")]
    InvalidRequest(&'static str),
    #[error("{0}")]
    NotFound(&'static str),
}

impl From<String> for StoryError {
    fn from(error: String) -> Self {
        Self::Operation(error)
    }
}

type StoryResult<T> = Result<T, StoryError>;
type StoryMetadata = (String, String, String, Option<String>, i64, i64);
type StoryFeedEntry = (
    String,
    String,
    String,
    Option<String>,
    i64,
    i64,
    String,
    String,
);
type StoryReply = (String, String, String, i64);

fn story_storage_key(story_id: &str, creator_id: &str) -> StoryResult<[u8; 32]> {
    super::session_storage_key(creator_id, &format!("story:{story_id}"))
        .map_err(StoryError::Operation)
}

fn seal_story_payload(
    story_id: &str,
    creator_id: &str,
    payload: &[u8],
) -> StoryResult<(Vec<u8>, Vec<u8>)> {
    let key = story_storage_key(story_id, creator_id)?;
    let aad = format!("ghost:story:v1:{story_id}:{creator_id}");
    let sealed = crate::crypto::encrypt_payload(&key, payload, aad.as_bytes())
        .map_err(|e| StoryError::Operation(e.to_string()))?;
    Ok((sealed.ciphertext, sealed.nonce))
}

fn seal_story_caption(
    story_id: &str,
    creator_id: &str,
    caption: Option<String>,
) -> StoryResult<Option<String>> {
    let Some(caption) = caption.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let key = story_storage_key(story_id, creator_id)?;
    let aad = format!("ghost:story-caption:v1:{story_id}:{creator_id}");
    let sealed = crate::crypto::encrypt_payload(&key, caption.as_bytes(), aad.as_bytes())
        .map_err(|e| StoryError::Operation(e.to_string()))?;
    let mut bytes = sealed.nonce;
    bytes.extend_from_slice(&sealed.ciphertext);
    Ok(Some(format!(
        "enc1:{}",
        general_purpose::STANDARD.encode(bytes)
    )))
}

fn open_story_caption(story_id: &str, creator_id: &str, caption: Option<String>) -> Option<String> {
    let value = caption?;
    let encoded = value.strip_prefix("enc1:")?;
    let bytes = general_purpose::STANDARD.decode(encoded).ok()?;
    if bytes.len() <= crate::crypto::NONCE_LENGTH {
        return None;
    }
    let key = story_storage_key(story_id, creator_id).ok()?;
    let aad = format!("ghost:story-caption:v1:{story_id}:{creator_id}");
    let plaintext = crate::crypto::decrypt_payload(
        &key,
        &bytes[..crate::crypto::NONCE_LENGTH],
        &bytes[crate::crypto::NONCE_LENGTH..],
        aad.as_bytes(),
    )
    .ok()?;
    String::from_utf8(plaintext).ok()
}

fn create_story_inner(
    media_type: String,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    caption: Option<String>,
    privacy: Option<String>,
) -> StoryResult<String> {
    let creator = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    let _ = nonce;
    let story_id = uuid::Uuid::new_v4().to_string();
    let (sealed_payload, sealed_nonce) =
        seal_story_payload(&story_id, &creator, &encrypted_payload)?;
    let sealed_caption = seal_story_caption(&story_id, &creator, caption)?;
    match privacy {
        Some(privacy) => crate::db::create_story_with_privacy(
            story_id.clone(),
            creator,
            media_type,
            sealed_payload,
            sealed_nonce,
            sealed_caption,
            privacy,
        )?,
        None => crate::db::create_story(
            story_id.clone(),
            creator,
            media_type,
            sealed_payload,
            sealed_nonce,
            sealed_caption,
        )?,
    }
    Ok(story_id)
}

fn get_my_stories_inner() -> StoryResult<Vec<StoryMetadata>> {
    let me = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    let stories = crate::db::get_active_stories(&me)?;
    Ok(stories
        .into_iter()
        .map(
            |(story_id, creator_id, media_type, caption, created_at, expires_at)| {
                (
                    story_id.clone(),
                    creator_id.clone(),
                    media_type,
                    open_story_caption(&story_id, &creator_id, caption),
                    created_at,
                    expires_at,
                )
            },
        )
        .collect())
}

fn get_all_stories_inner() -> StoryResult<Vec<StoryFeedEntry>> {
    crate::db::get_all_active_stories().map_err(Into::into)
}

fn delete_story_inner(story_id: String) -> StoryResult<()> {
    let me = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    crate::db::delete_story(&story_id, &me).map_err(Into::into)
}

fn mark_story_viewed_inner(story_id: String) -> StoryResult<()> {
    let viewer = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    crate::db::mark_story_viewed(&story_id, &viewer).map_err(Into::into)
}

fn get_story_viewers_inner(story_id: String) -> StoryResult<Vec<(String, i64)>> {
    let viewer = super::local_user_id().map_err(StoryError::Operation)?;
    let story =
        crate::db::get_story_by_id(&story_id)?.ok_or(StoryError::NotFound("Story not found"))?;
    if story.1 != viewer {
        return Err(StoryError::InvalidRequest(
            "Only the story creator can view the viewer list",
        ));
    }
    crate::db::get_story_viewers(&story_id).map_err(Into::into)
}

fn mute_story_creator_inner(creator_id: String) -> StoryResult<()> {
    let me = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    crate::db::mute_story_creator(&me, &creator_id).map_err(Into::into)
}

fn unmute_story_creator_inner(creator_id: String) -> StoryResult<()> {
    let me = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    crate::db::unmute_story_creator(&me, &creator_id).map_err(Into::into)
}

fn get_muted_story_creators_inner() -> StoryResult<Vec<String>> {
    let me = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    crate::db::get_muted_story_creators(&me).map_err(Into::into)
}

fn reply_to_story_inner(story_id: String, text: String) -> StoryResult<String> {
    let replier = crate::db::load_profile()?
        .ok_or(StoryError::InvalidRequest("No profile"))?
        .0;
    let story =
        crate::db::get_story_by_id(&story_id)?.ok_or(StoryError::NotFound("Story not found"))?;
    if story.1 != replier {
        let allowed = match story.7.as_str() {
            "public" => true,
            "contacts" => crate::db::get_contacts()?
                .into_iter()
                .any(|(peer_id, _, _, _)| peer_id == story.1),
            _ => false,
        };
        if !allowed {
            return Err(StoryError::InvalidRequest(
                "Not authorized to reply to this story",
            ));
        }
    }
    let reply_id = uuid::Uuid::new_v4().to_string();
    crate::db::create_story_reply(
        reply_id.clone(),
        story_id.clone(),
        replier.clone(),
        text.clone(),
    )?;
    if let Some((_, creator_id, _, _, _, _, _, _, _)) = crate::db::get_story_by_id(&story_id)? {
        if creator_id != replier {
            let conversation_id = format!("conv_{creator_id}");
            let _ = crate::db::ensure_conversation(
                creator_id.clone(),
                Some(format!("[Reply to story {story_id}] {text}")),
                chrono::Utc::now().timestamp_millis(),
            );
            let _ = conversation_id;
        }
    }
    Ok(reply_id)
}

fn get_story_replies_inner(story_id: String) -> StoryResult<Vec<StoryReply>> {
    let viewer = super::local_user_id().map_err(StoryError::Operation)?;
    let story =
        crate::db::get_story_by_id(&story_id)?.ok_or(StoryError::NotFound("Story not found"))?;
    if story.1 != viewer {
        return Err(StoryError::InvalidRequest(
            "Only the story creator can view story replies",
        ));
    }
    crate::db::get_story_replies(&story_id).map_err(Into::into)
}

fn ffi_error(error: StoryError) -> String {
    error.to_string()
}

#[frb]
pub async fn create_story_api(
    media_type: String,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    caption: Option<String>,
) -> Result<String, String> {
    create_story_inner(media_type, encrypted_payload, nonce, caption, None).map_err(ffi_error)
}

#[frb]
pub async fn create_story_with_privacy_api(
    media_type: String,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    caption: Option<String>,
    privacy: String,
) -> Result<String, String> {
    create_story_inner(media_type, encrypted_payload, nonce, caption, Some(privacy))
        .map_err(ffi_error)
}

#[frb]
pub async fn get_my_stories(
) -> Result<Vec<(String, String, String, Option<String>, i64, i64)>, String> {
    get_my_stories_inner().map_err(ffi_error)
}

#[frb]
pub async fn get_all_stories() -> Result<
    Vec<(
        String,
        String,
        String,
        Option<String>,
        i64,
        i64,
        String,
        String,
    )>,
    String,
> {
    get_all_stories_inner().map_err(ffi_error)
}

#[frb]
pub async fn delete_story_api(story_id: String) -> Result<(), String> {
    delete_story_inner(story_id).map_err(ffi_error)
}

#[frb]
pub async fn mark_story_viewed_api(story_id: String) -> Result<(), String> {
    mark_story_viewed_inner(story_id).map_err(ffi_error)
}

#[frb]
pub async fn get_story_viewers_api(story_id: String) -> Result<Vec<(String, i64)>, String> {
    get_story_viewers_inner(story_id).map_err(ffi_error)
}

#[frb]
pub async fn mute_story_creator_api(creator_id: String) -> Result<(), String> {
    mute_story_creator_inner(creator_id).map_err(ffi_error)
}

#[frb]
pub async fn unmute_story_creator_api(creator_id: String) -> Result<(), String> {
    unmute_story_creator_inner(creator_id).map_err(ffi_error)
}

#[frb]
pub async fn get_muted_story_creators_api() -> Result<Vec<String>, String> {
    get_muted_story_creators_inner().map_err(ffi_error)
}

#[frb]
pub async fn reply_to_story_api(story_id: String, text: String) -> Result<String, String> {
    reply_to_story_inner(story_id, text).map_err(ffi_error)
}

#[frb]
pub async fn get_story_replies_api(
    story_id: String,
) -> Result<Vec<(String, String, String, i64)>, String> {
    get_story_replies_inner(story_id).map_err(ffi_error)
}
