use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Payment {
    pub payment_id: String,
    pub invoice_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub amount: i64,
    pub currency: String,
    /// pending | awaiting_verification | completed | failed | cancelled | expired
    pub status: String,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    /// Settlement metadata (real, no custody): manual | stripe | solana
    pub provider: String,
    pub settlement_ref: Option<String>,
    pub expires_at: i64,
}

/// Invoice lifetime for a fresh invoice (24h). Payers must settle externally
/// and attach proof before expiry; recipients verify outside the app.
pub const INVOICE_TTL_MILLIS: i64 = 24 * 60 * 60 * 1000;
/// Absolute amount ceiling (minor units / lamports / sats depending on currency).
pub const MAX_AMOUNT: i64 = 1_000_000_000_000;

fn normalize_currency(currency: &str) -> Result<String, String> {
    let c = currency.trim().to_uppercase();
    if c.is_empty() {
        return Err("currency cannot be empty".to_string());
    }
    if c.len() > 8 {
        return Err("currency code too long (max 8 chars)".to_string());
    }
    if !c.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err("currency must be alphanumeric".to_string());
    }
    Ok(c)
}

fn normalize_provider(provider: &str) -> Result<String, String> {
    let p = provider.trim().to_lowercase();
    match p.as_str() {
        "manual" | "stripe" | "solana" => Ok(p),
        "" => Ok("manual".to_string()),
        _ => Err("provider must be manual, stripe or solana".to_string()),
    }
}

/// Validate an external settlement reference *format only* — the app never
/// confirms funds. Recipient verifies via Stripe dashboard / Solana explorer.
pub fn validate_settlement_ref(provider: &str, settlement_ref: &str) -> Result<(), String> {
    let p = normalize_provider(provider)?;
    let r = settlement_ref.trim();
    if r.is_empty() {
        return Err("settlement reference required".to_string());
    }
    if r.len() > 256 {
        return Err("settlement reference too long".to_string());
    }
    match p.as_str() {
        "stripe" => {
            // Stripe PaymentIntent IDs look like pi_3O... (24+ alnum). Accept
            // pi_ / ch_ / in_ prefixes; anything else must be attached as manual.
            if r.contains("stub") {
                return Err(
                    "fabricated stub references are rejected — submit the real external ID"
                        .to_string(),
                );
            }
            if !(r.starts_with("pi_") || r.starts_with("ch_") || r.starts_with("in_")) {
                return Err(
                    "stripe reference must start with pi_, ch_ or in_ (from your Stripe dashboard)"
                        .to_string(),
                );
            }
            if r.len() < 8 || !r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("invalid stripe reference format".to_string());
            }
            Ok(())
        }
        "solana" => {
            // Base58 transaction signature, typically 87-88 chars.
            if r.contains("stub") {
                return Err(
                    "fabricated stub references are rejected — submit the real on-chain signature"
                        .to_string(),
                );
            }
            if r.len() < 32 || r.len() > 128 {
                return Err("solana signature has invalid length".to_string());
            }
            if !r
                .chars()
                .all(|c| "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz".contains(c))
            {
                return Err("solana signature must be base58".to_string());
            }
            Ok(())
        }
        _ => {
            // manual: free-form bank / cash receipt reference, non-empty.
            if r.len() < 2 {
                return Err("manual reference too short".to_string());
            }
            Ok(())
        }
    }
}

