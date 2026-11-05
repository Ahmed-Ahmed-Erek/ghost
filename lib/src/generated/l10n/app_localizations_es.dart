// ignore: unused_import
import 'package:intl/intl.dart' as intl;
import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for Spanish Castilian (`es`).
class AppLocalizationsEs extends AppLocalizations {
  AppLocalizationsEs([String locale = 'es']) : super(locale);

  @override
  String get callIncoming => 'Llamada entrante';

  @override
  String get callOutgoing => 'Llamando';

  @override
  String get callRinging => 'Llamando';

  @override
  String get callConnected => 'Conectado';

  @override
  String get callEnded => 'Llamada finalizada';

  @override
  String get callFailed => 'Error en la llamada';

  @override
  String get voiceCall => 'Llamada de voz';

  @override
  String get videoCall => 'Videollamada';

  @override
  String get muteMicrophone => 'Silenciar micrófono';

  @override
  String get unmuteMicrophone => 'Activar micrófono';

  @override
  String get turnCameraOff => 'Apagar cámara';

  @override
  String get turnCameraOn => 'Encender cámara';

  @override
  String get switchCamera => 'Cambiar cámara';

  @override
  String get speakerphone => 'Cambiar altavoz';

  @override
  String get shareScreen => 'Compartir pantalla';

  @override
  String get stopScreenShare => 'Dejar de compartir pantalla';

  @override
  String get endCall => 'Finalizar llamada';

  @override
  String get acceptCall => 'Aceptar llamada';

  @override
  String get rejectCall => 'Rechazar llamada';

  @override
  String get searchConversation => 'Buscar en la conversación';

  @override
  String get closeSearch => 'Cerrar búsqueda';

  @override
  String get disappearingTimer => 'Temporizador de mensajes';

  @override
  String get createPoll => 'Crear encuesta';

  @override
  String get scheduleMessage => 'Programar mensaje';

  @override
  String get openBots => 'Abrir bots';

  @override
  String get openPayments => 'Abrir pagos';

  @override
  String get shareContact => 'Compartir contacto';

  @override
  String get shareLocation => 'Compartir ubicación';

  @override
  String get shareLiveLocation => 'Compartir ubicación en tiempo real';

  @override
  String get stopSharingLocation => 'Dejar de compartir ubicación';

  @override
  String get stickerGif => 'Pegatinas y GIF';

  @override
  String get attachFile => 'Adjuntar archivo';

  @override
  String get chooseImage => 'Elegir imagen';

  @override
  String get sendMessage => 'Enviar mensaje';

  @override
  String get recordVoiceMessage => 'Grabar mensaje de voz';

  @override
  String get stopRecording => 'Detener grabación';

  @override
  String get noMessages => 'Todavía no hay mensajes';

  @override
  String get noSearchResults => 'Sin resultados';

  @override
  String get messageHint => 'Mensaje';

  @override
  String get liveLocationTitle => 'Ubicación en tiempo real';

  @override
  String get liveLocationConsent =>
      '¿Compartir tu ubicación durante 15 minutos?';

  @override
  String get liveLocationPermissionDenied =>
      'Se necesita permiso de ubicación para compartirla.';

  @override
  String get liveLocationExpired => 'La ubicación en tiempo real ha caducado';

  @override
  String get cancel => 'Cancelar';

  @override
  String peerSharingScreen(String peerName) {
    return '$peerName está compartiendo la pantalla';
  }

  @override
  String get reply => 'Responder';

  @override
  String get react => 'Reaccionar';

  @override
  String get forward => 'Reenviar';

  @override
  String get edit => 'Editar';

  @override
  String get save => 'Guardar';

  @override
  String get deleteForEveryone => 'Eliminar para todos';

  @override
  String get deleteForMe => 'Eliminar para mí';

  @override
  String get copyText => 'Copiar texto';

  @override
  String get saved => 'Guardado';

  @override
  String saveFailed(String error) {
    return 'Error al guardar: $error';
  }

  @override
  String get nothingToCopy => 'No hay nada que copiar';

  @override
  String get copied => 'Copiado';

  @override
  String get editMessage => 'Editar mensaje';

  @override
  String get shareContactTitle => 'Compartir contacto';

  @override
  String get question => 'Pregunta';

  @override
  String get option => 'Opción';

  @override
  String get create => 'Crear';

  @override
  String get scheduleForTenMinutes => 'Programar para dentro de 10 min';

  @override
  String pollCreated(String id) {
    return 'Encuesta creada: $id';
  }

  @override
  String get pollFailed => 'Error al crear la encuesta';

  @override
  String get scheduled => 'Programado';

