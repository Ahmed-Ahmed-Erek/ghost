// ignore: unused_import
import 'package:intl/intl.dart' as intl;
import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for French (`fr`).
class AppLocalizationsFr extends AppLocalizations {
  AppLocalizationsFr([String locale = 'fr']) : super(locale);

  @override
  String get callIncoming => 'Appel entrant';

  @override
  String get callOutgoing => 'Appel en cours';

  @override
  String get callRinging => 'Ça sonne';

  @override
  String get callConnected => 'Connecté';

  @override
  String get callEnded => 'Appel terminé';

  @override
  String get callFailed => 'Échec de l’appel';

  @override
  String get voiceCall => 'Appel vocal';

  @override
  String get videoCall => 'Appel vidéo';

  @override
  String get muteMicrophone => 'Couper le microphone';

  @override
  String get unmuteMicrophone => 'Activer le microphone';

  @override
  String get turnCameraOff => 'Désactiver la caméra';

  @override
  String get turnCameraOn => 'Activer la caméra';

  @override
  String get switchCamera => 'Changer de caméra';

  @override
  String get speakerphone => 'Basculer le haut-parleur';

  @override
  String get shareScreen => 'Partager l’écran';

  @override
  String get stopScreenShare => 'Arrêter le partage d’écran';

  @override
  String get endCall => 'Terminer l’appel';

  @override
  String get acceptCall => 'Accepter l’appel';

  @override
  String get rejectCall => 'Refuser l’appel';

  @override
  String get searchConversation => 'Rechercher dans la conversation';

  @override
  String get closeSearch => 'Fermer la recherche';

  @override
  String get disappearingTimer => 'Minuteur des messages éphémères';

  @override
  String get createPoll => 'Créer un sondage';

  @override
  String get scheduleMessage => 'Programmer un message';

  @override
  String get openBots => 'Ouvrir les bots';

  @override
  String get openPayments => 'Ouvrir les paiements';

  @override
  String get shareContact => 'Partager un contact';

  @override
  String get shareLocation => 'Partager la position';

  @override
  String get shareLiveLocation => 'Partager la position en direct';

  @override
  String get stopSharingLocation => 'Arrêter le partage de position';

  @override
  String get stickerGif => 'Autocollants et GIF';

  @override
  String get attachFile => 'Joindre un fichier';

  @override
  String get chooseImage => 'Choisir une image';

  @override
  String get sendMessage => 'Envoyer le message';

  @override
  String get recordVoiceMessage => 'Enregistrer un message vocal';

  @override
  String get stopRecording => 'Arrêter l’enregistrement';

  @override
  String get noMessages => 'Aucun message pour le moment';

  @override
  String get noSearchResults => 'Aucun résultat';

  @override
  String get messageHint => 'Message';

  @override
  String get liveLocationTitle => 'Position en direct';

  @override
  String get liveLocationConsent =>
      'Partager votre position en direct pendant 15 minutes ?';

  @override
  String get liveLocationPermissionDenied =>
      'L’autorisation de localisation est nécessaire.';

  @override
  String get liveLocationExpired => 'La position en direct a expiré';

  @override
  String get cancel => 'Annuler';

  @override
  String peerSharingScreen(String peerName) {
    return '$peerName partage son écran';
  }

  @override
  String get reply => 'Répondre';

  @override
  String get react => 'Réagir';

  @override
  String get forward => 'Transférer';

  @override
  String get edit => 'Modifier';

  @override
  String get save => 'Enregistrer';

  @override
  String get deleteForEveryone => 'Supprimer pour tout le monde';

  @override
  String get deleteForMe => 'Supprimer pour moi';

  @override
  String get copyText => 'Copier le texte';

  @override
  String get saved => 'Enregistré';

  @override
  String saveFailed(String error) {
    return 'Échec de l’enregistrement : $error';
  }

  @override
  String get nothingToCopy => 'Rien à copier';

  @override
  String get copied => 'Copié';

  @override
  String get editMessage => 'Modifier le message';

  @override
  String get shareContactTitle => 'Partager un contact';

  @override
  String get question => 'Question';

  @override
  String get option => 'Option';

  @override
  String get create => 'Créer';

  @override
  String get scheduleForTenMinutes => 'Programmer dans 10 min';

  @override
  String pollCreated(String id) {
    return 'Sondage créé : $id';
  }

  @override
  String get pollFailed => 'Échec du sondage';

  @override
  String get scheduled => 'Programmé';

  @override
  String get scheduleFailed => 'Échec de la programmation';

  @override
  String get searchInConversation => 'Rechercher dans la conversation...';

  @override
  String get userBlocked => 'Utilisateur bloqué';

  @override
  String blockFailed(String error) {
    return 'Échec du blocage : $error';
  }

  @override
  String get blockUser => 'Bloquer l’utilisateur';

  @override
  String get markAsRead => 'Marquer comme lu';

  @override
  String get sweepExpired => 'Nettoyer les éléments expirés';

  @override
  String get peerTyping => 'Votre contact écrit…';

  @override
  String get peersTyping => 'Vos contacts écrivent…';

  @override
  String disappearingSeconds(String seconds) {
    return 'Expiration : $seconds s';
  }

  @override
  String replyingTo(String message) {
    return 'Réponse à $message';
  }

  @override
  String locationFailed(String error) {
    return 'Échec du partage de position : $error';
  }

  @override
  String get fileTooLarge => 'Fichier trop volumineux (200 Mo maximum)';

  @override
  String errorWithDetails(String error) {
    return 'Erreur : $error';
  }

  @override
  String micError(String error) {
    return 'Erreur du microphone : $error';
  }

  @override
  String recordingError(String error) {
    return 'Erreur d’enregistrement : $error';
  }

  @override
  String reactionFailed(String error) {
    return 'Échec de la réaction : $error';
  }

  @override
  String forwardedTo(String name) {
    return 'Transféré à $name';
  }

  @override
  String groupCallFailed(String error) {
    return 'Échec de l’appel de groupe : $error';
  }

  @override
  String callFailedDetails(String error) {
    return 'Échec de l’appel : $error';
  }

  @override
  String get presence => 'Présence';

  @override
  String get messageInput => 'Champ de message';

  @override
  String get typeMessage => 'Saisir un message';

  @override
  String get contact => 'Contact';

  @override
  String get peer => 'Correspondant';

  @override
  String get online => 'En ligne';

  @override
  String get offline => 'Hors ligne';

  @override
  String get timerOff => 'Désactivé';

  @override
  String get timer15Seconds => '15 s';

  @override
  String get timer1Minute => '1 min';

  @override
  String get timer5Minutes => '5 min';

  @override
  String get timer1Hour => '1 h';

  @override
  String get timer1Day => '1 j';

  @override
  String messageReference(String id) {
    return 'message $id';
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