fn ensure_payments_table() -> Result<(), String> {
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS payments (
            payment_id TEXT PRIMARY KEY,
            invoice_id TEXT UNIQUE NOT NULL,
            sender_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            amount INTEGER NOT NULL,
            currency TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at INTEGER NOT NULL,
            completed_at INTEGER,
            stripe_stub TEXT,
            solana_stub TEXT,
            provider TEXT NOT NULL DEFAULT 'manual',
            settlement_ref TEXT,
            expires_at INTEGER NOT NULL DEFAULT 0,
            verified_at INTEGER
        );",
    )
    .map_err(|e| e.to_string())?;
    // Migrations for installs created before provider/settlement columns.
    for (column, ddl) in [
        (
            "provider",
            "ALTER TABLE payments ADD COLUMN provider TEXT NOT NULL DEFAULT 'manual'",
        ),
        (
            "settlement_ref",
            "ALTER TABLE payments ADD COLUMN settlement_ref TEXT",
        ),
        (
            "expires_at",
            "ALTER TABLE payments ADD COLUMN expires_at INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "verified_at",
            "ALTER TABLE payments ADD COLUMN verified_at INTEGER",
        ),
    ] {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('payments') WHERE name = ?1",
                [column],
                |row| row.get(0),
            )
            .map_err(|error| format!("migrate: {error}"))?;
        if exists == 0 {
            conn.execute(ddl, [])
                .map_err(|error| format!("migrate: {error}"))?;
        }
    }
    // Backfill expiry for legacy rows that predate expires_at.
    {
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE payments SET expires_at=?1 WHERE expires_at=0 OR expires_at IS NULL",
            params![now + INVOICE_TTL_MILLIS],
        )
        .map_err(|error| format!("migrate: {error}"))?;
    }
    Ok(())
}

/// Mark overdue invoices expired (pending / awaiting_verification past expiry).
fn sweep_expired(conn: &rusqlite::Connection, now: i64) {
    let _ = conn.execute(
        "UPDATE payments SET status='expired' WHERE status IN ('pending','awaiting_verification') AND expires_at>0 AND expires_at<?1",
        params![now],
    );
}

fn row_to_payment(row: &rusqlite::Row) -> rusqlite::Result<Payment> {
    Ok(Payment {
        payment_id: row.get(0)?,
        invoice_id: row.get(1)?,
        sender_id: row.get(2)?,
        recipient_id: row.get(3)?,
        amount: row.get(4)?,
        currency: row.get(5)?,
        status: row.get(6)?,
        created_at: row.get(7)?,
        completed_at: row.get(8)?,
        provider: row
            .get::<_, Option<String>>(9)?
            .unwrap_or_else(|| "manual".to_string()),
        settlement_ref: row.get(10)?,
        expires_at: row.get::<_, Option<i64>>(11)?.unwrap_or(0),
    })
}

const PAYMENT_COLS: &str = "payment_id, invoice_id, sender_id, recipient_id, amount, currency, status, created_at, completed_at, provider, settlement_ref, expires_at";

/// Create an invoice: caller is recipient, sender will pay.
/// Returns invoice_id and payment_id. No funds move here — the invoice is a
/// signed-intent record; settlement happens externally (Stripe dashboard,
/// Solana wallet, cash) and is attached as proof later.
pub fn create_invoice(
    recipient_id: String,
    amount: i64,
    currency: String,
) -> Result<(String, String), String> {
    create_invoice_with_options(recipient_id, amount, currency, "manual", None)
}

/// Create an invoice with explicit provider + TTL. `expires_in_millis`
/// defaults to 24h when None.
pub fn create_invoice_with_options(
    recipient_id: String,
    amount: i64,
    currency: String,
    provider: &str,
    expires_in_millis: Option<i64>,
) -> Result<(String, String), String> {
    ensure_payments_table()?;
    let recipient_id = recipient_id.trim().to_string();
    if recipient_id.is_empty() {
        return Err("recipient_id cannot be empty".to_string());
    }
    if amount <= 0 {
        return Err("amount must be positive".to_string());
    }
    if amount > MAX_AMOUNT {
        return Err("amount exceeds maximum".to_string());
    }
    let currency = normalize_currency(&currency)?;
    let provider = normalize_provider(provider)?;
    let ttl = expires_in_millis.unwrap_or(INVOICE_TTL_MILLIS);
    if !(60_000..=30 * 24 * 60 * 60 * 1000).contains(&ttl) {
        return Err("expiry must be between 1 minute and 30 days".to_string());
    }
    let invoice_id = format!("inv_{}", uuid::Uuid::new_v4());
    let payment_id = format!("pay_{}", uuid::Uuid::new_v4());
    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = now + ttl;
    // sender unknown until payer attaches.
    let sender_placeholder = "pending_payer".to_string();

    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO payments (payment_id, invoice_id, sender_id, recipient_id, amount, currency, status, created_at, provider, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?9)",
        params![payment_id, invoice_id, sender_placeholder, recipient_id, amount, currency, now, provider, expires_at],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    crate::db::log_audit("invoice_created", Some(&invoice_id), "info").ok();
    Ok((invoice_id, payment_id))
}

