import 'package:flutter/widgets.dart';

class UxCopy {
  static String text(BuildContext context, String key) {
    final arabic = Localizations.localeOf(context).languageCode == 'ar';
    return (arabic ? _ar : _en)[key] ?? _en[key] ?? key;
  }

  static String rustError(BuildContext context, Object error) {
    final value = error.toString().toLowerCase();
    if (value.contains('pin') &&
        (value.contains('short') || value.contains('6'))) {
      return text(context, 'pinTooShort');
    }
    if (value.contains('prekey_bundle_regenerate_required')) {
      return text(context, 'prekeyRefreshNeeded');
    }
    if (value.contains('ml-kem') ||
        value.contains('ml_kem') ||
        value.contains('kyber') ||
        value.contains('prekey_bundle_regenerate_required')) {
      return text(context, 'hybridKeysUnavailable');
    }
    if (value.contains('network') ||
        value.contains('timeout') ||
        value.contains('timed out') ||
        value.contains('connection') ||
        value.contains('p2p') ||
        value.contains('dht') ||
        value.contains('gossipsub') ||
        value.contains('publish')) {
      return text(context, 'networkUnavailable');
    }
    return text(context, 'actionFailed');
  }

  static const Map<String, String> _en = {
    'identityTitle': 'Create your identity',
    'identityIntro':
        'Choose the name people will see and a PIN to protect this device.',
    'displayName': 'Name',
    'nameRequired': 'Enter a name to continue.',
    'pin': 'PIN',
    'pinHelper': 'Use 6–32 digits',
    'pinStrength': 'PIN strength',
    'weak': 'Weak',
    'fair': 'Fair',
    'strong': 'Strong',
    'continue': 'Continue',
    'creating': 'Creating identity…',
    'securityTitle': 'Security check',
    'securityIntro':
        'We combine two kinds of encryption so your conversations stay protected even as computers change.',
    'securityDetail':
        'One layer, ML-KEM, is designed to resist future quantum computers; the other is well-tested today. Your private hybrid keys are encrypted on this device. Restoring this identity currently requires an encrypted database backup; the generated phrase cannot restore its ML-KEM key.',
    'skipExplanation': 'Skip explanation',
    'backupAcknowledgement':
        'I understand I need an encrypted backup to restore this identity',
    'ready': 'I’m ready',
    'readyTitle': 'You’re ready',
    'readyIntro': 'Share your QR code or username so friends can find you.',
    'username': 'Username',
    'copyUsername': 'Copy username',
    'finish': 'Go to Ghost',
    'copied': 'Copied',
    'addContact': 'Add contact',
    'qr': 'QR code',
    'pasteLink': 'Paste link',
    'scanInstructions': 'Scan a Ghost contact QR code',
    'myQr': 'Your QR code',
    'usernameHint': 'Enter a username',
    'findUsername': 'Find',
    'sendRequest': 'Send request',
    'linkHint': 'Paste a ghost_link:// or ghost://add?peer= link',
    'addFromLink': 'Add from link',
    'contactPreview': 'Contact preview',
    'loading': 'Loading…',
    'emptyUsername': 'Enter a username to find someone.',
    'emptyScan': 'Point your camera at a Ghost QR code.',
    'emptyLink': 'Paste a Ghost invitation link to continue.',
    'userNotFound': 'We couldn’t find that username. Check it and try again.',
    'invalidContactQr': 'That QR code does not contain a valid Ghost contact.',
    'contactAdded': 'Contact request sent.',
    'devicesTitle': 'Your devices',
    'devicesEmpty': 'No linked devices yet.',
    'linkDevice': 'Link device',
    'waitingPairing': 'Waiting for the new device to scan…',
    'approvedPairing': 'Device approved and linked.',
    'failedPairing': 'Pairing expired or failed. Generate a new QR code.',
    'pairingExpires': 'QR expires in {minutes}:{seconds}',
    'revoke': 'Remove device',
    'pinTooShort': 'Choose a PIN with at least 6 digits.',
    'hybridKeysUnavailable':
        'Secure hybrid keys are unavailable. Please update the app or try again later.',
    'prekeyRefreshNeeded':
        'Your secure session keys need refreshing. Reopen the app and try again.',
    'networkUnavailable':
        'Could not reach the secure network. Check your connection and try again.',
    'actionFailed': 'Something went wrong. Please try again.',
    'qrUnavailable': 'Your QR code is not available yet.',
    'cameraUnavailable':
        'Camera access is unavailable. Check camera permissions.',
    'pairingError':
        'Could not complete device pairing. Try again with a fresh QR code.',
    'revokeConfirm': 'Remove this device? It will no longer be trusted.',
  };

