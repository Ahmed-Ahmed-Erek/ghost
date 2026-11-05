use flutter_rust_bridge::frb;

#[derive(Debug, thiserror::Error)]
pub enum BotError {
    #[error("{0}")]
    Operation(String),
    #[error("{0}")]
    InvalidRequest(&'static str),
}

impl From<String> for BotError {
    fn from(error: String) -> Self {
        Self::Operation(error)
    }
}

type BotResult<T> = Result<T, BotError>;

#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BotCommand {
    pub name: String,
    pub description: String,
    pub permission: String,
}

#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BotInfo {
    pub bot_id: String,
    pub name: String,
    pub token: String,
    pub owner_id: String,
    pub commands: Vec<BotCommand>,
    pub is_active: bool,
}

fn bot_to_info(bot: crate::bot_api::Bot) -> BotInfo {
    BotInfo {
        bot_id: bot.bot_id,
        name: bot.name,
        token: bot.token,
        owner_id: bot.owner_id,
        commands: bot
            .commands
            .into_iter()
            .map(|command| BotCommand {
                name: command.name,
                description: command.description,
                permission: command.permission,
            })
            .collect(),
        is_active: bot.is_active,
    }
}

fn ensure_trusted_bot_sender(sender_id: &str) -> BotResult<()> {
    let local_id = super::local_user_id().map_err(BotError::Operation)?;
    if sender_id.trim() == local_id
        || crate::db::get_contacts()?
            .into_iter()
            .any(|(peer_id, _, _, _)| peer_id == sender_id.trim())
    {
        Ok(())
    } else {
        Err(BotError::InvalidRequest(
            "Bot sender is not a trusted contact",
        ))
    }
}

fn create_bot_inner(name: String, token: Option<String>) -> BotResult<BotInfo> {
    let owner = crate::db::load_profile()?.map(|profile| profile.0);
    Ok(bot_to_info(crate::bot_api::create_bot(name, token, owner)?))
}

fn delete_bot_inner(bot_id: String) -> BotResult<()> {
    let actor = super::local_user_id().map_err(BotError::Operation)?;
    crate::bot_api::delete_bot(bot_id, &actor).map_err(Into::into)
}

fn list_bots_inner() -> BotResult<Vec<BotInfo>> {
    let actor = super::local_user_id().map_err(BotError::Operation)?;
    Ok(crate::bot_api::list_bots(&actor)?
        .into_iter()
        .map(bot_to_info)
        .collect())
}

fn get_bot_commands_inner(bot_id: String) -> BotResult<Vec<BotCommand>> {
    Ok(crate::bot_api::bot_commands(bot_id)?
        .into_iter()
        .map(|command| BotCommand {
            name: command.name,
            description: command.description,
            permission: command.permission,
        })
        .collect())
}

fn set_bot_commands_inner(bot_id: String, commands: Vec<BotCommand>) -> BotResult<()> {
    let actor = super::local_user_id().map_err(BotError::Operation)?;
    let commands = commands
        .into_iter()
        .map(|command| crate::bot_api::Command {
            name: command.name,
            description: command.description,
            permission: command.permission,
        })
        .collect();
    crate::bot_api::set_bot_commands(bot_id, commands, &actor).map_err(Into::into)
}

fn grant_bot_permission_inner(
    bot_id: String,
    user_id: String,
    permission: String,
) -> BotResult<()> {
    let actor = super::local_user_id().map_err(BotError::Operation)?;
    crate::bot_api::grant_bot_permission(bot_id, user_id, permission, &actor).map_err(Into::into)
}

fn revoke_bot_permission_inner(
    bot_id: String,
    user_id: String,
    permission: String,
) -> BotResult<()> {
    let actor = super::local_user_id().map_err(BotError::Operation)?;
    crate::bot_api::revoke_bot_permission(bot_id, user_id, permission, &actor).map_err(Into::into)
}

fn check_bot_permission_inner(
    bot_id: String,
    user_id: String,
    permission: String,
) -> BotResult<bool> {
    crate::bot_api::check_bot_permission(bot_id, user_id, permission).map_err(Into::into)
}

fn handle_bot_message_inner(
    bot_id: String,
    sender_id: String,
    text: String,
    signature_b64: String,
) -> BotResult<String> {
    ensure_trusted_bot_sender(&sender_id)?;
    crate::bot_api::handle_bot_message(bot_id, sender_id, text, signature_b64).map_err(Into::into)
}

fn ffi_error(error: BotError) -> String {
    error.to_string()
}

#[frb]
pub async fn create_bot(name: String, token: Option<String>) -> Result<BotInfo, String> {
    create_bot_inner(name, token).map_err(ffi_error)
}

#[frb]
pub async fn delete_bot(bot_id: String) -> Result<(), String> {
    delete_bot_inner(bot_id).map_err(ffi_error)
}

#[frb]
pub async fn list_bots() -> Result<Vec<BotInfo>, String> {
    list_bots_inner().map_err(ffi_error)
}

#[frb]
pub async fn get_bot_commands(bot_id: String) -> Result<Vec<BotCommand>, String> {
    get_bot_commands_inner(bot_id).map_err(ffi_error)
}

#[frb]
pub async fn set_bot_commands(bot_id: String, commands: Vec<BotCommand>) -> Result<(), String> {
    set_bot_commands_inner(bot_id, commands).map_err(ffi_error)
}

#[frb]
pub async fn grant_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
) -> Result<(), String> {
    grant_bot_permission_inner(bot_id, user_id, permission).map_err(ffi_error)
}

#[frb]
pub async fn revoke_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
) -> Result<(), String> {
    revoke_bot_permission_inner(bot_id, user_id, permission).map_err(ffi_error)
}

#[frb]
pub async fn check_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
) -> Result<bool, String> {
    check_bot_permission_inner(bot_id, user_id, permission).map_err(ffi_error)
}

#[frb]
pub async fn handle_bot_message(
    bot_id: String,
    sender_id: String,
    text: String,
    signature_b64: String,
) -> Result<String, String> {
    handle_bot_message_inner(bot_id, sender_id, text, signature_b64).map_err(ffi_error)
}

#[frb]
pub async fn handle_bot_message_async(
    bot_id: String,
    sender_id: String,
    text: String,
    signature_b64: String,
) -> Result<String, String> {
    handle_bot_message_inner(bot_id, sender_id, text, signature_b64).map_err(ffi_error)
}
