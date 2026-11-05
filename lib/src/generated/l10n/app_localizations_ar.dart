// ignore: unused_import
import 'package:intl/intl.dart' as intl;
import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for Arabic (`ar`).
class AppLocalizationsAr extends AppLocalizations {
  AppLocalizationsAr([String locale = 'ar']) : super(locale);

  @override
  String get callIncoming => 'مكالمة واردة';

  @override
  String get callOutgoing => 'جارٍ الاتصال';

  @override
  String get callRinging => 'يرن';

  @override
  String get callConnected => 'متصل';

  @override
  String get callEnded => 'انتهت المكالمة';

  @override
  String get callFailed => 'فشل الاتصال';

  @override
  String get voiceCall => 'مكالمة صوتية';

  @override
  String get videoCall => 'مكالمة فيديو';

  @override
  String get muteMicrophone => 'كتم الميكروفون';

  @override
  String get unmuteMicrophone => 'إلغاء كتم الميكروفون';

  @override
  String get turnCameraOff => 'إيقاف الكاميرا';

  @override
  String get turnCameraOn => 'تشغيل الكاميرا';

  @override
  String get switchCamera => 'تبديل الكاميرا';

  @override
  String get speakerphone => 'تبديل مكبر الصوت';

  @override
  String get shareScreen => 'مشاركة الشاشة';

  @override
  String get stopScreenShare => 'إيقاف مشاركة الشاشة';

  @override
  String get endCall => 'إنهاء المكالمة';

  @override
  String get acceptCall => 'قبول المكالمة';

  @override
  String get rejectCall => 'رفض المكالمة';

  @override
  String get searchConversation => 'البحث في المحادثة';

  @override
  String get closeSearch => 'إغلاق البحث';

  @override
  String get disappearingTimer => 'مؤقت اختفاء الرسائل';

  @override
  String get createPoll => 'إنشاء استطلاع';

  @override
  String get scheduleMessage => 'جدولة رسالة';

  @override
  String get openBots => 'فتح الروبوتات';

  @override
  String get openPayments => 'فتح المدفوعات';

  @override
  String get shareContact => 'مشاركة جهة اتصال';

  @override
  String get shareLocation => 'مشاركة الموقع';

  @override
  String get shareLiveLocation => 'مشاركة الموقع المباشر';

  @override
  String get stopSharingLocation => 'إيقاف مشاركة الموقع';

  @override
  String get stickerGif => 'ملصقات وصور متحركة';

  @override
  String get attachFile => 'إرفاق ملف';

  @override
  String get chooseImage => 'اختيار صورة';

  @override
  String get sendMessage => 'إرسال رسالة';

  @override
  String get recordVoiceMessage => 'تسجيل رسالة صوتية';

  @override
  String get stopRecording => 'إيقاف التسجيل';

  @override
  String get noMessages => 'لا توجد رسائل بعد';

  @override
  String get noSearchResults => 'لا توجد نتائج';

  @override
  String get messageHint => 'رسالة';

  @override
  String get liveLocationTitle => 'الموقع المباشر';

  @override
  String get liveLocationConsent =>
      'هل تريد مشاركة موقعك المباشر لمدة ١٥ دقيقة؟';

  @override
  String get liveLocationPermissionDenied =>
      'يلزم إذن الموقع لمشاركة الموقع المباشر.';

  @override
  String get liveLocationExpired => 'انتهت صلاحية الموقع المباشر';

  @override
  String get cancel => 'إلغاء';

  @override
  String peerSharingScreen(String peerName) {
    return '$peerName يشارك الشاشة';
  }

  @override
  String get reply => 'رد';

  @override
  String get react => 'تفاعل';

  @override
  String get forward => 'إعادة توجيه';

  @override
  String get edit => 'تعديل';

  @override
  String get save => 'حفظ';

  @override
  String get deleteForEveryone => 'حذف لدى الجميع';

  @override
  String get deleteForMe => 'حذف لدي';

  @override
  String get copyText => 'نسخ النص';

  @override
  String get saved => 'تم الحفظ';

  @override
  String saveFailed(String error) {
    return 'فشل الحفظ: $error';
  }

  @override
  String get nothingToCopy => 'لا يوجد شيء لنسخه';

  @override
  String get copied => 'تم النسخ';

  @override
  String get editMessage => 'تعديل الرسالة';

  @override
  String get shareContactTitle => 'مشاركة جهة اتصال';

  @override
  String get question => 'السؤال';

  @override
  String get option => 'الخيار';

  @override
  String get create => 'إنشاء';

  @override
  String get scheduleForTenMinutes => 'الجدولة بعد ١٠ دقائق';

  @override
  String pollCreated(String id) {
    return 'تم إنشاء الاستطلاع: $id';
  }

  @override
  String get pollFailed => 'فشل إنشاء الاستطلاع';

  @override
  String get scheduled => 'تمت الجدولة';

  @override
  String get scheduleFailed => 'فشلت الجدولة';

  @override
  String get searchInConversation => 'البحث في المحادثة...';

  @override
  String get userBlocked => 'تم حظر المستخدم';

  @override
  String blockFailed(String error) {
    return 'فشل الحظر: $error';
  }

