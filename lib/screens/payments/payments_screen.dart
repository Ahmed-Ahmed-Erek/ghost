import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import '../../services/payments_service.dart';

class PaymentsScreen extends StatefulWidget {
  const PaymentsScreen({super.key});
  @override
  State<PaymentsScreen> createState() => _PaymentsScreenState();
}

class _PaymentsScreenState extends State<PaymentsScreen> {
  List<PaymentModel> _history = [];
  bool _loading = true;
  final _recipientCtrl = TextEditingController(text: 'local_recipient');
  final _amountCtrl = TextEditingController(text: '1000');
  final _proofCtrl = TextEditingController();
  String _currency = 'USD';
  String _provider = 'manual';
  String? _lastQrData;
  PaymentModel? _lastInvoice;

  @override
  void initState() {
    super.initState();
    _refresh();
  }

  Future<void> _refresh() async {
    setState(() => _loading = true);
    final h = await PaymentsService.getHistory(limit: 50);
    if (mounted) {
      setState(() {
        _history = h;
        _loading = false;
      });
    }
  }

  Future<void> _createInvoice() async {
    final recipient = _recipientCtrl.text.trim();
    final amount = int.tryParse(_amountCtrl.text.trim()) ?? 0;
    if (recipient.isEmpty || amount <= 0) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Enter recipient and positive amount')),
      );
      return;
    }
    try {
      final p = await PaymentsService.createInvoice(
        recipientId: recipient,
        amount: amount,
        currency: _currency,
        provider: _provider,
      );
      setState(() {
        _lastQrData = PaymentsService.buildQrData(p);
        _lastInvoice = p;
      });
      await _refresh();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              'Invoice ${p.invoiceId} created (${p.status}, $_provider)',
            ),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Failed: $e')));
      }
    }
  }

  Future<void> _submitForVerification(String invoiceId) async {
    try {
      final p = await PaymentsService.payInvoice(invoiceId);
      await _refresh();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              '${p.invoiceId} submitted — ${p.status}. Settle externally, then attach proof.',
            ),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Submit failed: $e')));
      }
    }
  }

  Future<void> _attachProof(PaymentModel p) async {
    _proofCtrl.clear();
    final ref = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Attach ${p.provider} proof'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              PaymentsService.settlementGuidance(p.provider),
              style: const TextStyle(fontSize: 12, color: Colors.grey),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _proofCtrl,
              decoration: InputDecoration(
                labelText: p.provider == 'stripe'
                    ? 'PaymentIntent ID (pi_...)'
                    : p.provider == 'solana'
                    ? 'Tx signature (base58)'
                    : 'Receipt reference',
                border: const OutlineInputBorder(),
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            child: Text(AppLocalizations.of(context)!.cancel),
            onPressed: () => Navigator.pop(ctx),
          ),
          ElevatedButton(
            child: const Text('Submit'),
            onPressed: () => Navigator.pop(ctx, _proofCtrl.text.trim()),
          ),
        ],
      ),
    );
    if (ref == null || ref.isEmpty) return;
    try {
      await PaymentsService.submitProof(
        invoiceId: p.invoiceId,
        provider: p.provider,
        settlementRef: ref,
      );
      await _refresh();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Proof attached — awaiting recipient verification'),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Proof rejected: $e')));
      }
    }
  }

  Color _statusColor(String s) {
    switch (s) {
      case 'completed':
        return Colors.green;
      case 'failed':
      case 'expired':
      case 'cancelled':
        return Colors.red;
      case 'awaiting_verification':
        return Colors.blue;
      default:
        return Colors.orange;
    }
  }

  IconData _statusIcon(String s) {
    switch (s) {
      case 'completed':
        return Icons.check_circle;
      case 'failed':
      case 'expired':
      case 'cancelled':
        return Icons.error;
      case 'awaiting_verification':
        return Icons.hourglass_top;
      default:
        return Icons.pending;
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Payments • Sovereign Ledger'),
        actions: [
          IconButton(icon: const Icon(Icons.refresh), onPressed: _refresh),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : SingleChildScrollView(
              padding: const EdgeInsets.all(12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          const Text(
                            'Create Invoice (no custody)',
                            style: TextStyle(fontWeight: FontWeight.bold),
                          ),
                          const SizedBox(height: 8),
                          TextField(
                            controller: _recipientCtrl,
                            decoration: const InputDecoration(
                              labelText: 'Recipient ID',
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 8),
                          Row(
                            children: [
                              Expanded(
                                child: TextField(
                                  controller: _amountCtrl,
                                  keyboardType: TextInputType.number,
                                  decoration: const InputDecoration(
                                    labelText: 'Amount',
                                    border: OutlineInputBorder(),
                                  ),
                                ),
                              ),
                              const SizedBox(width: 8),
                              DropdownButton<String>(
                                value: _currency,
                                items: const [
                                  DropdownMenuItem(
                                    value: 'USD',
                                    child: Text('USD'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'EUR',
                                    child: Text('EUR'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'SOL',
                                    child: Text('SOL'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'USDC',
                                    child: Text('USDC'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'BTC',
                                    child: Text('BTC'),
                                  ),
                                ],
                                onChanged: (v) =>
                                    setState(() => _currency = v ?? 'USD'),
                              ),
                            ],
                          ),
                          const SizedBox(height: 8),
                          Row(
                            children: [
                              const Text('Rail: '),
                              DropdownButton<String>(
                                value: _provider,
                                items: const [
                                  DropdownMenuItem(
                                    value: 'manual',
                                    child: Text('Manual'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'stripe',
                                    child: Text('Stripe'),
                                  ),
                                  DropdownMenuItem(
                                    value: 'solana',
                                    child: Text('Solana'),
                                  ),
                                ],
                                onChanged: (v) =>
                                    setState(() => _provider = v ?? 'manual'),
                              ),
                            ],
                          ),
                          Text(
                            PaymentsService.settlementGuidance(_provider),
                            style: const TextStyle(
                              fontSize: 11,
                              color: Colors.grey,
                            ),
                          ),
                          const SizedBox(height: 8),
                          ElevatedButton.icon(
                            icon: const Icon(Icons.receipt),
                            label: const Text('Create Invoice'),
                            onPressed: _createInvoice,
                          ),
                          if (_lastQrData != null) ...[
                            const SizedBox(height: 12),
                            const Text(
                              'QR (ghost_pay:// with provider)',
                              style: TextStyle(
                                fontSize: 12,
                                color: Colors.grey,
                              ),
                            ),
                            const SizedBox(height: 8),
                            Center(
                              child: PaymentsService.qrWidget(_lastQrData!),
                            ),
                            const SizedBox(height: 8),
                            SelectableText(
                              _lastQrData!,
                              style: const TextStyle(
                                fontFamily: 'monospace',
                                fontSize: 10,
                              ),
                            ),
                            if (_lastInvoice != null)
                              Padding(
                                padding: const EdgeInsets.only(top: 8),
                                child: Text(
                                  'Status: ${_lastInvoice!.status} • verify externally, then recipient confirms.',
                                  style: const TextStyle(
                                    fontSize: 11,
                                    color: Colors.grey,
                                  ),
                                ),
                              ),
                          ],
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'Payment History (pending → awaiting_verification → completed)',
                    style: TextStyle(fontWeight: FontWeight.bold),
                  ),
                  const SizedBox(height: 8),
                  if (_history.isEmpty)
                    const Padding(
                      padding: EdgeInsets.all(20),
                      child: Center(child: Text('No payments yet')),
                    ),
                  ..._history.map(
                    (p) => Card(
                      margin: const EdgeInsets.symmetric(vertical: 4),
                      child: ListTile(
                        leading: Icon(
                          _statusIcon(p.status),
                          color: _statusColor(p.status),
                        ),
                        title: Text(
                          '${p.amount} ${p.currency} • ${p.status} • ${p.provider}',
                          style: const TextStyle(fontWeight: FontWeight.bold),
                        ),
                        subtitle: Text(
                          'Invoice: ${p.invoiceId}\nFrom: ${p.senderId}\nTo: ${p.recipientId}${p.settlementRef != null ? '\nProof: ${p.settlementRef}' : ''}\n${DateTime.fromMillisecondsSinceEpoch(p.createdAt)}',
                        ),
                        isThreeLine: true,
                        trailing: p.status == 'pending'
                            ? TextButton(
                                child: const Text('SUBMIT'),
                                onPressed: () =>
                                    _submitForVerification(p.invoiceId),
                              )
                            : p.status == 'awaiting_verification'
                            ? TextButton(
                                child: const Text('PROOF'),
                                onPressed: () => _attachProof(p),
                              )
                            : null,
                        onTap: () => showDialog(
                          context: context,
                          builder: (ctx) => AlertDialog(
                            title: Text(p.invoiceId),
                            content: SelectableText(
                              'Payment ${p.paymentId}\nInvoice ${p.invoiceId}\n${p.amount} ${p.currency} via ${p.provider}\nStatus: ${p.status}${p.settlementRef != null ? '\nProof: ${p.settlementRef}' : ''}\nQR: ${PaymentsService.buildQrData(p)}\n\n${PaymentsService.settlementGuidance(p.provider)}',
                            ),
                            actions: [
                              TextButton(
                                child: const Text('Close'),
                                onPressed: () => Navigator.pop(ctx),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'Sovereign record only. No custody in-app. Payer settles in their own Stripe dashboard / Solana wallet / cash, attaches proof; recipient verifies externally and confirms. Run `flutter_rust_bridge_codegen generate` to expose submit_settlement_proof / confirm_settlement / cancel_invoice to Dart (Rust already implements them).',
                    style: TextStyle(fontSize: 11, color: Colors.grey),
                  ),
                ],
              ),
            ),
    );
  }

  @override
  void dispose() {
    _recipientCtrl.dispose();
    _amountCtrl.dispose();
    _proofCtrl.dispose();
    super.dispose();
  }
}