  @override
  String get scheduleFailed => 'Error al programar';

  @override
  String get searchInConversation => 'Buscar en la conversación...';

  @override
  String get userBlocked => 'Usuario bloqueado';

  @override
  String blockFailed(String error) {
    return 'Error al bloquear: $error';
  }

  @override
  String get blockUser => 'Bloquear usuario';

  @override
  String get markAsRead => 'Marcar como leído';

  @override
  String get sweepExpired => 'Limpiar expirados';

  @override
  String get peerTyping => 'La otra persona está escribiendo…';

  @override
  String get peersTyping => 'Las otras personas están escribiendo…';

  @override
  String disappearingSeconds(String seconds) {
    return 'Desaparición: $seconds s';
  }

  @override
  String replyingTo(String message) {
    return 'Respondiendo a $message';
  }

  @override
  String locationFailed(String error) {
    return 'Error al compartir la ubicación: $error';
  }

  @override
  String get fileTooLarge => 'Archivo demasiado grande (máximo 200 MB)';

  @override
  String errorWithDetails(String error) {
    return 'Error: $error';
  }

  @override
  String micError(String error) {
    return 'Error del micrófono: $error';
  }

  @override
  String recordingError(String error) {
    return 'Error de grabación: $error';
  }

  @override
  String reactionFailed(String error) {
    return 'Error al reaccionar: $error';
  }

  @override
  String forwardedTo(String name) {
    return 'Reenviado a $name';
  }

  @override
  String groupCallFailed(String error) {
    return 'Error en llamada grupal: $error';
  }

  @override
  String callFailedDetails(String error) {
    return 'Error en la llamada: $error';
  }

  @override
  String get presence => 'Estado';

  @override
  String get messageInput => 'Campo de mensaje';

  @override
  String get typeMessage => 'Escribe un mensaje';

  @override
  String get contact => 'Contacto';

  @override
  String get peer => 'Contacto';

  @override
  String get online => 'En línea';

  @override
  String get offline => 'Desconectado';

  @override
  String get timerOff => 'Desactivado';

  @override
  String get timer15Seconds => '15 s';

  @override
  String get timer1Minute => '1 min';

  @override
  String get timer5Minutes => '5 min';

  @override
  String get timer1Hour => '1 h';

  @override
  String get timer1Day => '1 día';

  @override
  String messageReference(String id) {
    return 'mensaje $id';
  }

  @override
  String get errorPinTooShort => 'Choose a PIN with at least 6 digits.';

  @override
  String get errorMlKemMissing =>
      'Secure hybrid keys are unavailable. Update the app or try again later.';

  @override
  String get errorNetworkUnavailable =>
      'Could not reach the secure network. Check your connection and try again.';

  @override
  String get errorPrekeyBundleRegenerateRequired =>
      'Your secure session keys need refreshing. Reopen the app and try again.';

  @override
  String get errorUsernameUnavailable =>
      'That username is already taken. Choose another one.';

  @override
  String get errorUsernameNotFound =>
      'We couldn’t find that username. Check it and try again.';

  @override
  String get errorPairingExpired =>
      'This device link expired. Generate a fresh QR code and try again.';

  @override
  String get errorPairingFailed =>
      'Could not complete device pairing. Try again with a fresh QR code.';

  @override
  String get errorInvalidContactQr =>
      'That QR code does not contain a valid Ghost contact.';

  @override
  String get errorNameRequired => 'Enter a name to continue.';

  @override
  String get errorCameraUnavailable =>
      'Camera access is unavailable. Check camera permissions.';

  @override
  String get errorQrUnavailable => 'Your QR code is not available yet.';

  @override
  String get errorGeneric => 'Something went wrong. Please try again.';

  @override
  String get onboardingIdentityTitle => 'Create your identity';

  @override
  String get onboardingSecurityTitle => 'Security check';

  @override
  String get onboardingReadyTitle => 'You’re ready';

  @override
  String get contactAddTitle => 'Add contact';

  @override
  String get contactUsernameTab => 'Username';

  @override
  String get contactQrTab => 'QR code';

  @override
  String get contactPasteLinkTab => 'Paste link';

  @override
  String get devicesTitle => 'Your devices';

  @override
  String get devicesPairingWaiting => 'Waiting for the new device to scan…';

  @override
  String get devicesPairingApproved => 'Device approved and linked.';

  @override
  String get devicesPairingFailed =>
      'Pairing expired or failed. Generate a new QR code.';

  @override
  String devicesPairingExpires(String minutes, String seconds) {
    return 'QR expires in $minutes:$seconds';
  }
}
