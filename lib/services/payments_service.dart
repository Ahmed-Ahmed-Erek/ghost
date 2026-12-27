import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:qr_flutter/qr_flutter.dart';
import 'package:ghost_sovereign/src/rust/api/payments.dart' as rust_payments;

class PaymentModel {
  final String paymentId;
  final String invoiceId;
  final String senderId;
  final String recipientId;
  final int amount;
  final String currency;
  final String
  status; // pending|awaiting_verification|completed|failed|cancelled|expired
  final int createdAt;
  final int? completedAt;
  final String
  provider; // manual|stripe|solana (local, Rust authoritative after regen)
  final String? settlementRef;
  const PaymentModel({
    required this.paymentId,
    required this.invoiceId,
    required this.senderId,
    required this.recipientId,
    required this.amount,
    required this.currency,
    required this.status,
    required this.createdAt,
    this.completedAt,
    this.provider = 'manual',
    this.settlementRef,
  });

  PaymentModel copyWith({
    String? status,
    int? completedAt,
    String? provider,
    String? settlementRef,
    String? senderId,
  }) {
    return PaymentModel(
      paymentId: paymentId,
      invoiceId: invoiceId,
      senderId: senderId ?? this.senderId,
      recipientId: recipientId,
      amount: amount,
      currency: currency,
      status: status ?? this.status,
      createdAt: createdAt,
      completedAt: completedAt ?? this.completedAt,
      provider: provider ?? this.provider,
      settlementRef: settlementRef ?? this.settlementRef,
    );
  }
}

class PaymentsService {
  // Provider + proof are presentation metadata not yet stored in Rust records.
  static final Map<String, String> _providerByInvoice = {};
  static final Map<String, String> _proofByInvoice = {};

  static PaymentModel _fromRust(
    rust_payments.PaymentInfo p, {
    String? provider,
    String? settlementRef,
  }) {
    return PaymentModel(
      paymentId: p.paymentId,
      invoiceId: p.invoiceId,
      senderId: p.senderId,
      recipientId: p.recipientId,
      amount: p.amount.toInt(),
      currency: p.currency,
      status: p.status,
      createdAt: p.createdAt.toInt(),
      completedAt: p.completedAt?.toInt(),
      provider: provider ?? 'manual',
      settlementRef: settlementRef,
    );
  }

  static const _supportedProviders = {'manual', 'stripe', 'solana'};

  static void validateAmount(int amount) {
    if (amount <= 0) throw ArgumentError('amount must be positive');
    if (amount > 1000000000000) throw ArgumentError('amount exceeds maximum');
  }

  static String normalizeCurrency(String currency) {
    final c = currency.trim().toUpperCase();
    if (c.isEmpty) throw ArgumentError('currency cannot be empty');
    if (c.length > 8 || !RegExp(r'^[A-Z0-9]+$').hasMatch(c)) {
      throw ArgumentError('invalid currency code');
    }
    return c;
  }

  static String normalizeProvider(String provider) {
    final p = provider.trim().toLowerCase();
    if (p.isEmpty) return 'manual';
    if (!_supportedProviders.contains(p)) {
      throw ArgumentError('provider must be manual, stripe or solana');
    }
    return p;
  }

  /// Format-only validation of an external settlement reference.
  /// Funds are verified outside the app (Stripe dashboard / Solana explorer).
  static void validateSettlementRef(String provider, String ref) {
    final p = normalizeProvider(provider);
    final r = ref.trim();
    if (r.isEmpty) throw ArgumentError('settlement reference required');
    if (r.length > 256) throw ArgumentError('settlement reference too long');
    if (p == 'stripe') {
      if (!(r.startsWith('pi_') ||
          r.startsWith('ch_') ||
          r.startsWith('in_'))) {
        throw ArgumentError('stripe reference must start with pi_, ch_ or in_');
      }
      if (r.length < 8 || !RegExp(r'^[A-Za-z0-9_]+$').hasMatch(r)) {
        throw ArgumentError('invalid stripe reference format');
      }
    } else if (p == 'solana') {
      if (r.length < 32 || r.length > 128) {
        throw ArgumentError('solana signature has invalid length');
      }
      if (!RegExp(r'^[1-9A-HJ-NP-Za-km-z]+$').hasMatch(r)) {
        throw ArgumentError('solana signature must be base58');
      }
    } else {
      if (r.length < 2) throw ArgumentError('manual reference too short');
    }
  }

  /// Create an invoice for [recipientId] to receive [amount] in [currency] (e.g. USD, SOL, USDC).
  /// Real record only — no funds move. Payer settles externally, attaches
  /// proof, recipient confirms after verifying outside the app.
  static Future<PaymentModel> createInvoice({
    required String recipientId,
    required int amount,
    String currency = 'USD',
    String provider = 'manual',
  }) async {
    if (recipientId.trim().isEmpty) {
      throw ArgumentError('recipientId cannot be empty');
    }
    validateAmount(amount);
    final cur = normalizeCurrency(currency);
    final prov = normalizeProvider(provider);
    final result = await rust_payments.createInvoice(
      recipientId: recipientId.trim(),
      amount: frb.PlatformInt64Util.from(amount),
      currency: cur,
    );
    final payment = _fromRust(result, provider: prov);
    _providerByInvoice[payment.invoiceId] = prov;
    return payment;
  }

