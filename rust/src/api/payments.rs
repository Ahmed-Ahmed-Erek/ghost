use flutter_rust_bridge::frb;

#[derive(Debug, thiserror::Error)]
pub enum PaymentError {
    #[error("{0}")]
    Operation(String),
    #[error("{0}")]
    InvalidRequest(&'static str),
    #[error("failed to create invoice")]
    MissingInvoice,
}

impl From<String> for PaymentError {
    fn from(error: String) -> Self {
        Self::Operation(error)
    }
}

type PaymentResult<T> = Result<T, PaymentError>;

#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PaymentInfo {
    pub payment_id: String,
    pub invoice_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub amount: i64,
    pub currency: String,
    pub status: String,
    pub created_at: i64,
    pub completed_at: Option<i64>,
}

fn payment_to_info(payment: crate::payments::Payment) -> PaymentInfo {
    PaymentInfo {
        payment_id: payment.payment_id,
        invoice_id: payment.invoice_id,
        sender_id: payment.sender_id,
        recipient_id: payment.recipient_id,
        amount: payment.amount,
        currency: payment.currency,
        status: payment.status,
        created_at: payment.created_at,
        completed_at: payment.completed_at,
    }
}

fn local_user_id() -> PaymentResult<String> {
    super::local_user_id().map_err(PaymentError::Operation)
}

fn create_invoice_inner(
    recipient_id: String,
    amount: i64,
    currency: String,
) -> PaymentResult<PaymentInfo> {
    if recipient_id.trim() != local_user_id()? {
        return Err(PaymentError::InvalidRequest(
            "Invoices can only be created for the local profile",
        ));
    }
    let (invoice_id, _) = crate::payments::create_invoice(recipient_id, amount, currency)?;
    crate::payments::get_payment_by_invoice(invoice_id)?
        .map(payment_to_info)
        .ok_or(PaymentError::MissingInvoice)
}

fn pay_invoice_inner(invoice_id: String, sender_id: Option<String>) -> PaymentResult<PaymentInfo> {
    let local_id = local_user_id()?;
    if sender_id.as_deref().is_some_and(|id| id.trim() != local_id) {
        return Err(PaymentError::InvalidRequest(
            "Payment sender must match the local profile",
        ));
    }
    Ok(payment_to_info(crate::payments::pay_invoice(
        invoice_id, local_id,
    )?))
}

fn payment_history_inner(
    user_id: Option<String>,
    limit: Option<i64>,
) -> PaymentResult<Vec<PaymentInfo>> {
    let local_id = local_user_id()?;
    if user_id.as_deref().is_some_and(|id| id.trim() != local_id) {
        return Err(PaymentError::InvalidRequest(
            "Payment history is restricted to the local profile",
        ));
    }
    Ok(
        crate::payments::get_payment_history(Some(local_id), limit.unwrap_or(50))?
            .into_iter()
            .map(payment_to_info)
            .collect(),
    )
}

fn payment_by_invoice_inner(invoice_id: String) -> PaymentResult<Option<PaymentInfo>> {
    let local_id = local_user_id()?;
    let payment = crate::payments::get_payment_by_invoice(invoice_id)?;
    if let Some(ref value) = payment {
        if value.sender_id != local_id
            && value.recipient_id != local_id
            && value.sender_id != "pending_payer"
        {
            return Err(PaymentError::InvalidRequest(
                "Payment is not owned by the local profile",
            ));
        }
    }
    Ok(payment.map(payment_to_info))
}

fn stripe_payment_intent_inner(amount: i64, currency: String) -> PaymentResult<String> {
    crate::payments::stripe_create_payment_intent(amount, currency).map_err(Into::into)
}

fn solana_payment_request_inner(recipient: String, amount: i64) -> PaymentResult<String> {
    crate::payments::solana_create_pay_request(recipient, amount).map_err(Into::into)
}

fn submit_settlement_proof_inner(
    invoice_id: String,
    provider: String,
    settlement_ref: String,
) -> PaymentResult<PaymentInfo> {
    let sender = local_user_id()?;
    let payment =
        crate::payments::submit_settlement_proof(invoice_id, sender, provider, settlement_ref)?;
    Ok(payment_to_info(payment))
}

fn confirm_settlement_inner(invoice_id: String) -> PaymentResult<PaymentInfo> {
    let recipient = local_user_id()?;
    Ok(payment_to_info(crate::payments::confirm_settlement(
        invoice_id, recipient,
    )?))
}

fn cancel_invoice_inner(invoice_id: String) -> PaymentResult<PaymentInfo> {
    let requester = local_user_id()?;
    Ok(payment_to_info(crate::payments::cancel_invoice(
        invoice_id, requester, None,
    )?))
}

fn settlement_instructions_inner(invoice_id: String) -> PaymentResult<String> {
    crate::payments::settlement_instructions(invoice_id).map_err(Into::into)
}

#[frb]
pub async fn create_invoice(
    recipient_id: String,
    amount: i64,
    currency: String,
) -> Result<PaymentInfo, String> {
    create_invoice_inner(recipient_id, amount, currency).map_err(|error| error.to_string())
}

#[frb]
pub async fn pay_invoice(
    invoice_id: String,
    sender_id: Option<String>,
) -> Result<PaymentInfo, String> {
    pay_invoice_inner(invoice_id, sender_id).map_err(|error| error.to_string())
}

#[frb]
pub async fn get_payment_history(
    user_id: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<PaymentInfo>, String> {
    payment_history_inner(user_id, limit).map_err(|error| error.to_string())
}

#[frb]
pub async fn get_payment_by_invoice(invoice_id: String) -> Result<Option<PaymentInfo>, String> {
    payment_by_invoice_inner(invoice_id).map_err(|error| error.to_string())
}

#[frb]
pub async fn stripe_create_payment_intent_stub(
    amount: i64,
    currency: String,
) -> Result<String, String> {
    stripe_payment_intent_inner(amount, currency).map_err(|error| error.to_string())
}

#[frb]
pub async fn solana_create_pay_request_stub(
    recipient: String,
    amount: i64,
) -> Result<String, String> {
    solana_payment_request_inner(recipient, amount).map_err(|error| error.to_string())
}

#[frb]
pub async fn submit_settlement_proof(
    invoice_id: String,
    provider: String,
    settlement_ref: String,
) -> Result<PaymentInfo, String> {
    submit_settlement_proof_inner(invoice_id, provider, settlement_ref)
        .map_err(|error| error.to_string())
}

#[frb]
pub async fn confirm_settlement(invoice_id: String) -> Result<PaymentInfo, String> {
    confirm_settlement_inner(invoice_id).map_err(|error| error.to_string())
}

#[frb]
pub async fn cancel_invoice(invoice_id: String) -> Result<PaymentInfo, String> {
    cancel_invoice_inner(invoice_id).map_err(|error| error.to_string())
}

#[frb]
pub async fn settlement_instructions(invoice_id: String) -> Result<String, String> {
    settlement_instructions_inner(invoice_id).map_err(|error| error.to_string())
}
