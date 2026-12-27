import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:flutter/services.dart';

import '../services/license_acceptance_service.dart';

typedef LicenseTextLoader = Future<String> Function();

/// Prevents the application UI and application services from starting until
/// the current bundled LICENSE has been explicitly accepted.
class LicenseAcceptanceGate extends StatefulWidget {
  const LicenseAcceptanceGate({
    super.key,
    required this.child,
    this.service,
    this.licenseLoader,
  });

  final Widget child;
  final LicenseAcceptanceService? service;
  final LicenseTextLoader? licenseLoader;

  @override
  State<LicenseAcceptanceGate> createState() =>
      _LicenseAcceptanceGateState();
}

class _LicenseAcceptanceGateState extends State<LicenseAcceptanceGate> {
  late final LicenseAcceptanceService _service;
  final ScrollController _scrollController = ScrollController();

  String? _licenseText;
  Object? _loadError;
  bool _accepted = false;
  bool _loading = true;
  bool _saving = false;
  bool _reachedEnd = false;
  bool _checked = false;

  @override
  void initState() {
    super.initState();
    _service = widget.service ?? LicenseAcceptanceService();
    unawaited(_load());
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    setStateIfMounted(() {
      _loading = true;
      _loadError = null;
    });
    try {
      final text = await (widget.licenseLoader ??
          () => rootBundle.loadString('LICENSE'))();
      _service.versionFor(text);
      final accepted = await _service.hasAcceptedCurrentLicense(text);
      if (!mounted) return;
      setState(() {
        _licenseText = text;
        _accepted = accepted;
        _loading = false;
        _reachedEnd = false;
        _checked = false;
      });
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _loadError = error;
        _loading = false;
      });
    }
  }

  void setStateIfMounted(VoidCallback callback) {
    if (mounted) setState(callback);
  }

  Future<void> _accept() async {
    final text = _licenseText;
    if (text == null || !_reachedEnd || !_checked || _saving) return;

    setState(() => _saving = true);
    try {
      await _service.recordAcceptance(text);
      if (!mounted) return;
      setState(() {
        _accepted = true;
        _saving = false;
      });
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _loadError = error;
      });
    }
  }

  Future<void> _decline() async {
    await SystemNavigator.pop();
  }

  @override
  Widget build(BuildContext context) {
    if (_accepted) return widget.child;

    final locale = WidgetsBinding.instance.platformDispatcher.locale;
    final copy = _LicenseGateCopy.forLanguage(locale.languageCode);
    final resolvedLocale = const {'ar', 'en', 'es', 'fr'}.contains(locale.languageCode)
        ? Locale(locale.languageCode)
        : const Locale('en');
    return MaterialApp(
      locale: resolvedLocale,
      supportedLocales: const [
        Locale('ar'),
        Locale('en'),
        Locale('es'),
        Locale('fr'),
      ],
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        brightness: Brightness.dark,
        colorSchemeSeed: const Color(0xFF00B8D4),
        useMaterial3: true,
      ),
      home: Scaffold(
        appBar: AppBar(title: Text(copy.title)),
        body: SafeArea(
          child: _loading
              ? const Center(child: CircularProgressIndicator())
              : _loadError != null
                  ? _errorView(copy)
                  : _licenseView(copy),
        ),
      ),
    );
  }

  Widget _errorView(_LicenseGateCopy copy) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.error_outline, size: 40),
            const SizedBox(height: 16),
            Text(copy.error, textAlign: TextAlign.center),
            const SizedBox(height: 8),
            Text(
              copy.blocked,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.bodySmall,
            ),
            const SizedBox(height: 20),
            FilledButton(
              onPressed: _load,
              child: Text(copy.retry),
            ),
          ],
        ),
      ),
    );
  }

  Widget _licenseView(_LicenseGateCopy copy) {
    final text = _licenseText!;
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(copy.intro, style: Theme.of(context).textTheme.bodyMedium),
          const SizedBox(height: 12),
          Expanded(
            child: NotificationListener<ScrollNotification>(
              onNotification: (notification) {
                if (notification.metrics.axis == Axis.vertical &&
                    notification.metrics.extentAfter <= 0 &&
                    !_reachedEnd) {
                  setState(() => _reachedEnd = true);
                }
                return false;
              },
              child: Scrollbar(
                controller: _scrollController,
                thumbVisibility: true,
                child: SingleChildScrollView(
                  controller: _scrollController,
                  child: SelectableText(
                    text,
                    textDirection: TextDirection.ltr,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 12,
                      height: 1.45,
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 12),
          CheckboxListTile(
            contentPadding: EdgeInsets.zero,
            value: _checked,
            onChanged: _reachedEnd && !_saving
                ? (value) => setState(() => _checked = value ?? false)
                : null,
            controlAffinity: ListTileControlAffinity.leading,
            title: Text(copy.confirm),
            subtitle: Text(
              _reachedEnd ? copy.confirmHint : copy.scrollHint,
            ),
          ),
          if (_loadError != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Text(
                copy.saveError,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          Row(
            children: [
              Expanded(
                child: OutlinedButton(
                  onPressed: _saving ? null : _decline,
                  child: Text(copy.decline),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: FilledButton(
                  onPressed: _reachedEnd && _checked && !_saving
                      ? _accept
                      : null,
                  child: _saving
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : Text(copy.accept),
                ),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            copy.legalNote,
            textAlign: TextAlign.center,
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
      ),
    );
  }
}

class _LicenseGateCopy {
  const _LicenseGateCopy({
    required this.title,
    required this.intro,
    required this.confirm,
    required this.confirmHint,
    required this.scrollHint,
    required this.accept,
    required this.decline,
    required this.error,
    required this.blocked,
    required this.retry,
    required this.saveError,
    required this.legalNote,
  });

  final String title;
  final String intro;
  final String confirm;
  final String confirmHint;
  final String scrollHint;
  final String accept;
  final String decline;
  final String error;
  final String blocked;
  final String retry;
  final String saveError;
  final String legalNote;

  static _LicenseGateCopy forLanguage(String language) {
    switch (language) {
      case 'ar':
        return const _LicenseGateCopy(
          title: 'ترخيص GHOST',
          intro: 'راجع نص الترخيص بالكامل. لن يبدأ التطبيق قبل تسجيل اختيارك.',
          confirm: 'قرأت الترخيص وأوافق على شروطه.',
          confirmHint: 'سيُسجَّل إصدار الترخيص وبصمته ووقت التأكيد على هذا الجهاز.',
          scrollHint: 'مرّر إلى نهاية نص الترخيص لتفعيل التأكيد.',
          accept: 'موافقة ومتابعة',
          decline: 'رفض وخروج',
          error: 'تعذر تحميل الترخيص أو التحقق من سجل الموافقة.',
          blocked: 'التطبيق متوقف لحين حل المشكلة. لا يمكن تجاوز هذه الخطوة.',
          retry: 'إعادة المحاولة',
          saveError: 'تعذر حفظ الموافقة بشكل آمن. لم يتم فتح التطبيق.',
          legalNote: 'إذا كان عمرك أقل من 21 سنة، اطلب من ممثلك القانوني ومحامٍ مصري مختص تحديد ما إذا كانت موافقته مطلوبة. هذا السجل لا يثبت الأهلية أو موافقة الممثل القانوني.',
        );
      case 'es':
        return const _LicenseGateCopy(
          title: 'Licencia de GHOST',
          intro: 'Lee el texto completo de la licencia. La aplicación no se iniciará hasta registrar tu decisión.',
          confirm: 'He leído y acepto los términos de la licencia.',
          confirmHint: 'Se guardarán localmente la versión, la huella y la hora de aceptación.',
          scrollHint: 'Desplázate hasta el final para habilitar la confirmación.',
          accept: 'Aceptar y continuar',
          decline: 'Rechazar y salir',
          error: 'No se pudo cargar la licencia o verificar el registro.',
          blocked: 'La aplicación permanece bloqueada hasta resolver el problema.',
          retry: 'Reintentar',
          saveError: 'No se pudo guardar la aceptación de forma segura.',
          legalNote: 'Si tienes menos de 21 años en Egipto, consulta a tu representante legal y a un abogado egipcio cualificado sobre la aprobación necesaria. Este registro no la demuestra.',
        );
      case 'fr':
        return const _LicenseGateCopy(
          title: 'Licence GHOST',
          intro: 'Lisez le texte intégral de la licence. L’application ne démarrera pas avant l’enregistrement de votre choix.',
          confirm: 'J’ai lu et j’accepte les conditions de la licence.',
          confirmHint: 'La version, l’empreinte et l’heure seront enregistrées localement.',
          scrollHint: 'Faites défiler jusqu’à la fin pour activer la confirmation.',
          accept: 'Accepter et continuer',
          decline: 'Refuser et quitter',
          error: 'Impossible de charger la licence ou de vérifier le registre.',
          blocked: 'L’application reste bloquée jusqu’à la résolution du problème.',
          retry: 'Réessayer',
          saveError: 'L’acceptation n’a pas pu être enregistrée de manière sécurisée.',
          legalNote: 'Si vous avez moins de 21 ans en Égypte, demandez à votre représentant légal et à un avocat égyptien qualifié si son approbation est nécessaire. Ce registre ne la prouve pas.',
        );
      default:
        return const _LicenseGateCopy(
          title: 'GHOST License',
          intro: 'Review the complete license text. The application will not start until your choice is recorded.',
          confirm: 'I have read and agree to the license terms.',
          confirmHint: 'The license version, digest, and acceptance time will be stored on this device.',
          scrollHint: 'Scroll to the end of the license text to enable confirmation.',
          accept: 'Accept and continue',
          decline: 'Decline and exit',
          error: 'The license could not be loaded or the acceptance record could not be verified.',
          blocked: 'The application remains blocked until this problem is resolved.',
          retry: 'Retry',
          saveError: 'The acceptance could not be stored securely. The application remains closed.',
          legalNote: 'If you are under 21 in Egypt, ask your legal representative and qualified Egyptian counsel whether approval is required. This record does not prove legal capacity or representative approval.',
        );
    }
  }
}