  /// Payer step: submit a pending invoice for verification.
  /// Rust moves pending -> awaiting_verification (never auto-completes).
  static Future<PaymentModel> payInvoice(
    String invoiceId, {
    String? senderId,
  }) async {
    if (invoiceId.trim().isEmpty) {
      throw ArgumentError('invoiceId cannot be empty');
    }
    final result = await rust_payments.payInvoice(
      invoiceId: invoiceId.trim(),
      senderId: senderId,
    );
    final invoiceKey = invoiceId.trim();
    final payment = _fromRust(
      result,
      provider: _providerByInvoice[invoiceKey],
      settlementRef: _proofByInvoice[invoiceKey],
    );
    return payment;
  }

  /// Attach external settlement proof after paying externally.
  /// Validates format locally; Rust validates + stores authoritatively once
  /// `flutter_rust_bridge_codegen generate` exposes submit_settlement_proof.
  static Future<PaymentModel> submitProof({
    required String invoiceId,
    required String provider,
    required String settlementRef,
  }) async {
    if (invoiceId.trim().isEmpty) {
      throw ArgumentError('invoiceId cannot be empty');
    }
    validateSettlementRef(provider, settlementRef);
    final prov = normalizeProvider(provider);
    final normalizedRef = settlementRef.trim();
    final result = await rust_payments.submitSettlementProof(
      invoiceId: invoiceId.trim(),
      provider: prov,
      settlementRef: normalizedRef,
    );
    final payment = _fromRust(
      result,
      provider: prov,
      settlementRef: normalizedRef,
    );
    _providerByInvoice[payment.invoiceId] = prov;
    _proofByInvoice[payment.invoiceId] = normalizedRef;
    return payment;
  }

  static Future<List<PaymentModel>> getHistory({
    String? userId,
    int limit = 50,
  }) async {
    final rows = await rust_payments.getPaymentHistory(
      userId: userId,
      limit: frb.PlatformInt64Util.from(limit),
    );
    final mapped = rows
        .map(
          (payment) => _fromRust(
            payment,
            provider: _providerByInvoice[payment.invoiceId],
            settlementRef: _proofByInvoice[payment.invoiceId],
          ),
        )
        .toList();
    return mapped;
  }

  static Future<PaymentModel?> getByInvoice(String invoiceId) async {
    final invoiceKey = invoiceId.trim();
    if (invoiceKey.isEmpty) throw ArgumentError('invoiceId cannot be empty');
    final result = await rust_payments.getPaymentByInvoice(
      invoiceId: invoiceKey,
    );
    if (result == null) return null;
    return _fromRust(
      result,
      provider: _providerByInvoice[invoiceKey],
      settlementRef: _proofByInvoice[invoiceKey],
    );
  }

  /// Build QR data for an invoice (ghost_pay://invoice_id?amount=X&currency=Y&provider=Z)
  static String buildQrData(PaymentModel payment) {
    return 'ghost_pay://${payment.invoiceId}?amount=${payment.amount}&currency=${payment.currency}&recipient=${payment.recipientId}&provider=${payment.provider}';
  }

  /// Parse a ghost_pay:// QR back into fields. Throws on malformed input.
  static Map<String, String> parseQrData(String data) {
    final raw = data.trim();
    if (!raw.startsWith('ghost_pay://')) {
      throw ArgumentError('not a ghost_pay QR');
    }
    final rest = raw.substring('ghost_pay://'.length);
    final qIdx = rest.indexOf('?');
    final invoiceId = (qIdx == -1 ? rest : rest.substring(0, qIdx)).trim();
    if (invoiceId.isEmpty) throw ArgumentError('QR missing invoice id');
    final out = <String, String>{'invoiceId': invoiceId};
    if (qIdx != -1) {
      for (final part in rest.substring(qIdx + 1).split('&')) {
        final kv = part.split('=');
        if (kv.length == 2 && kv[0].isNotEmpty) {
          out[kv[0]] = Uri.decodeComponent(kv[1]);
        }
      }
    }
    return out;
  }

  static String settlementGuidance(String provider) {
    switch (normalizeProvider(provider)) {
      case 'stripe':
        return 'Pay the exact amount in your Stripe dashboard, then paste the PaymentIntent ID (pi_...). Recipient confirms after verifying in Stripe.';
      case 'solana':
        return 'Send from your Solana wallet, then paste the base58 tx signature. Recipient confirms after verifying on-chain.';
      default:
        return 'Settle externally, then paste your receipt reference. Recipient confirms after verifying receipt.';
    }
  }

  /// Settlement instruction builders (real guidance, never fabricated success).
  /// Backed by Rust; failures are propagated to the caller.
  static Future<String> stripeIntent(int amount, String currency) async {
    validateAmount(amount);
    final cur = normalizeCurrency(currency);
    return rust_payments.stripeCreatePaymentIntentStub(
      amount: frb.PlatformInt64Util.from(amount),
      currency: cur,
    );
  }

  static Future<String> solanaRequest(String recipient, int amount) async {
    validateAmount(amount);
    if (recipient.trim().isEmpty) throw ArgumentError('recipient required');
    return rust_payments.solanaCreatePayRequestStub(
      recipient: recipient.trim(),
      amount: frb.PlatformInt64Util.from(amount),
    );
  }

  /// Widget helper to render QR for a payment
  static Widget qrWidget(String data, {double size = 200}) {
    return QrImageView(data: data, version: QrVersions.auto, size: size);
  }
}