  static const Map<String, String> _ar = {
    'identityTitle': 'أنشئ هويتك',
    'identityIntro':
        'اختر الاسم الذي سيظهر للآخرين ورمز PIN لحماية هذا الجهاز.',
    'displayName': 'الاسم',
    'nameRequired': 'أدخل اسمًا للمتابعة.',
    'pin': 'رمز PIN',
    'pinHelper': 'استخدم من ٦ إلى ٣٢ رقمًا',
    'pinStrength': 'قوة الرمز',
    'weak': 'ضعيف',
    'fair': 'متوسط',
    'strong': 'قوي',
    'continue': 'متابعة',
    'creating': 'جارٍ إنشاء الهوية…',
    'securityTitle': 'مراجعة الأمان',
    'securityIntro':
        'نجمع نوعين من التشفير لحماية محادثاتك حتى مع تطور الحواسيب.',
    'securityDetail':
        'صُممت إحدى الطبقتين، ML-KEM، لمقاومة الحواسيب الكمومية المستقبلية، والأخرى مجرّبة اليوم. تُشفّر مفاتيحك الهجينة على هذا الجهاز. تتطلب استعادة الهوية حاليًا نسخة احتياطية مشفرة؛ لا تستطيع العبارة المولدة استعادة مفتاح ML-KEM.',
    'skipExplanation': 'تخطي الشرح',
    'backupAcknowledgement':
        'أفهم أن استعادة هذه الهوية تتطلب نسخة احتياطية مشفرة',
    'ready': 'أنا مستعد',
    'readyTitle': 'أصبحت جاهزًا',
    'readyIntro': 'شارك رمز QR أو اسم المستخدم ليسهل على أصدقائك العثور عليك.',
    'username': 'اسم المستخدم',
    'copyUsername': 'نسخ اسم المستخدم',
    'finish': 'الانتقال إلى Ghost',
    'copied': 'تم النسخ',
    'addContact': 'إضافة جهة اتصال',
    'qr': 'رمز QR',
    'pasteLink': 'لصق رابط',
    'scanInstructions': 'امسح رمز QR لجهة اتصال Ghost',
    'myQr': 'رمزك',
    'usernameHint': 'أدخل اسم مستخدم',
    'findUsername': 'بحث',
    'sendRequest': 'إرسال طلب',
    'linkHint': 'ألصق رابط ghost_link:// أو ghost://add?peer=',
    'addFromLink': 'إضافة من الرابط',
    'contactPreview': 'معاينة جهة الاتصال',
    'loading': 'جارٍ التحميل…',
    'emptyUsername': 'أدخل اسم مستخدم للبحث عنه.',
    'emptyScan': 'وجّه الكاميرا إلى رمز Ghost.',
    'emptyLink': 'ألصق رابط دعوة Ghost للمتابعة.',
    'userNotFound': 'لم نعثر على اسم المستخدم. تحقق منه وحاول مجددًا.',
    'invalidContactQr': 'لا يحتوي رمز QR على جهة اتصال Ghost صالحة.',
    'contactAdded': 'تم إرسال طلب جهة الاتصال.',
    'devicesTitle': 'أجهزتك',
    'devicesEmpty': 'لا توجد أجهزة مرتبطة بعد.',
    'linkDevice': 'ربط جهاز',
    'waitingPairing': 'بانتظار مسح الرمز من الجهاز الجديد…',
    'approvedPairing': 'تمت الموافقة على الجهاز وربطه.',
    'failedPairing': 'انتهت مهلة الربط أو فشل. أنشئ رمز QR جديدًا.',
    'pairingExpires': 'تنتهي صلاحية الرمز خلال {minutes}:{seconds}',
    'revoke': 'إزالة الجهاز',
    'pinTooShort': 'اختر رمز PIN من ٦ أرقام على الأقل.',
    'hybridKeysUnavailable':
        'مفاتيح التشفير الهجين الآمنة غير متاحة. حدّث التطبيق أو حاول لاحقًا.',
    'prekeyRefreshNeeded':
        'تحتاج مفاتيح الجلسة الآمنة إلى التحديث. أعد فتح التطبيق وحاول مجددًا.',
    'networkUnavailable':
        'تعذر الوصول إلى الشبكة الآمنة. تحقق من الاتصال وحاول مجددًا.',
    'actionFailed': 'حدث خطأ ما. يرجى المحاولة مجددًا.',
    'qrUnavailable': 'رمز QR غير متاح بعد.',
    'cameraUnavailable': 'الكاميرا غير متاحة. تحقق من أذونات الكاميرا.',
    'pairingError': 'تعذر إكمال ربط الجهاز. حاول مجددًا باستخدام رمز QR جديد.',
    'revokeConfirm': 'إزالة هذا الجهاز؟ لن يعود جهازًا موثوقًا.',
  };
}