  @override
  String get blockUser => 'حظر المستخدم';

  @override
  String get markAsRead => 'تحديد كمقروء';

  @override
  String get sweepExpired => 'تنظيف المنتهي';

  @override
  String get peerTyping => 'يكتب الطرف الآخر…';

  @override
  String get peersTyping => 'يكتب الأطراف الآخرون…';

  @override
  String disappearingSeconds(String seconds) {
    return 'الاختفاء: $seconds ث';
  }

  @override
  String replyingTo(String message) {
    return 'الرد على $message';
  }

  @override
  String locationFailed(String error) {
    return 'فشلت مشاركة الموقع: $error';
  }

  @override
  String get fileTooLarge => 'الملف كبير جدًا (الحد الأقصى ٢٠٠ ميغابايت)';

  @override
  String errorWithDetails(String error) {
    return 'خطأ: $error';
  }

  @override
  String micError(String error) {
    return 'خطأ في الميكروفون: $error';
  }

  @override
  String recordingError(String error) {
    return 'خطأ في التسجيل: $error';
  }

  @override
  String reactionFailed(String error) {
    return 'فشل التفاعل: $error';
  }

  @override
  String forwardedTo(String name) {
    return 'تمت إعادة التوجيه إلى $name';
  }

  @override
  String groupCallFailed(String error) {
    return 'فشل الاتصال الجماعي: $error';
  }

  @override
  String callFailedDetails(String error) {
    return 'فشل الاتصال: $error';
  }

  @override
  String get presence => 'الحالة';

  @override
  String get messageInput => 'حقل الرسالة';

  @override
  String get typeMessage => 'اكتب رسالة';

  @override
  String get contact => 'جهة اتصال';

  @override
  String get peer => 'الطرف الآخر';

  @override
  String get online => 'متصل';

  @override
  String get offline => 'غير متصل';

  @override
  String get timerOff => 'إيقاف';

  @override
  String get timer15Seconds => '١٥ ث';

  @override
  String get timer1Minute => 'دقيقة';

  @override
  String get timer5Minutes => '٥ دقائق';

  @override
  String get timer1Hour => 'ساعة';

  @override
  String get timer1Day => 'يوم';

  @override
  String messageReference(String id) {
    return 'الرسالة $id';
  }

  @override
  String get errorPinTooShort => 'اختر رمز PIN من ٦ أرقام على الأقل.';

  @override
  String get errorMlKemMissing =>
      'مفاتيح التشفير الهجين الآمنة غير متاحة. حدّث التطبيق أو حاول لاحقًا.';

  @override
  String get errorNetworkUnavailable =>
      'تعذر الوصول إلى الشبكة الآمنة. تحقق من الاتصال وحاول مجددًا.';

  @override
  String get errorPrekeyBundleRegenerateRequired =>
      'تحتاج مفاتيح الجلسة الآمنة إلى التحديث. أعد فتح التطبيق وحاول مجددًا.';

  @override
  String get errorUsernameUnavailable => 'اسم المستخدم محجوز. اختر اسمًا آخر.';

  @override
  String get errorUsernameNotFound =>
      'لم نعثر على اسم المستخدم. تحقق منه وحاول مجددًا.';

  @override
  String get errorPairingExpired =>
      'انتهت صلاحية رابط الجهاز. أنشئ رمز QR جديدًا وحاول مجددًا.';

  @override
  String get errorPairingFailed =>
      'تعذر إكمال ربط الجهاز. حاول مجددًا باستخدام رمز QR جديد.';

  @override
  String get errorInvalidContactQr =>
      'لا يحتوي رمز QR على جهة اتصال Ghost صالحة.';

  @override
  String get errorNameRequired => 'أدخل اسمًا للمتابعة.';

  @override
  String get errorCameraUnavailable =>
      'الكاميرا غير متاحة. تحقق من أذونات الكاميرا.';

  @override
  String get errorQrUnavailable => 'رمز QR غير متاح بعد.';

  @override
  String get errorGeneric => 'حدث خطأ ما. يرجى المحاولة مجددًا.';

  @override
  String get onboardingIdentityTitle => 'أنشئ هويتك';

  @override
  String get onboardingSecurityTitle => 'مراجعة الأمان';

  @override
  String get onboardingReadyTitle => 'أصبحت جاهزًا';

  @override
  String get contactAddTitle => 'إضافة جهة اتصال';

  @override
  String get contactUsernameTab => 'اسم المستخدم';

  @override
  String get contactQrTab => 'رمز QR';

  @override
  String get contactPasteLinkTab => 'لصق رابط';

  @override
  String get devicesTitle => 'أجهزتك';

  @override
  String get devicesPairingWaiting => 'بانتظار مسح الرمز من الجهاز الجديد…';

  @override
  String get devicesPairingApproved => 'تمت الموافقة على الجهاز وربطه.';

  @override
  String get devicesPairingFailed =>
      'انتهت مهلة الربط أو فشل. أنشئ رمز QR جديدًا.';

  @override
  String devicesPairingExpires(String minutes, String seconds) {
    return 'تنتهي صلاحية الرمز خلال $minutes:$seconds';
  }
}