/// Payer step: attach to a pending invoice. Moves pending ->
/// awaiting_verification. Does NOT mark completed — completion requires the
/// recipient to verify the external settlement and call confirm_settlement.
pub fn pay_invoice(invoice_id: String, sender_id: String) -> Result<Payment, String> {
    ensure_payments_table()?;
    let invoice_id = invoice_id.trim().to_string();
    let sender_id = sender_id.trim().to_string();
    if invoice_id.is_empty() || sender_id.is_empty() {
        return Err("invoice_id and sender_id required".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    sweep_expired(&conn, now);
    let (payment_id, recipient_id, amount, currency, status, provider, settlement_ref, expires_at): (
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        i64,
    ) = conn
        .query_row(
            "SELECT payment_id, recipient_id, amount, currency, status, provider, settlement_ref, expires_at FROM payments WHERE invoice_id=?1",
            params![invoice_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get::<_, Option<String>>(5)?.unwrap_or_else(|| "manual".to_string()),
                    row.get(6)?,
                    row.get::<_, Option<i64>>(7)?.unwrap_or(0),
                ))
            },
        )
        .map_err(|_| "invoice not found".to_string())?;
    match status.as_str() {
        "completed" => return Err("invoice already paid".to_string()),
        "cancelled" => return Err("invoice was cancelled".to_string()),
        "failed" => return Err("invoice failed".to_string()),
        "expired" => return Err("invoice expired — ask recipient for a new invoice".to_string()),
        "awaiting_verification" => {
            return Err("payment already submitted — awaiting recipient verification".to_string())
        }
        "pending" => {}
        other => return Err(format!("invoice in unexpected state: {other}")),
    }
    if expires_at > 0 && now > expires_at {
        let _ = conn.execute(
            "UPDATE payments SET status='expired' WHERE invoice_id=?1",
            params![invoice_id],
        );
        return Err("invoice expired — ask recipient for a new invoice".to_string());
    }
    if sender_id == recipient_id {
        return Err("payer and recipient must differ".to_string());
    }
    conn.execute(
        "UPDATE payments SET sender_id=?1, status='awaiting_verification' WHERE invoice_id=?2",
        params![sender_id, invoice_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    crate::db::log_audit("invoice_pay_submitted", Some(&invoice_id), "info").ok();
    Ok(Payment {
        payment_id,
        invoice_id,
        sender_id,
        recipient_id,
        amount,
        currency,
        status: "awaiting_verification".to_string(),
        created_at: now,
        completed_at: None,
        provider,
        settlement_ref,
        expires_at,
    })
}

/// Payer attaches external settlement proof (Stripe PI ID / Solana signature /
/// manual receipt ref). Validates format only; funds are verified outside the app.
pub fn submit_settlement_proof(
    invoice_id: String,
    sender_id: String,
    provider: String,
    settlement_ref: String,
) -> Result<Payment, String> {
    ensure_payments_table()?;
    let invoice_id = invoice_id.trim().to_string();
    let sender_id = sender_id.trim().to_string();
    let provider = normalize_provider(&provider)?;
    let settlement_ref = settlement_ref.trim().to_string();
    validate_settlement_ref(&provider, &settlement_ref)?;
    if invoice_id.is_empty() || sender_id.is_empty() {
        return Err("invoice_id and sender_id required".to_string());
    }
    // Attach payer first (pending -> awaiting_verification), then store proof.
    let mut payment = pay_invoice(invoice_id.clone(), sender_id.clone()).or_else(|e| {
        // If already submitted by the same payer, allow attaching/updating proof.
        if e.contains("awaiting recipient verification") {
            get_payment_by_invoice(invoice_id.clone())?
                .ok_or_else(|| "invoice not found".to_string())
        } else {
            Err(e)
        }
    })?;
    if payment.sender_id != sender_id && payment.sender_id != "pending_payer" {
        return Err("only the payer can attach settlement proof".to_string());
    }
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE payments SET sender_id=?1, provider=?2, settlement_ref=?3, status='awaiting_verification' WHERE invoice_id=?4",
        params![sender_id, provider, settlement_ref, invoice_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    crate::db::log_audit("settlement_proof_submitted", Some(&invoice_id), "info").ok();
    payment.sender_id = sender_id;
    payment.provider = provider;
    payment.settlement_ref = Some(settlement_ref);
    payment.status = "awaiting_verification".to_string();
    Ok(payment)
}

/// Recipient step: verify the external settlement (Stripe dashboard / Solana
/// explorer) then confirm. Only the recipient can complete.
pub fn confirm_settlement(invoice_id: String, recipient_id: String) -> Result<Payment, String> {
    ensure_payments_table()?;
    let invoice_id = invoice_id.trim().to_string();
    let recipient_id = recipient_id.trim().to_string();
    if invoice_id.is_empty() || recipient_id.is_empty() {
        return Err("invoice_id and recipient_id required".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    sweep_expired(&conn, now);
    let payment = conn
        .query_row(
            &format!("SELECT {PAYMENT_COLS} FROM payments WHERE invoice_id=?1"),
            params![invoice_id],
            row_to_payment,
        )
        .map_err(|_| "invoice not found".to_string())?;
    if payment.recipient_id != recipient_id {
        return Err("only the recipient can confirm settlement".to_string());
    }
    match payment.status.as_str() {
        "completed" => return Err("invoice already completed".to_string()),
        "pending" => return Err("no payment submitted yet — payer must pay first".to_string()),
        "expired" | "cancelled" | "failed" => {
            return Err(format!("invoice is {} — cannot confirm", payment.status))
        }
        "awaiting_verification" => {}
        other => return Err(format!("invoice in unexpected state: {other}")),
    }
    conn.execute(
        "UPDATE payments SET status='completed', completed_at=?1, verified_at=?1 WHERE invoice_id=?2",
        params![now, invoice_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    crate::db::log_audit("invoice_settlement_confirmed", Some(&invoice_id), "info").ok();
    let mut out = payment;
    out.status = "completed".to_string();
    out.completed_at = Some(now);
    Ok(out)
}

/// Only the invoice recipient or an already-identified payer may cancel.
/// A pending_payer placeholder is not an identity and must never authorize access.
fn can_cancel_invoice(requester_id: &str, payment: &Payment) -> bool {
    requester_id == payment.recipient_id
        || (payment.sender_id != "pending_payer" && requester_id == payment.sender_id)
}

/// Cancel a pending / awaiting_verification invoice (recipient, or payer before confirm).
pub fn cancel_invoice(
    invoice_id: String,
    requester_id: String,
    reason: Option<String>,
) -> Result<Payment, String> {
    ensure_payments_table()?;
    let invoice_id = invoice_id.trim().to_string();
    let requester_id = requester_id.trim().to_string();
    if invoice_id.is_empty() || requester_id.is_empty() {
        return Err("invoice_id and requester required".to_string());
    }
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let payment = conn
        .query_row(
            &format!("SELECT {PAYMENT_COLS} FROM payments WHERE invoice_id=?1"),
            params![invoice_id],
            row_to_payment,
        )
        .map_err(|_| "invoice not found".to_string())?;
    if payment.status == "completed" {
        return Err("completed invoices cannot be cancelled".to_string());
    }
    if payment.status == "cancelled" {
        return Err("invoice already cancelled".to_string());
    }
    if !can_cancel_invoice(&requester_id, &payment) {
        return Err("only payer or recipient can cancel".to_string());
    }
    let _ = reason;
    conn.execute(
        "UPDATE payments SET status='cancelled' WHERE invoice_id=?1",
        params![invoice_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    crate::db::log_audit("invoice_cancelled", Some(&invoice_id), "info").ok();
    let mut out = payment;
    out.status = "cancelled".to_string();
    Ok(out)
}

/// Build settlement instructions for an invoice — real guidance, never a
/// fabricated success. The payer settles externally, then submits proof.
pub fn settlement_instructions(invoice_id: String) -> Result<String, String> {
    let payment = get_payment_by_invoice(invoice_id.clone())?
        .ok_or_else(|| "invoice not found".to_string())?;
    let json = serde_json::json!({
        "invoice_id": payment.invoice_id,
        "payment_id": payment.payment_id,
        "amount": payment.amount,
        "currency": payment.currency,
        "recipient": payment.recipient_id,
        "provider": payment.provider,
        "status": payment.status,
        "expires_at": payment.expires_at,
        "stub": false,
        "manual_verification_required": true,
        "how_to_settle": match payment.provider.as_str() {
            "stripe" => "Pay this invoice in your Stripe dashboard / payment link, then submit the PaymentIntent ID (pi_...) as settlement proof. The recipient confirms after verifying in Stripe.",
            "solana" => "Send the exact amount from your Solana wallet to the recipient address, then submit the base58 transaction signature as settlement proof. The recipient confirms after verifying on-chain.",
            _ => "Settle externally (bank transfer, cash, etc.), then submit your receipt reference as settlement proof. The recipient confirms after verifying receipt.",
        },
        "qr": format!("ghost_pay://{}?amount={}&currency={}&recipient={}&provider={}", payment.invoice_id, payment.amount, payment.currency, payment.recipient_id, payment.provider),
    });
    Ok(json.to_string())
}

pub fn get_payment_history(user_id: Option<String>, limit: i64) -> Result<Vec<Payment>, String> {
    ensure_payments_table()?;
    let lim = limit.clamp(1, 100);
    let now = chrono::Utc::now().timestamp_millis();
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    sweep_expired(&conn, now);
    if let Some(uid) = user_id
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let mut stmt = conn
            .prepare(&format!("SELECT {PAYMENT_COLS} FROM payments WHERE sender_id=?1 OR recipient_id=?1 ORDER BY created_at DESC LIMIT ?2"))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![uid, lim], row_to_payment)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    } else {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PAYMENT_COLS} FROM payments ORDER BY created_at DESC LIMIT ?1"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![lim], row_to_payment)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }
}

pub fn get_payment_by_invoice(invoice_id: String) -> Result<Option<Payment>, String> {
    ensure_payments_table()?;
    let invoice_id = invoice_id.trim().to_string();
    if invoice_id.is_empty() {
        return Err("invoice_id cannot be empty".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    sweep_expired(&conn, now);
    let res = conn
        .query_row(
            &format!("SELECT {PAYMENT_COLS} FROM payments WHERE invoice_id=?1"),
            params![invoice_id],
            row_to_payment,
        )
        .ok();
    Ok(res)
}

/// Settlement instruction builder (replaces fake PaymentIntent fabricator).
/// Returns real guidance JSON — never a fabricated success. The payer settles
/// externally and submits proof; the recipient confirms after verification.
pub fn stripe_create_payment_intent(amount: i64, currency: String) -> Result<String, String> {
    if amount <= 0 {
        return Err("amount must be positive".to_string());
    }
    if amount > MAX_AMOUNT {
        return Err("amount exceeds maximum".to_string());
    }
    let currency = normalize_currency(&currency)?;
    let json = serde_json::json!({
        "provider": "stripe",
        "amount": amount,
        "currency": currency,
        "status": "manual_verification_required",
        "stub": false,
        "instructions": "Create / pay the matching PaymentIntent in your own Stripe dashboard for this exact amount+currency, then submit the resulting ID (pi_.../ch_.../in_...) via submit_settlement_proof. The app never holds Stripe secrets and never fabricates success.",
    });
    crate::db::log_audit("stripe_settlement_instructions", None, "info").ok();
    Ok(json.to_string())
}

/// Settlement instruction builder (replaces fake Solana signature fabricator).
pub fn solana_create_pay_request(recipient: String, amount: i64) -> Result<String, String> {
    let recipient = recipient.trim().to_string();
    if recipient.is_empty() {
        return Err("recipient required".into());
    }
    if amount <= 0 {
        return Err("amount must be positive".to_string());
    }
    if amount > MAX_AMOUNT {
        return Err("amount exceeds maximum".to_string());
    }
    let req = serde_json::json!({
        "provider": "solana",
        "recipient": recipient,
        "amount": amount,
        "network": "solana-mainnet",
        "status": "manual_verification_required",
        "stub": false,
        "instructions": "Send the exact amount from your own Solana wallet to the recipient, then submit the base58 transaction signature via submit_settlement_proof. Verify on-chain before the recipient confirms.",
    });
    crate::db::log_audit("solana_settlement_instructions", None, "info").ok();
    Ok(req.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_normalization_rejects_bad_codes() {
        assert_eq!(normalize_currency("usd").unwrap(), "USD");
        assert_eq!(normalize_currency(" SOL ").unwrap(), "SOL");
        assert!(normalize_currency("").is_err());
        assert!(normalize_currency("TOOLONGCODE").is_err());
        assert!(normalize_currency("U$D").is_err());
    }

    #[test]
    fn provider_normalization_defaults_manual() {
        assert_eq!(normalize_provider("").unwrap(), "manual");
        assert_eq!(normalize_provider("Stripe").unwrap(), "stripe");
        assert_eq!(normalize_provider("SOLANA").unwrap(), "solana");
        assert!(normalize_provider("paypal").is_err());
    }

    #[test]
    fn stripe_ref_format_validated() {
        assert!(validate_settlement_ref("stripe", "pi_3O123456789abcdef").is_ok());
        assert!(validate_settlement_ref("stripe", "ch_12345678").is_ok());
        // Fake stub IDs and empty refs are rejected.
        assert!(validate_settlement_ref("stripe", "pi_stub_123").is_err());
        assert!(validate_settlement_ref("stripe", "not-a-pi").is_err());
        assert!(validate_settlement_ref("stripe", "").is_err());
    }

    #[test]
    fn solana_ref_must_be_base58() {
        // 88-char base58 signature (no 0, O, I, l).
        let good = "5".repeat(88);
        assert!(validate_settlement_ref("solana", &good).is_ok());
        assert!(validate_settlement_ref("solana", "sig_stub_123").is_err());
        assert!(validate_settlement_ref("solana", "0OIl-not-base58-!!!!!!!!!!!!!!!!").is_err());
        assert!(validate_settlement_ref("solana", "short").is_err());
    }

    #[test]
    fn manual_ref_accepts_receipt_text() {
        assert!(validate_settlement_ref("manual", "cash receipt #42").is_ok());
        assert!(validate_settlement_ref("manual", "x").is_err());
    }

    #[test]
    fn instruction_builders_never_fabricate() {
        let s = stripe_create_payment_intent(1000, "USD".to_string()).unwrap();
        assert!(s.contains("manual_verification_required"));
        assert!(s.contains("\"stub\":false"));
        assert!(!s.contains("pi_stub"));
        let q = solana_create_pay_request("recipientSol".to_string(), 500).unwrap();
        assert!(q.contains("manual_verification_required"));
        assert!(!q.contains("sig_stub"));
    }

    fn payment_with_parties(sender_id: &str, recipient_id: &str) -> Payment {
        Payment {
            payment_id: "pay_test".to_string(),
            invoice_id: "inv_test".to_string(),
            sender_id: sender_id.to_string(),
            recipient_id: recipient_id.to_string(),
            amount: 100,
            currency: "USD".to_string(),
            status: "pending".to_string(),
            created_at: 0,
            completed_at: None,
            provider: "manual".to_string(),
            settlement_ref: None,
            expires_at: 0,
        }
    }

    #[test]
    fn pending_invoice_can_only_be_cancelled_by_recipient() {
        let payment = payment_with_parties("pending_payer", "recipient");
        assert!(can_cancel_invoice("recipient", &payment));
        assert!(!can_cancel_invoice("unrelated_user", &payment));
        assert!(!can_cancel_invoice("pending_payer", &payment));
    }

    #[test]
    fn assigned_invoice_can_be_cancelled_by_payer_or_recipient() {
        let payment = payment_with_parties("payer", "recipient");
        assert!(can_cancel_invoice("payer", &payment));
        assert!(can_cancel_invoice("recipient", &payment));
        assert!(!can_cancel_invoice("unrelated_user", &payment));
    }
}
